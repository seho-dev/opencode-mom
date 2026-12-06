use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::session::SessionManager;
use rmcp::transport::Transport;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::logging::{record, LogStatus, LogType};
use crate::mcp_proxy::config::ProxyServiceConfig;
use crate::mcp_proxy::process::{CloseReason, OwnerPermit, ProcessConfig, ProcessOwner};
use std::time::Duration;

use super::finish_cleanup;

pub(super) struct SpawnedSession {
    pub(super) id: std::sync::Arc<str>,
    pub(super) owner: ProcessOwner,
    pub(super) task: tokio::sync::Mutex<Option<JoinHandle<Result<(), AppError>>>>,
    pub(super) bridge_cancel: CancellationToken,
}

/// Spawn the I/O bridge between the SDK HTTP transport and the child process.
/// Returns a `SpawnedSession` on success; on error both the SDK session and
/// any partially-started owner are closed before returning.
pub(super) async fn spawn_session(
    sdk_manager: &std::sync::Arc<LocalSessionManager>,
    service: &ProxyServiceConfig,
    permit: OwnerPermit,
    proxy_token: CancellationToken,
) -> Result<SpawnedSession, AppError> {
    let (executable, args) = service
        .command
        .split_first()
        .filter(|(executable, _)| !executable.is_empty())
        .ok_or_else(|| AppError::validation("MCP service command argv cannot be empty"))?;
    let (id, mut http) = sdk_manager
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

    let owner = match ProcessOwner::spawn(cmd, permit, process_config) {
        Ok(owner) => owner,
        Err(e) => {
            let error = AppError::configuration(format!("failed to spawn service process: {e}"));
            if let Err(cleanup) = sdk_manager.close_session(&id).await {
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
            let (sdk, owner_close) = tokio::join!(
                sdk_manager.close_session(&id),
                owner.close(CloseReason::Normal)
            );
            return Err(finish_cleanup([
                Err(error.clone()),
                sdk.map_err(|e| AppError::configuration(format!("close MCP SDK session: {e}"))),
                owner_close
                    .map(|_| ())
                    .map_err(|e| AppError::configuration(format!("close MCP process owner: {e}"))),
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

    // I/O bridge: relays messages between the SDK HTTP transport and the
    // child process until either side closes or a cancellation fires.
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

        let (transport, owner_close, http_close) = tokio::join!(
            process_transport.close(),
            owner_clone.close(CloseReason::Normal),
            http.close(),
        );
        let result = finish_cleanup([
            transport
                .map_err(|e| AppError::configuration(format!("close MCP process transport: {e}"))),
            owner_close
                .map(|_| ())
                .map_err(|e| AppError::configuration(format!("close MCP process owner: {e}"))),
            http_close
                .map_err(|e| AppError::configuration(format!("close MCP HTTP transport: {e}"))),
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

    Ok(SpawnedSession {
        id,
        owner,
        task: tokio::sync::Mutex::new(Some(task)),
        bridge_cancel,
    })
}
