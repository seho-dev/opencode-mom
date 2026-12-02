mod bridge;

pub use bridge::{LowLevelBridge, ModernBridge};

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::session::SessionManager;
use tokio::sync::{watch, Mutex, RwLock};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::logging::{operation, record, LogStatus, LogType};
use crate::mcp_proxy::config::ProxyServiceConfig;
use crate::mcp_proxy::process::{CloseReason, OwnerPermit, ProcessConfig, ProcessOwner};
use crate::mcp_proxy::CLEANUP_TIMEOUT;

#[derive(Debug, Clone)]
#[cfg_attr(not(test), allow(dead_code))]
pub enum Observation {
    Started(u32),
    Cancelled(rmcp::model::RequestId),
    Closed(u32),
}

type CloseReceiver = watch::Receiver<Option<Result<(), AppError>>>;

pub struct LegacySession {
    pub id: Arc<str>,
    pub service_id: String,
    pub manager: Arc<LocalSessionManager>,
    pub owner: ProcessOwner,
    pub last_activity: Arc<Mutex<Instant>>,
    pub idle_timeout: Duration,
    pub task: Mutex<Option<JoinHandle<Result<(), AppError>>>>,
    bridge_cancel: CancellationToken,
    proxy_token: CancellationToken,
    close_coordinator: StdMutex<Option<CloseReceiver>>,
}

impl LegacySession {
    pub async fn touch(&self) {
        *self.last_activity.lock().await = Instant::now();
    }

    pub async fn is_expired(&self) -> bool {
        let last = *self.last_activity.lock().await;
        last.elapsed() > self.idle_timeout
    }

    pub async fn close(self: &Arc<Self>) -> Result<(), AppError> {
        tokio::time::timeout(CLEANUP_TIMEOUT, self.close_joined())
            .await
            .map_err(|_| {
                record(
                    LogType::McpProxy,
                    LogStatus::Error,
                    "mcp_proxy_session_cleanup_timeout",
                );
                AppError::configuration("timed out closing MCP session; cleanup continues")
            })?
    }

    pub async fn close_joined(self: &Arc<Self>) -> Result<(), AppError> {
        let mut rx = {
            let mut coordinator = self
                .close_coordinator
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(rx) = &*coordinator {
                rx.clone()
            } else {
                let (tx, rx) = watch::channel(None);
                *coordinator = Some(rx.clone());
                let session = self.clone();
                tokio::spawn(async move {
                    let result = session.close_owned().await;
                    if result.is_err() {
                        session.owner.budget().record_cleanup_failure();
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
                self.owner.budget().record_cleanup_failure();
                return Err(AppError::configuration(
                    "MCP session close coordinator terminated unexpectedly",
                ));
            }
        }
    }

    async fn close_owned(&self) -> Result<(), AppError> {
        let cleanup = operation(LogType::McpProxy, "mcp_proxy_session_cleanup");
        self.bridge_cancel.cancel();
        let bridge = async {
            let task = self.task.lock().await.take();
            if let Some(handle) = task {
                match handle.await {
                    Ok(result) => return result,
                    Err(error) if error.is_cancelled() => {}
                    Err(error) => {
                        return Err(AppError::configuration(format!(
                            "MCP bridge task failed: {error}"
                        )))
                    }
                }
            }

            Ok(())
        };
        let (bridge, sdk, owner) = tokio::join!(
            bridge,
            self.manager.close_session(&self.id),
            self.owner.close(CloseReason::Normal),
        );
        let result = finish_cleanup([
            bridge,
            sdk.map_err(|error| AppError::configuration(format!("close MCP SDK session: {error}"))),
            owner.map(|_| ()).map_err(|error| {
                AppError::configuration(format!("close MCP process owner: {error}"))
            }),
        ]);
        cleanup.finish(&result);
        result
    }
}

pub fn finish_cleanup(
    results: impl IntoIterator<Item = Result<(), AppError>>,
) -> Result<(), AppError> {
    let errors: Vec<_> = results
        .into_iter()
        .filter_map(Result::err)
        .map(|error| error.to_string())
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::configuration(errors.join("; ")))
    }
}

pub struct PendingSession {
    manager: LegacySessionManager,
    session: Arc<LegacySession>,
    armed: bool,
    _work: crate::accepted_work::Permit,
}

impl PendingSession {
    pub fn into_session(mut self) -> Arc<LegacySession> {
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
                if manager
                    .close_registered_joined(session.clone())
                    .await
                    .is_err()
                {
                    session.owner.budget().record_cleanup_failure();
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

#[derive(Clone)]
pub struct LegacySessionManager {
    sessions: Arc<RwLock<HashMap<String, Arc<LegacySession>>>>,
    manager: Arc<LocalSessionManager>,
    close_coordinator: Arc<StdMutex<Option<CloseReceiver>>>,
    cleanup_work: Arc<crate::accepted_work::AcceptedWork>,
}

impl LegacySessionManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            manager: Arc::new(LocalSessionManager::default()),
            close_coordinator: Arc::new(StdMutex::new(None)),
            cleanup_work: Arc::new(crate::accepted_work::AcceptedWork::default()),
        }
    }

    pub async fn create_session(
        &self,
        service: &ProxyServiceConfig,
        permit: OwnerPermit,
        idle_timeout_secs: u64,
        admission: Arc<RwLock<()>>,
        http_token: CancellationToken,
        proxy_token: CancellationToken,
    ) -> Result<Arc<LegacySession>, AppError> {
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
                manager.close_session(&session.id).await?;

                return Err(AppError::configuration("MOM HTTP request was revoked"));
            }
            Ok::<_, AppError>(manager.pending_session(session))
        })
        .await
        .map_err(|error| {
            AppError::configuration(format!("MCP session creation task failed: {error}"))
        })?
        .map(PendingSession::into_session)
    }

    pub fn pending_session(&self, session: Arc<LegacySession>) -> PendingSession {
        PendingSession {
            manager: self.clone(),
            session,
            armed: true,
            _work: self
                .cleanup_work
                .accept()
                .expect("cleanup registry remains open"),
        }
    }

    async fn create_session_owned(
        &self,
        service: &ProxyServiceConfig,
        permit: OwnerPermit,
        idle_timeout_secs: u64,
        proxy_token: CancellationToken,
    ) -> Result<Arc<LegacySession>, AppError> {
        use rmcp::transport::Transport;

        let (executable, args) = service
            .command
            .split_first()
            .filter(|(executable, _)| !executable.is_empty())
            .ok_or_else(|| AppError::validation("MCP service command argv cannot be empty"))?;
        let (id, mut http) = self
            .manager
            .create_session()
            .await
            .map_err(|e| AppError::configuration(format!("failed to create session: {e}")))?;

        let mut cmd = tokio::process::Command::new(executable);
        cmd.args(args)
            .current_dir(&service.cwd)
            .envs(&service.environment);

        let process_config = ProcessConfig {
            graceful_timeout: Duration::from_millis(300),
            kill_timeout: Duration::from_secs(service.timeouts.startup_secs.max(2)),
        };

        // Publish the session before a registered owner can be selected for teardown.
        let mut sessions = self.sessions.write().await;
        let owner = match ProcessOwner::spawn(cmd, permit, process_config) {
            Ok(owner) => owner,
            Err(e) => {
                drop(sessions);
                let error =
                    AppError::configuration(format!("failed to spawn service process: {e}"));

                if let Err(cleanup) = self.manager.close_session(&id).await {
                    record(
                        LogType::McpProxy,
                        LogStatus::Error,
                        "mcp_proxy_session_cleanup_failed",
                    );

                    return Err(AppError::configuration(format!(
                        "{error}; close MCP SDK session: {cleanup}"
                    )));
                }

                return Err(error);
            }
        };
        let pipes = (|| {
            owner.identify(&service.id);
            owner.activate().map_err(|error| {
                AppError::configuration(format!("failed to activate process: {error}"))
            })?;
            let stdin = owner
                .take_stdin()
                .ok_or_else(|| AppError::configuration("failed to take child stdin"))?;
            let stdout = owner
                .take_stdout()
                .ok_or_else(|| AppError::configuration("failed to take child stdout"))?;
            Ok::<_, AppError>((stdin, stdout))
        })();
        let (stdin, stdout) = match pipes {
            Ok(pipes) => pipes,
            Err(error) => {
                drop(sessions);
                let (sdk, owner) = tokio::join!(
                    self.manager.close_session(&id),
                    owner.close(CloseReason::Normal)
                );

                return Err(finish_cleanup([
                    Err(error.clone()),
                    sdk.map_err(|error| {
                        AppError::configuration(format!("close MCP SDK session: {error}"))
                    }),
                    owner.map(|_| ()).map_err(|error| {
                        AppError::configuration(format!("close MCP process owner: {error}"))
                    }),
                ])
                .err()
                .unwrap_or(error));
            }
        };

        let mut process_transport =
            rmcp::transport::async_rw::AsyncRwTransport::new_client(stdout, stdin)
                .with_max_line_length(8 * 1024 * 1024);

        let owner_clone = owner.clone();
        let bridge_cancel = CancellationToken::new();
        let worker_cancel = bridge_cancel.clone();
        let worker_proxy = proxy_token.clone();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = worker_cancel.cancelled() => break,
                    _ = worker_proxy.cancelled() => break,
                    incoming = http.receive() => match incoming {
                        Some(message) => {
                            let sent = tokio::select! {
                                _ = worker_cancel.cancelled() => break,
                                _ = worker_proxy.cancelled() => break,
                                sent = process_transport.send(message) => sent,
                            };
                            if sent.is_err() {
                                break;
                            }
                        }
                        None => break,
                    },
                    outgoing = process_transport.receive() => match outgoing {
                        Some(message) => {
                            let sent = tokio::select! {
                                _ = worker_cancel.cancelled() => break,
                                _ = worker_proxy.cancelled() => break,
                                sent = http.send(message) => sent,
                            };
                            if sent.is_err() {
                                break;
                            }
                        }
                        None => break,
                    },
                }
            }

            let (transport, owner, http) = tokio::join!(
                process_transport.close(),
                owner_clone.close(CloseReason::Normal),
                http.close(),
            );
            let result = finish_cleanup([
                transport.map_err(|error| {
                    AppError::configuration(format!("close MCP process transport: {error}"))
                }),
                owner.map(|_| ()).map_err(|error| {
                    AppError::configuration(format!("close MCP process owner: {error}"))
                }),
                http.map_err(|error| {
                    AppError::configuration(format!("close MCP HTTP transport: {error}"))
                }),
            ]);

            if result.is_err() {
                owner_clone.budget().record_cleanup_failure();
                record(
                    LogType::McpProxy,
                    LogStatus::Error,
                    "mcp_proxy_bridge_cleanup_failed",
                );
            }
            result
        });

        let session = Arc::new(LegacySession {
            id: id.clone(),
            service_id: service.id.clone(),
            manager: self.manager.clone(),
            owner,
            last_activity: Arc::new(Mutex::new(Instant::now())),
            idle_timeout: Duration::from_secs(idle_timeout_secs),
            task: Mutex::new(Some(task)),
            bridge_cancel,
            proxy_token,
            close_coordinator: StdMutex::new(None),
        });

        sessions.insert(id.to_string(), session.clone());
        drop(sessions);

        record(
            LogType::McpProxy,
            LogStatus::Success,
            "mcp_proxy_session_created",
        );
        Ok(session)
    }

    pub async fn get_session(&self, session_id: &str) -> Option<Arc<LegacySession>> {
        self.sweep_idle().await;
        let guard = self.sessions.read().await;
        guard.get(session_id).cloned()
    }

    pub async fn close_session(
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
            let mut sessions = manager.sessions.write().await;
            if sessions
                .get(session.id.as_ref())
                .is_some_and(|current| Arc::ptr_eq(current, &session))
            {
                sessions.remove(session.id.as_ref());
            }
            result
        })
        .await
        .map_err(|error| {
            AppError::configuration(format!("MCP session cleanup task failed: {error}"))
        })?
    }

    pub async fn close_unit_session_joined(&self, unit_id: &str) -> Result<bool, AppError> {
        let session = self
            .sessions
            .read()
            .await
            .values()
            .find(|session| session.owner.summary().0 == unit_id || session.id.as_ref() == unit_id)
            .cloned();
        if let Some(session) = session {
            self.close_registered_joined(session).await?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub async fn sweep_idle(&self) {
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

    pub async fn close_all(&self) -> Result<(), AppError> {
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

    pub async fn join_cleanup(&self) {
        self.cleanup_work.join().await;
    }

    pub async fn active_count(&self) -> usize {
        self.sessions.read().await.len()
    }

    pub async fn session_counts_by_service(&self) -> HashMap<String, usize> {
        let guard = self.sessions.read().await;
        let mut counts = HashMap::new();
        for session in guard.values() {
            *counts.entry(session.service_id.clone()).or_insert(0) += 1;
        }
        counts
    }

    pub async fn close_revoked_service_sessions(&self, service_id: &str) -> Result<(), AppError> {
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
                        session.service_id == service_id && session.proxy_token.is_cancelled()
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
