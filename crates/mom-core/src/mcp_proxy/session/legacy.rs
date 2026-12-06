use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::session::{ServerSseMessage, SessionManager};
use futures::StreamExt as _;
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::logging::{operation, record, LogStatus, LogType};
use crate::mcp_proxy::process::{CloseReason, ProcessOwner};
use crate::mcp_proxy::CLEANUP_TIMEOUT;

type CloseReceiver = watch::Receiver<Option<Result<(), AppError>>>;

/// A single proxied MCP session: wraps the SDK transport session, the child
/// process owner, and the I/O bridge task. Lifecycle is managed by
/// `LegacySessionManager` in the parent module.
pub struct LegacySession {
    id: Arc<str>,
    service_id: String,
    manager: Arc<LocalSessionManager>,
    owner: ProcessOwner,
    // Bridge task is pub(in crate::mcp_proxy) so tests can inject a
    // replacement task handle to simulate blocked or failing bridges.
    pub(in crate::mcp_proxy) task: Mutex<Option<JoinHandle<Result<(), AppError>>>>,
    last_activity: Arc<Mutex<Instant>>,
    idle_timeout: Duration,
    bridge_cancel: CancellationToken,
    pub(super) proxy_token: CancellationToken,
    close_coordinator: StdMutex<Option<CloseReceiver>>,
}

impl LegacySession {
    /// Construct a new session. Called only by `LegacySessionManager::create_session_owned`.
    pub(super) fn new(
        id: Arc<str>,
        service_id: String,
        manager: Arc<LocalSessionManager>,
        owner: ProcessOwner,
        idle_timeout: Duration,
        task: Mutex<Option<JoinHandle<Result<(), AppError>>>>,
        bridge_cancel: CancellationToken,
        proxy_token: CancellationToken,
    ) -> Self {
        Self {
            id,
            service_id,
            manager,
            owner,
            last_activity: Arc::new(Mutex::new(Instant::now())),
            idle_timeout,
            task,
            bridge_cancel,
            proxy_token,
            close_coordinator: StdMutex::new(None),
        }
    }

    /// The session identifier — set in the `Mcp-Session-Id` response header
    /// and used to route subsequent requests. Visible only within the session module.
    pub(in crate::mcp_proxy) fn id(&self) -> &str {
        &self.id
    }

    /// Clone the registry key `Arc` without copying the string.
    pub(super) fn id_arc(&self) -> Arc<str> {
        Arc::clone(&self.id)
    }

    /// The service identifier this session was opened for.
    pub(super) fn service_id(&self) -> &str {
        &self.service_id
    }

    /// True when this session belongs to the given service.
    pub fn matches_service(&self, service_id: &str) -> bool {
        self.service_id == service_id
    }

    /// The process identifier for this session's child (from `ProcessOwner::summary`).
    pub(in crate::mcp_proxy) fn process_id(&self) -> String {
        self.owner.summary().0
    }

    /// True when the session's child process has exited.
    #[cfg(test)]
    pub(in crate::mcp_proxy) fn is_process_closed(&self) -> bool {
        self.owner.is_closed()
    }

    /// True when the proxy token for this session has been cancelled.
    pub(super) fn is_revoked(&self) -> bool {
        self.proxy_token.is_cancelled()
    }

    /// Run the MCP `initialize` handshake and return the result message.
    pub(in crate::mcp_proxy) async fn initialize(
        &self,
        message: rmcp::model::ClientJsonRpcMessage,
    ) -> Result<
        rmcp::model::ServerJsonRpcMessage,
        <LocalSessionManager as SessionManager>::Error,
    > {
        self.manager.initialize_session(&self.id, message).await
    }

    /// Open an SSE stream for a request and stream responses back.
    pub(in crate::mcp_proxy) async fn create_stream(
        &self,
        message: rmcp::model::ClientJsonRpcMessage,
    ) -> Result<
        futures::stream::BoxStream<'static, ServerSseMessage>,
        <LocalSessionManager as SessionManager>::Error,
    > {
        open_stream(Arc::clone(&self.id), Arc::clone(&self.manager), message).await
    }

    /// Accept a notification or response message without streaming.
    pub(in crate::mcp_proxy) async fn accept_message(
        &self,
        message: rmcp::model::ClientJsonRpcMessage,
    ) -> Result<(), <LocalSessionManager as SessionManager>::Error> {
        self.manager.accept_message(&self.id, message).await
    }

    /// Open a standalone SSE stream (GET resumption).
    pub(in crate::mcp_proxy) async fn create_standalone_stream(
        &self,
    ) -> Result<
        futures::stream::BoxStream<'static, ServerSseMessage>,
        <LocalSessionManager as SessionManager>::Error,
    > {
        open_standalone_stream(Arc::clone(&self.id), Arc::clone(&self.manager)).await
    }

    pub(in crate::mcp_proxy) async fn touch(&self) {
        *self.last_activity.lock().await = Instant::now();
    }

    pub(super) async fn is_expired(&self) -> bool {
        let last = *self.last_activity.lock().await;
        last.elapsed() > self.idle_timeout
    }

    pub(in crate::mcp_proxy) async fn close(self: &Arc<Self>) -> Result<(), AppError> {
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

    pub(super) async fn close_joined(self: &Arc<Self>) -> Result<(), AppError> {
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

pub(crate) fn finish_cleanup(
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

// Free async helpers that own the Arc values so the RPITIT-captured lifetime
// from LocalSessionManager's trait impl does not leak into LegacySession method
// return types. Each function takes ownership of id and manager, calls the SDK,
// then boxes the resulting stream so callers receive a concrete BoxStream.

async fn open_stream(
    id: Arc<str>,
    manager: Arc<LocalSessionManager>,
    message: rmcp::model::ClientJsonRpcMessage,
) -> Result<
    futures::stream::BoxStream<'static, ServerSseMessage>,
    <LocalSessionManager as SessionManager>::Error,
> {
    Ok(manager.create_stream(&id, message).await?.boxed())
}

async fn open_standalone_stream(
    id: Arc<str>,
    manager: Arc<LocalSessionManager>,
) -> Result<
    futures::stream::BoxStream<'static, ServerSseMessage>,
    <LocalSessionManager as SessionManager>::Error,
> {
    Ok(manager.create_standalone_stream(&id).await?.boxed())
}
