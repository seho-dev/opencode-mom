use std::borrow::Cow;
use std::time::Duration;

use rmcp::{
    model::*,
    service::{NotificationContext, RequestContext, Service, SubscriptionContext},
    transport::{async_rw::AsyncRwTransport, Transport},
    RoleServer, ServerHandler,
};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

use std::sync::Arc;

use crate::logging::{operation, record, LogStatus, LogType};
use crate::mcp_proxy::config::ProxyServiceConfig;
use crate::mcp_proxy::process::{CloseReason, OwnerBudget, ProcessConfig, ProcessOwner};

use super::{finish_cleanup, Observation};

#[derive(Clone)]
pub struct ModernBridge {
    service: ProxyServiceConfig,
    budget: OwnerBudget,
    events: Option<tokio::sync::mpsc::UnboundedSender<Observation>>,
    admission: Arc<RwLock<()>>,
    http_token: CancellationToken,
    proxy_token: CancellationToken,
}

impl ModernBridge {
    pub fn new(
        service: ProxyServiceConfig,
        budget: OwnerBudget,
        events: Option<tokio::sync::mpsc::UnboundedSender<Observation>>,
        admission: Arc<RwLock<()>>,
        http_token: CancellationToken,
        proxy_token: CancellationToken,
    ) -> Self {
        Self {
            service,
            budget,
            events,
            admission,
            http_token,
            proxy_token,
        }
    }

    pub async fn forward(
        &self,
        request: ClientJsonRpcMessage,
        context: RequestContext<RoleServer>,
    ) -> Result<ServerResult, ErrorData> {
        let owner = self.clone();
        let request_token = context.ct.child_token();
        // The owned worker must also stop when the SDK drops its forwarding future.
        let guard = request_token.clone().drop_guard();
        let handle = tokio::spawn(async move {
            let forward = operation(LogType::McpProxy, "mcp_proxy_forward");
            let result = owner.forward_owned(request, context, request_token).await;
            forward.finish(
                &result
                    .as_ref()
                    .map(|_| ())
                    .map_err(|_| crate::error::AppError::configuration("MCP forwarding failed")),
            );
            result
        });
        let result = handle
            .await
            .map_err(|_| ErrorData::internal_error("MCP forwarding task failed", None))?;
        guard.disarm();
        result
    }

    async fn forward_owned(
        &self,
        request: ClientJsonRpcMessage,
        context: RequestContext<RoleServer>,
        request_token: CancellationToken,
    ) -> Result<ServerResult, ErrorData> {
        let _admission = tokio::select! {
            biased;
            _ = request_token.cancelled() => return Err(ErrorData::internal_error("request cancelled", None)),
            _ = self.http_token.cancelled() => return Err(ErrorData::internal_error("request cancelled", None)),
            _ = self.proxy_token.cancelled() => return Err(ErrorData::internal_error("request cancelled", None)),
            admission = self.admission.read() => admission,
        };
        if request_token.is_cancelled()
            || self.http_token.is_cancelled()
            || self.proxy_token.is_cancelled()
        {
            return Err(ErrorData::internal_error("request cancelled", None));
        }

        let permit = self
            .budget
            .try_acquire()
            .map_err(|_| ErrorData::internal_error("process owner budget exhausted", None))?;

        let (executable, args) = self
            .service
            .command
            .split_first()
            .filter(|(executable, _)| !executable.is_empty())
            .ok_or_else(|| {
                ErrorData::internal_error("MCP service command argv cannot be empty", None)
            })?;
        let mut cmd = tokio::process::Command::new(executable);
        cmd.args(args)
            .current_dir(&self.service.cwd)
            .envs(&self.service.environment);

        let process_config = ProcessConfig {
            graceful_timeout: Duration::from_millis(300),
            kill_timeout: Duration::from_secs(self.service.timeouts.startup_secs.max(2)),
        };

        let owner = ProcessOwner::spawn(cmd, permit, process_config).map_err(|e| {
            ErrorData::internal_error(format!("failed to spawn process: {e}"), None)
        })?;
        let pipes = (|| {
            owner.identify(&self.service.id);
            owner.activate().map_err(|error| {
                ErrorData::internal_error(format!("failed to activate process: {error}"), None)
            })?;
            let stdin = owner
                .take_stdin()
                .ok_or_else(|| ErrorData::internal_error("stdin unavailable", None))?;
            let stdout = owner
                .take_stdout()
                .ok_or_else(|| ErrorData::internal_error("stdout unavailable", None))?;
            Ok::<_, ErrorData>((stdin, stdout))
        })();
        let (stdin, stdout) = match pipes {
            Ok(pipes) => pipes,
            Err(error) => {
                if let Err(cleanup) = owner.close(CloseReason::Normal).await {
                    record(
                        LogType::McpProxy,
                        LogStatus::Error,
                        "mcp_proxy_bridge_cleanup_failed",
                    );

                    return Err(ErrorData::internal_error(
                        format!("{error}; {cleanup}"),
                        None,
                    ));
                }

                return Err(error);
            }
        };

        let pid = owner.pid().unwrap_or(0);
        if let Some(ref tx) = self.events {
            let _ = tx.send(Observation::Started(pid));
        }

        let mut process_transport =
            AsyncRwTransport::new_client(stdout, stdin).with_max_line_length(8 * 1024 * 1024);

        let cancelled = async {
            tokio::select! {
                _ = request_token.cancelled() => {},
                _ = self.http_token.cancelled() => {},
                _ = self.proxy_token.cancelled() => {},
            }
        };
        tokio::pin!(cancelled);
        let sent = tokio::select! {
            biased;
            _ = &mut cancelled => {
                record(LogType::McpProxy, LogStatus::Success, "mcp_proxy_forward_cancelled");
                Err(ErrorData::internal_error("request cancelled; outcome uncertain", None))
            },
            sent = tokio::time::timeout(
                Duration::from_secs(self.service.timeouts.execution_secs),
                process_transport.send(request),
            ) => match sent {
                Ok(result) => result.map_err(|error| {
                    record(LogType::McpProxy, LogStatus::Error, "mcp_proxy_backend_send_failed");
                    ErrorData::internal_error(format!("failed to send request to process: {error}"), None)
                }),
                Err(_) => {
                    record(LogType::McpProxy, LogStatus::Error, "mcp_proxy_forward_timeout");
                    Err(ErrorData::internal_error("timed out sending request to process; outcome uncertain", None))
                },
            },
        };
        let result = match sent {
            Err(error) => Err(error),
            Ok(()) => {
                record(
                    LogType::McpProxy,
                    LogStatus::Success,
                    "mcp_proxy_backend_sent",
                );
                loop {
                    tokio::select! {
                        biased;
                        _ = &mut cancelled => {
                            record(LogType::McpProxy, LogStatus::Success, "mcp_proxy_forward_cancelled");
                            let cancel_msg = ClientJsonRpcMessage::notification(
                                ClientNotification::CancelledNotification(CancelledNotification::new(
                                    CancelledNotificationParam::new(Some(context.id.clone()), None),
                                )),
                            );
                            let seen = tokio::time::timeout(Duration::from_secs(1), async {
                                if process_transport.send(cancel_msg).await.is_err() {
                                    return false;
                                }
                                loop {
                                    let reply = process_transport.receive().await;
                                    let Some(msg) = reply else { break false; };
                                    if matches!(&msg,
                                        JsonRpcMessage::Notification(reply)
                                            if matches!(&reply.notification,
                                                ServerNotification::ProgressNotification(progress)
                                                    if matches!(&progress.params.progress_token.0,
                                                        NumberOrString::String(token) if token.as_ref() == "cancel-seen"
                                                    )
                                            )
                                    ) {
                                        break true;
                                    }
                                }
                            }).await.unwrap_or(false);
                            if seen {
                                if let Some(ref tx) = self.events {
                                    let _ = tx.send(Observation::Cancelled(context.id.clone()));
                                }
                            }
                            break Err(ErrorData::internal_error("HTTP stream cancelled; outcome uncertain", None));
                        }
                        reply = process_transport.receive() => match reply {
                            Some(JsonRpcMessage::Response(reply)) => {
                                if reply.id != context.id {
                                    record(LogType::McpProxy, LogStatus::Error, "mcp_proxy_backend_response_mismatch");
                                    break Err(ErrorData::internal_error("backend response ID mismatch", None));
                                }
                                break Ok(reply.result);
                            }
                            Some(JsonRpcMessage::Error(reply)) => {
                                if reply.id.as_ref() != Some(&context.id) {
                                    record(LogType::McpProxy, LogStatus::Error, "mcp_proxy_backend_response_mismatch");
                                    break Err(ErrorData::internal_error("backend response ID mismatch", None));
                                }
                                break Err(reply.error);
                            }
                            Some(JsonRpcMessage::Notification(reply)) => {
                                tokio::select! {
                                    biased;
                                    _ = &mut cancelled => {
                                        record(LogType::McpProxy, LogStatus::Success, "mcp_proxy_forward_cancelled");
                                        break Err(ErrorData::internal_error("HTTP stream cancelled; outcome uncertain", None));
                                    },
                                    _ = context.peer.send_notification(reply.notification) => {},
                                }
                            }
                            Some(JsonRpcMessage::Request(_)) => {
                                record(LogType::McpProxy, LogStatus::Error, "mcp_proxy_backend_request_unsupported");
                                break Err(ErrorData::internal_error("modern backend emitted active request", None));
                            }
                            None => {
                                record(LogType::McpProxy, LogStatus::Error, "mcp_proxy_backend_closed");
                                break Err(ErrorData::internal_error("backend closed", None));
                            }
                        }
                    }
                }
            }
        };

        let (transport, cleanup) =
            tokio::join!(process_transport.close(), owner.close(CloseReason::Normal));
        let cleanup = finish_cleanup([
            transport.map_err(|error| {
                crate::error::AppError::configuration(format!(
                    "close MCP process transport: {error}"
                ))
            }),
            cleanup.map(|_| ()).map_err(|error| {
                crate::error::AppError::configuration(format!("close MCP process owner: {error}"))
            }),
        ]);

        if let Err(error) = cleanup {
            owner.budget().record_cleanup_failure();
            record(
                LogType::McpProxy,
                LogStatus::Error,
                "mcp_proxy_bridge_cleanup_failed",
            );

            return Err(ErrorData::internal_error(
                format!("MCP process cleanup failed; outcome uncertain: {error}"),
                None,
            ));
        }

        if let Some(ref tx) = self.events {
            let _ = tx.send(Observation::Closed(pid));
        }
        result
    }
}

impl ServerHandler for ModernBridge {
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(&[ProtocolVersion::V_2026_07_28])
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
        .with_server_info(Implementation::new(self.service.name.clone(), "1.0.0"))
    }

    async fn call_tool(
        &self,
        params: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let mut request = ClientRequest::CallToolRequest(CallToolRequest::new(params));
        *request.get_meta_mut() = context.meta.clone();
        let wire = ClientJsonRpcMessage::request(request, context.id.clone());
        match self.forward(wire, context).await? {
            ServerResult::CallToolResult(result) => Ok(result.into()),
            ServerResult::InputRequiredResult(result) => Ok(result.into()),
            _ => Err(ErrorData::internal_error("unexpected tool result", None)),
        }
    }

    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(requested.supported_by(&ServerHandler::get_info(self).capabilities))
    }

    async fn listen(&self, subscription: SubscriptionContext) -> Result<(), ErrorData> {
        let context = subscription.request_context().clone();
        let mut request =
            ClientRequest::SubscriptionsListenRequest(SubscriptionsListenRequest::new(
                SubscriptionsListenRequestParams::new(subscription.requested().clone()),
            ));
        *request.get_meta_mut() = context.meta.clone();
        self.forward(
            ClientJsonRpcMessage::request(request, context.id.clone()),
            context,
        )
        .await?;

        Ok(())
    }
}

#[derive(Clone)]
pub struct LowLevelBridge(pub(crate) ModernBridge);

impl Service<RoleServer> for LowLevelBridge {
    async fn handle_request(
        &self,
        mut request: ClientRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<ServerResult, ErrorData> {
        *request.get_meta_mut() = context.meta.clone();
        let mut result = self
            .0
            .forward(
                ClientJsonRpcMessage::request(request, context.id.clone()),
                context,
            )
            .await?;
        if let ServerResult::DiscoverResult(ref mut discovery) = result {
            discovery
                .supported_versions
                .retain(|version| version == &ProtocolVersion::V_2026_07_28);
        }

        Ok(result)
    }

    async fn handle_notification(
        &self,
        _: ClientNotification,
        _: NotificationContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Ok(())
    }

    fn get_info(&self) -> ServerConfig {
        ServerHandler::get_info(&self.0)
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        ServerHandler::supported_protocol_versions(&self.0)
    }
}
