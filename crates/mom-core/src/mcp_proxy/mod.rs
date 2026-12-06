pub mod config;
pub mod dto;
pub mod http;
pub mod process;
mod session;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::{Mutex, RwLock};
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::logging::{operation, record, LogStatus, LogType};
use crate::mcp_proxy::config::{GatewaySettings, ProxyConfig};
use crate::mcp_proxy::process::{CloseReason, OwnerBudget, ProcessOwner};
use crate::mcp_proxy::session::{
    finish_cleanup, LegacySessionManager, Observation,
};
use crate::paths::ConfigPaths;

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(8);

/// Service-owned observational snapshot of unit budget and legacy session
/// state. DTOs consume these values; they never reach into the budget or
/// session manager directly.
#[derive(Debug, Clone)]
pub struct ProxyRuntimeMetrics {
    pub active_units: usize,
    pub available_units: usize,
    pub max_units: usize,
    pub active_sessions: usize,
    pub session_counts_by_service: HashMap<String, usize>,
}

#[derive(Clone)]
pub struct ProxyService {
    config_path: PathBuf,
    invalid_source: bool,
    pub(super) config: Arc<RwLock<ProxyConfig>>,
    budget: OwnerBudget,
    legacy_sessions: LegacySessionManager,
    shutdown_token: Arc<Mutex<CancellationToken>>,
    service_tokens: Arc<StdMutex<HashMap<String, CancellationToken>>>,
    updates: Arc<Mutex<()>>,
    stopped: CancellationToken,
    admission: Arc<RwLock<()>>,
    generation: Arc<AtomicU64>,
    events: Option<tokio::sync::mpsc::UnboundedSender<Observation>>,
    #[cfg(test)]
    publish_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(test)]
    accepted_work: Arc<crate::accepted_work::AcceptedWork>,
}

impl ProxyService {
    pub fn new(paths: &ConfigPaths) -> Result<Self, AppError> {
        let path = paths.app_config_dir().join("mcp-proxy.json");
        Self::new_with_path(path)
    }

    pub fn new_with_path(config_path: PathBuf) -> Result<Self, AppError> {
        let config = config::load_config(&config_path)?;

        Ok(Self::from_config(config_path, config))
    }

    pub fn new_disabled(paths: &ConfigPaths) -> Self {
        let mut service = Self::from_config(
            paths.app_config_dir().join("mcp-proxy.json"),
            ProxyConfig::default(),
        );
        service.invalid_source = true;
        service
    }

    fn from_config(config_path: PathBuf, config: ProxyConfig) -> Self {
        let max_units = config.gateway.max_units;
        let stopped = CancellationToken::new();
        Self {
            config_path,
            invalid_source: false,
            config: Arc::new(RwLock::new(config)),
            budget: OwnerBudget::new(max_units),
            legacy_sessions: LegacySessionManager::new(),
            shutdown_token: Arc::new(Mutex::new(stopped.child_token())),
            service_tokens: Arc::new(StdMutex::new(HashMap::new())),
            updates: Arc::new(Mutex::new(())),
            stopped,
            admission: Arc::new(RwLock::new(())),
            generation: Arc::new(AtomicU64::new(1)),
            events: None,
            #[cfg(test)]
            publish_hook: None,
            #[cfg(test)]
            accepted_work: crate::accepted_work::global().clone(),
        }
    }

    fn work(&self) -> &Arc<crate::accepted_work::AcceptedWork> {
        #[cfg(test)]
        return &self.accepted_work;
        #[cfg(not(test))]
        crate::accepted_work::global()
    }

    pub async fn config(&self) -> ProxyConfig {
        self.config.read().await.clone()
    }

    pub fn budget(&self) -> &OwnerBudget {
        &self.budget
    }

    pub fn cleanup_failed(&self) -> bool {
        self.budget.cleanup_failed()
    }

    pub fn source_available(&self) -> bool {
        !self.invalid_source
    }

    pub(super) fn legacy_sessions(&self) -> &LegacySessionManager {
        &self.legacy_sessions
    }

    pub async fn runtime_metrics(&self) -> ProxyRuntimeMetrics {
        ProxyRuntimeMetrics {
            active_units: self.budget.used_permits(),
            available_units: self.budget.available_permits(),
            max_units: self.budget.total_permits(),
            active_sessions: self.legacy_sessions.active_count().await,
            session_counts_by_service: self.legacy_sessions.session_counts_by_service().await,
        }
    }

    /// Acquire a read guard on the config for callers that need to hold the
    /// lock across multiple field reads (e.g. service lookup in a hot path).
    pub(super) async fn config_read(
        &self,
    ) -> tokio::sync::RwLockReadGuard<'_, crate::mcp_proxy::config::ProxyConfig> {
        self.config.read().await
    }

    #[cfg(test)]
    pub(super) fn set_events(&mut self, tx: tokio::sync::mpsc::UnboundedSender<Observation>) {
        self.events = Some(tx);
    }

    pub(super) fn events(&self) -> Option<tokio::sync::mpsc::UnboundedSender<Observation>> {
        self.events.clone()
    }

    pub(super) fn admission(&self) -> Arc<RwLock<()>> {
        self.admission.clone()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub async fn process_snapshot(&self) -> (u64, Vec<ProcessOwner>) {
        let _update = self.updates.lock().await;
        (self.generation(), self.budget.active_processes())
    }

    pub async fn close_unit(
        &self,
        unit_id: &str,
        expected_generation: u64,
    ) -> Result<(), AppError> {
        let permit = Arc::new(self.work().accept()?);
        let worker_permit = permit.clone();
        let service = self.clone();
        let unit_id = unit_id.to_string();
        let worker = tokio::spawn(async move {
            let _permit = worker_permit;
            let _update = service.updates.lock().await;
            if expected_generation != service.generation() {
                return Err(AppError::validation("proxy runtime generation conflict"));
            }
            if service
                .legacy_sessions
                .close_unit_session_joined(&unit_id)
                .await?
            {
                return Ok(());
            }
            let owner = service
                .budget
                .active_processes()
                .into_iter()
                .find(|owner| owner.summary().0 == unit_id)
                .ok_or_else(|| AppError::not_found("MCP process no longer active"))?;
            owner
                .close(CloseReason::Normal)
                .await
                .map(|_| ())
                .map_err(|_| {
                    AppError::configuration("MCP process cleanup failed; outcome uncertain")
                })
        });
        let budget = self.budget.clone();
        let work = self.work().clone();
        let coordinator = tokio::spawn(async move {
            let result = worker.await.map_err(|error| {
                budget.record_cleanup_failure();
                AppError::configuration(format!("MCP unit cleanup task failed: {error}"))
            });
            work.record_disposition(match &result {
                Ok(Ok(())) => crate::error::MutationDisposition::Applied,
                Ok(Err(error)) => error
                    .outcome
                    .map_or(crate::error::MutationDisposition::Unknown, |outcome| {
                        outcome.disposition
                    }),
                Err(_) => crate::error::MutationDisposition::Unknown,
            });
            drop(permit);
            result?
        });
        tokio::time::timeout(CLEANUP_TIMEOUT, coordinator)
            .await
            .map_err(|_| cleanup_timeout("MCP process cleanup timed out; cleanup continues"))?
            .map_err(|error| {
                self.budget.record_cleanup_failure();
                AppError::configuration(format!("MCP unit cleanup task failed: {error}"))
            })?
    }

    pub async fn request_token(&self) -> CancellationToken {
        self.shutdown_token.lock().await.clone()
    }

    pub async fn service_token(&self, service_id: &str) -> CancellationToken {
        let token = self.shutdown_token.lock().await;
        self.service_tokens
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(service_id.to_owned())
            .or_insert_with(|| token.child_token())
            .clone()
    }

    pub async fn revoke_http_requests(&self) -> Result<(), AppError> {
        let _update = self.updates.lock().await;
        let config = self.config.write().await;
        let mut token = self.shutdown_token.lock().await;
        token.cancel();
        self.service_tokens
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        self.generation.fetch_add(1, Ordering::SeqCst);
        drop(config);

        // Keep fresh request snapshots blocked until previous owners and queued permits drain.
        let result = tokio::time::timeout(CLEANUP_TIMEOUT, self.drain_requests())
            .await
            .map_err(|_| cleanup_timeout("timed out revoking MCP HTTP requests"))
            .and_then(|result| result);
        if result.is_err() {
            self.stopped.cancel();
            self.budget.record_cleanup_failure();
        } else if !self.stopped.is_cancelled() {
            *token = self.stopped.child_token();
        }
        result
    }

    pub async fn save_gateway_settings(
        &self,
        settings: GatewaySettings,
        expected_revision: u64,
    ) -> Result<(), AppError> {
        let mut updated = self.config().await;
        updated.gateway = settings;
        self.save_config(updated, expected_revision).await
    }

    pub async fn save_config(
        &self,
        new_config: ProxyConfig,
        expected_revision: u64,
    ) -> Result<(), AppError> {
        let service = self.clone();
        self.work()
            .run_mutation(async move {
                service
                    .save_config_owned(new_config, expected_revision)
                    .await
            })
            .await
    }

    async fn save_config_owned(
        &self,
        mut new_config: ProxyConfig,
        expected_revision: u64,
    ) -> Result<(), AppError> {
        if self.invalid_source {
            return Err(AppError::configuration(
                "Proxy configuration is unavailable; repair it before restarting",
            )
            .with_outcome(crate::error::MutationDisposition::NotDispatched));
        }
        let _update = self.updates.lock().await;
        let mut config_guard = self.config.write().await;
        if config_guard.revision != expected_revision {
            return Err(
                AppError::validation("proxy configuration revision conflict")
                    .with_outcome(crate::error::MutationDisposition::NotDispatched),
            );
        }

        new_config.revision = config_guard.revision.saturating_add(1);
        let path = self.config_path.clone();
        #[cfg(test)]
        let publish_hook = self.publish_hook.clone();
        let new_config = tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            if let Some(hook) = publish_hook {
                hook();
            }
            config::save_config(&path, &new_config)?;
            Ok::<_, AppError>(new_config)
        })
        .await
        .map_err(|error| {
            AppError::configuration(format!("save MCP proxy configuration task failed: {error}"))
        })??;
        self.budget.set_limit(new_config.gateway.max_units);
        let disabling = config_guard.gateway.enabled && !new_config.gateway.enabled;
        let changed_services: Vec<_> = config_guard
            .services
            .iter()
            .filter(|previous| {
                new_config
                    .services
                    .iter()
                    .find(|service| service.id == previous.id)
                    != Some(*previous)
            })
            .map(|service| service.id.clone())
            .collect();
        if disabling {
            let mut token = self.shutdown_token.lock().await;
            token.cancel();
            *token = self.stopped.child_token();
        }
        {
            let mut tokens = self
                .service_tokens
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if disabling {
                tokens.clear();
            } else {
                for id in &changed_services {
                    if let Some(token) = tokens.remove(id) {
                        token.cancel();
                    }
                }
            }
        }
        *config_guard = new_config;
        self.generation.fetch_add(1, Ordering::SeqCst);
        // Readers observe the committed revision even if cancellation-safe cleanup stalls.
        drop(config_guard);
        record(
            LogType::McpProxy,
            LogStatus::Success,
            "mcp_proxy_config_committed",
        );
        let cleanup = operation(LogType::McpProxy, "mcp_proxy_config_cleanup");
        let result = tokio::time::timeout(CLEANUP_TIMEOUT, async {
            if disabling {
                self.drain_requests().await
            } else {
                finish_cleanup(
                    futures::future::join_all(
                        changed_services
                            .iter()
                            .map(|id| self.legacy_sessions.close_revoked_service_sessions(id)),
                    )
                    .await,
                )
            }
        })
        .await
        .map_err(|_| cleanup_timeout("timed out cleaning up committed MCP configuration"))
        .and_then(|result| result);
        cleanup.finish(&result);
        if result.is_err() {
            self.budget.record_cleanup_failure();
            record(
                LogType::McpProxy,
                LogStatus::Error,
                "mcp_proxy_config_committed_cleanup_failed",
            );
        }

        Ok(())
    }

    pub async fn shutdown(&self, deadline: Duration) -> Result<(), AppError> {
        self.stopped.cancel();
        let service = self.clone();
        let operation = Arc::new(operation(LogType::McpProxy, "mcp_proxy_shutdown"));
        let worker_operation = operation.clone();
        tokio::spawn(async move {
            let result = service.shutdown_owned(deadline).await;
            worker_operation.finish(&result);
            result
        })
        .await
        .map_err(|error| {
            let error = AppError::configuration(format!("MCP proxy shutdown task failed: {error}"));
            operation.finish::<()>(&Err(error.clone()));
            error
        })?
    }

    async fn shutdown_owned(&self, deadline: Duration) -> Result<(), AppError> {
        let result = tokio::time::timeout(deadline, async {
            let _update = self.updates.lock().await;
            self.drain_requests().await?;
            self.generation.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .await
        .map_err(|_| cleanup_timeout("timed out waiting for MCP proxy shutdown"))
        .and_then(|result| result);
        if result.is_err() {
            self.budget.record_cleanup_failure();
        }
        result?;
        Ok(())
    }

    async fn drain_requests(&self) -> Result<(), AppError> {
        let admission = self.admission.write().await;
        let cleanup = self.legacy_sessions.close_all().await;
        drop(admission);
        cleanup?;
        if self.budget.cleanup_failed() {
            return Err(AppError::configuration(
                "MCP process cleanup failed; outcome uncertain",
            ));
        }
        self.budget.wait_idle().await;
        Ok(())
    }

    pub async fn join_cleanup(&self) {
        // Shutdown has revoked new requests; drain handoffs before taking admission.
        self.stopped.cancel();
        self.legacy_sessions.join_cleanup().await;
        let admission = self.admission.write().await;
        if self.legacy_sessions.close_all().await.is_err() {
            self.budget.record_cleanup_failure();
        }
        let owners = self.budget.active_processes();
        for result in
            futures::future::join_all(owners.iter().map(|owner| owner.close(CloseReason::Normal)))
                .await
        {
            if result.is_err() {
                self.budget.record_cleanup_failure();
            }
        }
        drop(admission);
        self.legacy_sessions.join_cleanup().await;
    }
}

/// Build the MCP proxy router from a service handle. Kept outside
/// `impl ProxyService` so state definition and route assembly stay separate:
/// handlers consume `ProxyService` one-way, `ProxyService` never builds routing.
pub fn router(service: ProxyService) -> axum::Router {
    http::create_router(service)
}

fn cleanup_timeout(message: &'static str) -> AppError {
    record(
        LogType::McpProxy,
        LogStatus::Error,
        "mcp_proxy_cleanup_timeout",
    );
    AppError::configuration(message)
}
