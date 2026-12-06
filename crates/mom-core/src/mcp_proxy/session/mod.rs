mod bridge;
mod legacy;
mod spawn;

pub(crate) use bridge::{LowLevelBridge, ModernBridge};
pub(crate) use legacy::LegacySession;
pub(crate) use legacy::finish_cleanup;

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use tokio::sync::{watch, RwLock};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::logging::{record, LogStatus, LogType};
use crate::mcp_proxy::config::ProxyServiceConfig;
use crate::mcp_proxy::process::OwnerPermit;
use crate::mcp_proxy::CLEANUP_TIMEOUT;

#[derive(Debug, Clone)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum Observation {
    Started(u32),
    Cancelled(rmcp::model::RequestId),
    Closed(u32),
}

type CloseReceiver = watch::Receiver<Option<Result<(), AppError>>>;

/// A freshly created session that has not yet been handed to the caller.
/// Carries the registry key so the HTTP layer never needs to call `session.id()`.
/// If dropped while armed, the session is closed through the manager.
pub(super) struct PendingSession {
    id: Arc<str>,
    manager: LegacySessionManager,
    session: Arc<LegacySession>,
    armed: bool,
    _work: crate::accepted_work::Permit,
}

impl PendingSession {
    /// The registry key — use this for the `Mcp-Session-Id` header and rollback calls.
    pub(super) fn session_id(&self) -> &Arc<str> {
        &self.id
    }

    /// The session entity — use this for `initialize`, `create_stream`, etc.
    pub(super) fn session(&self) -> &Arc<LegacySession> {
        &self.session
    }

    /// Commit: disarm the rollback guard and return the session.
    pub(super) fn into_session(mut self) -> Arc<LegacySession> {
        self.armed = false;
        self.session.clone()
    }
}

impl Drop for PendingSession {
    fn drop(&mut self) {
        if self.armed {
            let manager = self.manager.clone();
            let session = self.session.clone();
            let permit = manager
                .cleanup_work
                .accept()
                .expect("cleanup registry remains open");
            tokio::spawn(async move {
                let _permit = permit;
                if manager.close_registered_joined(session.clone()).await.is_err() {
                    record(
                        LogType::McpProxy,
                        LogStatus::Error,
                        "mcp_proxy_session_cleanup_failed",
                    );
                }
            });
        }
    }
}

/// Registry of live legacy MCP sessions. Owns session lifecycle (create,
/// close, sweep, bulk close) but no I/O: the process bridge lives in
/// `spawn`, the session entity in `legacy`.
#[derive(Clone)]
pub(crate) struct LegacySessionManager {
    sessions: Arc<RwLock<HashMap<String, Arc<LegacySession>>>>,
    manager: Arc<LocalSessionManager>,
    close_coordinator: Arc<StdMutex<Option<CloseReceiver>>>,
    cleanup_work: Arc<crate::accepted_work::AcceptedWork>,
}

impl LegacySessionManager {
    pub(super) fn new() -> Self {
        Self {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            manager: Arc::new(LocalSessionManager::default()),
            close_coordinator: Arc::new(StdMutex::new(None)),
            cleanup_work: Arc::new(crate::accepted_work::AcceptedWork::default()),
        }
    }

    /// Create a new session and return a `PendingSession` guard that carries
    /// the registry key. The guard auto-closes on drop if the caller does not
    /// call `into_session()` to commit.
    pub(super) async fn create_session(
        &self,
        service: &ProxyServiceConfig,
        permit: OwnerPermit,
        idle_timeout_secs: u64,
        admission: Arc<tokio::sync::RwLock<()>>,
        http_token: CancellationToken,
        proxy_token: CancellationToken,
    ) -> Result<PendingSession, AppError> {
        let manager = self.clone();
        let service = service.clone();
        let work = self.cleanup_work.accept()?;
        tokio::spawn(async move {
            let _work = work;
            let _admission = admission.read().await;
            if http_token.is_cancelled() || proxy_token.is_cancelled() {
                return Err(AppError::configuration("MOM HTTP request was revoked"));
            }

            let session = manager
                .create_session_owned(&service, permit, idle_timeout_secs, proxy_token.clone())
                .await?;
            if http_token.is_cancelled() || proxy_token.is_cancelled() {
                let id = session.id_arc();
                manager.close_session(&id).await?;

                return Err(AppError::configuration("MOM HTTP request was revoked"));
            }
            Ok::<_, AppError>(manager.wrap_pending(session))
        })
        .await
        .map_err(|error| {
            AppError::configuration(format!("MCP session creation task failed: {error}"))
        })?
    }

    fn wrap_pending(&self, session: Arc<LegacySession>) -> PendingSession {
        PendingSession {
            id: session.id_arc(),
            manager: self.clone(),
            session,
            armed: true,
            _work: self
                .cleanup_work
                .accept()
                .expect("cleanup registry remains open"),
        }
    }

    /// Wrap an already-registered session in a rollback guard.
    /// Only for tests that need to simulate a pending handoff.
    #[cfg(test)]
    pub(super) fn pending_session(&self, session: Arc<LegacySession>) -> PendingSession {
        self.wrap_pending(session)
    }

    async fn create_session_owned(
        &self,
        service: &ProxyServiceConfig,
        permit: OwnerPermit,
        idle_timeout_secs: u64,
        proxy_token: CancellationToken,
    ) -> Result<Arc<LegacySession>, AppError> {
        // Hold the registry write lock across the spawn so a concurrent
        // unit-close cannot select the owner before the session is published
        // (the original "publish before teardown can select" guarantee).
        let mut sessions = self.sessions.write().await;
        let spawned =
            spawn::spawn_session(&self.manager, service, permit, proxy_token.clone()).await?;

        let session = Arc::new(LegacySession::new(
            spawned.id.clone(),
            service.id.clone(),
            self.manager.clone(),
            spawned.owner,
            Duration::from_secs(idle_timeout_secs),
            spawned.task,
            spawned.bridge_cancel,
            proxy_token,
        ));

        sessions.insert(spawned.id.to_string(), session.clone());
        drop(sessions);

        record(
            LogType::McpProxy,
            LogStatus::Success,
            "mcp_proxy_session_created",
        );
        Ok(session)
    }

    pub(super) async fn get_session(&self, session_id: &str) -> Option<Arc<LegacySession>> {
        self.sweep_idle().await;
        let guard = self.sessions.read().await;
        guard.get(session_id).cloned()
    }

    pub(super) async fn close_session(
        &self,
        session_id: &str,
    ) -> Result<Option<Arc<LegacySession>>, AppError> {
        let session = self.sessions.read().await.get(session_id).cloned();
        if let Some(session) = &session {
            self.close_registered_session(session.clone()).await?;
        }
        Ok(session)
    }

    async fn close_registered_session(&self, session: Arc<LegacySession>) -> Result<(), AppError> {
        tokio::time::timeout(CLEANUP_TIMEOUT, self.close_registered_joined(session))
            .await
            .map_err(|_| {
                AppError::configuration("timed out closing MCP session; cleanup continues")
            })?
    }

    async fn close_registered_joined(&self, session: Arc<LegacySession>) -> Result<(), AppError> {
        let manager = self.clone();
        let permit = self.cleanup_work.accept()?;
        tokio::spawn(async move {
            let _permit = permit;
            let result = session.close_joined().await;
            // Remove by pointer identity: find the key whose value is exactly
            // this Arc, then remove it. No session.id() call needed.
            let mut sessions = manager.sessions.write().await;
            if let Some(key) = sessions
                .iter()
                .find(|(_, current)| Arc::ptr_eq(current, &session))
                .map(|(key, _)| key.clone())
            {
                sessions.remove(&key);
            }
            result
        })
        .await
        .map_err(|error| {
            AppError::configuration(format!("MCP session cleanup task failed: {error}"))
        })?
    }

    pub(super) async fn close_unit_session_joined(&self, unit_id: &str) -> Result<bool, AppError> {
        let session = self
            .sessions
            .read()
            .await
            .iter()
            // Use the registry key directly rather than calling session.id().
            .find(|(key, session)| session.process_id() == unit_id || key.as_str() == unit_id)
            .map(|(_, session)| session.clone());
        if let Some(session) = session {
            self.close_registered_joined(session).await?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub(super) async fn sweep_idle(&self) {
        let mut expired = Vec::new();
        {
            let guard = self.sessions.read().await;
            for (id, session) in guard.iter() {
                if session.is_expired().await {
                    expired.push(id.clone());
                }
            }
        }

        for id in expired {
            if self.close_session(&id).await.is_err() {
                record(
                    LogType::McpProxy,
                    LogStatus::Error,
                    "mcp_proxy_session_cleanup_failed",
                );
            }
        }
    }

    pub(super) async fn close_all(&self) -> Result<(), AppError> {
        let mut rx = {
            let mut coordinator = self
                .close_coordinator
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(rx) = coordinator.as_ref().filter(|rx| rx.borrow().is_none()) {
                rx.clone()
            } else {
                let (tx, rx) = watch::channel(None);
                *coordinator = Some(rx.clone());
                let manager = self.clone();
                let permit = manager
                    .cleanup_work
                    .accept()
                    .expect("cleanup registry remains open");
                tokio::spawn(async move {
                    let _permit = permit;
                    let sessions: Vec<_> = manager
                        .sessions
                        .write()
                        .await
                        .drain()
                        .map(|(_, session)| session)
                        .collect();
                    let result = finish_cleanup(
                        futures::future::join_all(
                            sessions.iter().map(|session| session.close_joined()),
                        )
                        .await,
                    );

                    if result.is_err() {
                        record(
                            LogType::McpProxy,
                            LogStatus::Error,
                            "mcp_proxy_session_cleanup_failed",
                        );
                    }

                    let _ = tx.send(Some(result));
                });
                rx
            }
        };
        loop {
            if let Some(result) = &*rx.borrow() {
                return result.clone();
            }

            if rx.changed().await.is_err() {
                return Err(AppError::configuration(
                    "MCP session bulk cleanup coordinator terminated unexpectedly",
                ));
            }
        }
    }

    pub(super) async fn join_cleanup(&self) {
        self.cleanup_work.join().await;
    }

    pub(super) async fn active_count(&self) -> usize {
        self.sessions.read().await.len()
    }

    pub(super) async fn session_counts_by_service(&self) -> HashMap<String, usize> {
        let guard = self.sessions.read().await;
        let mut counts = HashMap::new();
        for session in guard.values() {
            *counts.entry(session.service_id().to_owned()).or_insert(0) += 1;
        }
        counts
    }

    pub(super) async fn close_revoked_service_sessions(&self, service_id: &str) -> Result<(), AppError> {
        let manager = self.clone();
        let service_id = service_id.to_string();
        let permit = self.cleanup_work.accept()?;
        tokio::spawn(async move {
            let _permit = permit;
            let sessions: Vec<_> = {
                let mut guard = manager.sessions.write().await;
                let ids: Vec<_> = guard
                    .iter()
                    .filter(|(_, session)| {
                        session.matches_service(&service_id) && session.is_revoked()
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                ids.into_iter().filter_map(|id| guard.remove(&id)).collect()
            };
            finish_cleanup(
                futures::future::join_all(sessions.iter().map(|session| session.close_joined()))
                    .await,
            )
        })
        .await
        .map_err(|error| {
            AppError::configuration(format!("MCP service session cleanup task failed: {error}"))
        })?
    }
}

impl Default for LegacySessionManager {
    fn default() -> Self {
        Self::new()
    }
}
