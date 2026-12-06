use super::*;
use mom_core::mcp_proxy::dto::{McpProxyServerDto, McpProxySettingsDto, ProxyHttpSnapshot};

/// 64 KiB: covers a single server DTO with environment variables and
/// settings payloads, with headroom for JSON envelope overhead.
const PROXY_WRITE_LIMIT: usize = 64 * 1024;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/proxy/state", get(state))
        .route("/api/v1/proxy/processes", get(processes))
        .route("/api/v1/proxy/servers/{id}", get(server))
        .route("/api/v1/proxy/servers/import", post(import_server))
        .route(
            "/api/v1/external-http/settings",
            get(http_settings).put(save_http_settings),
        )
        .merge(
            Router::new()
                .route("/api/v1/proxy/processes/close", post(close_process))
                .route("/api/v1/proxy/settings", get(settings).put(save_settings))
                .route("/api/v1/proxy/servers/create", post(create_server))
                .route("/api/v1/proxy/servers/update", post(update_server))
                .route("/api/v1/proxy/servers/delete", post(delete_server))
                .route("/api/v1/external-http/key/rotate", post(rotate_key))
                .layer(DefaultBodyLimit::max(PROXY_WRITE_LIMIT)),
        )
}

async fn processes(State(owner): State<Arc<Management>>) -> Response {
    let Some(proxy) = owner.hooks.proxy.clone() else {
        return unavailable();
    };
    match owner
        .work
        .run(async move {
            let (generation, owners) = proxy.process_snapshot().await;
            let processes = owners
                .iter()
                .map(|owner| {
                    let (id, service_id, uptime) = owner.summary();
                    json!({"id":id,"serviceId":service_id,"pid":owner.pid(),"uptime":uptime})
                })
                .collect::<Vec<_>>();
            json!({"generation":generation,"processes":processes})
        })
        .await
    {
        Ok(data) => Json(json!({"ok":true,"data":data})).into_response(),
        Err(error) => core_failure(error),
    }
}

async fn close_process(
    State(owner): State<Arc<Management>>,
    body: Result<
        Json<mom_core::mcp_proxy::dto::CloseMcpProxyUnitRequest>,
        axum::extract::rejection::JsonRejection,
    >,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(proxy) = owner.hooks.proxy.clone() else {
        return unsupported_mutation("Owned runtime unavailable");
    };
    match owner
        .work
        .run_mutation(async move {
            proxy
                .close_unit(&body.unit_id, body.expected_generation)
                .await
                .map_err(|error| {
                    if error.outcome.is_some() {
                        error
                    } else {
                        let disposition = match error.code {
                            mom_core::error::ErrorCode::ValidationFailed
                            | mom_core::error::ErrorCode::NotFound => {
                                mom_core::error::MutationDisposition::NotDispatched
                            }
                            _ => mom_core::error::MutationDisposition::Unknown,
                        };
                        error.with_outcome(disposition)
                    }
                })
        })
        .await
    {
        Ok(data) => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

async fn import_server(
    State(owner): State<Arc<Management>>,
    body: Result<
        Json<mom_core::mcp_proxy::dto::ImportMcpProxyServerRequest>,
        axum::extract::rejection::JsonRejection,
    >,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, false, move |paths| {
        mom_core::mcp_proxy::dto::import_server(&paths, body)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServerWrite {
    server: McpProxyServerDto,
    expected_revision: u64,
}

async fn create_server(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ServerWrite>, axum::extract::rejection::JsonRejection>,
) -> Response {
    write_server(owner, body, true).await
}

async fn update_server(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ServerWrite>, axum::extract::rejection::JsonRejection>,
) -> Response {
    write_server(owner, body, false).await
}

async fn write_server(
    owner: Arc<Management>,
    body: Result<Json<ServerWrite>, axum::extract::rejection::JsonRejection>,
    create: bool,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(proxy) = owner.hooks.proxy.clone() else {
        return unsupported_mutation("Owned runtime unavailable");
    };
    let result = owner
        .work
        .run_mutation(async move {
            let event = if create {
                "mcp_proxy_server_create"
            } else {
                "mcp_proxy_server_update"
            };
            let operation =
                mom_core::logging::operation(mom_core::logging::LogType::McpProxy, event);
            let result = async {
                let mut config = proxy.config().await;
                let index = config
                    .services
                    .iter()
                    .position(|service| service.id == body.server.id);
                if create && index.is_some() {
                    return Err(mom_core::error::AppError::validation(
                        "Proxy server already exists",
                    )
                    .with_outcome(mom_core::error::MutationDisposition::NotDispatched));
                }
                if !create && index.is_none() {
                    return Err(
                        mom_core::error::AppError::not_found("Proxy server not found")
                            .with_outcome(mom_core::error::MutationDisposition::NotDispatched),
                    );
                }
                let service =
                    mom_core::mcp_proxy::dto::server_config_from_dto(body.server).map_err(
                        |error| {
                            error.with_outcome(mom_core::error::MutationDisposition::NotDispatched)
                        },
                    )?;
                let response = mom_core::mcp_proxy::dto::server_dto_from_config(&service);
                if let Some(index) = index {
                    config.services[index] = service;
                } else {
                    config.services.push(service);
                }
                proxy.save_config(config, body.expected_revision).await?;
                Ok(response)
            }
            .await;
            operation.finish(&result);
            result
        })
        .await;
    match result {
        Ok(data) => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServerDelete {
    id: String,
    expected_revision: u64,
}

async fn delete_server(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ServerDelete>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(proxy) = owner.hooks.proxy.clone() else {
        return unsupported_mutation("Owned runtime unavailable");
    };
    let result = owner
        .work
        .run_mutation(async move {
            let operation = mom_core::logging::operation(
                mom_core::logging::LogType::McpProxy,
                "mcp_proxy_server_delete",
            );
            let result = async {
                let mut config = proxy.config().await;
                let index = config
                    .services
                    .iter()
                    .position(|service| service.id == body.id)
                    .ok_or_else(|| {
                        mom_core::error::AppError::not_found("Proxy server not found")
                            .with_outcome(mom_core::error::MutationDisposition::NotDispatched)
                    })?;
                config.services.remove(index);
                proxy.save_config(config, body.expected_revision).await
            }
            .await;
            operation.finish(&result);
            result
        })
        .await;
    match result {
        Ok(data) => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

async fn save_http_settings(
    State(owner): State<Arc<Management>>,
    body: Result<
        Json<mom_core::http_server::MomHttpSettings>,
        axum::extract::rejection::JsonRejection,
    >,
) -> Response {
    let settings = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let (Some(proxy), Some(http)) = (owner.hooks.proxy.clone(), owner.hooks.http.clone()) else {
        return unsupported_mutation("Owned runtime unavailable");
    };
    let result = owner
        .work
        .run_mutation(async move {
            http.set_settings_with_cleanup(
                settings,
                async move { proxy.revoke_http_requests().await },
            )
            .await
        })
        .await;
    match result {
        Ok(data) => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

async fn rotate_key(State(owner): State<Arc<Management>>) -> Response {
    let (Some(proxy), Some(http)) = (owner.hooks.proxy.clone(), owner.hooks.http.clone()) else {
        return unsupported_mutation("Owned runtime unavailable");
    };
    let result = owner
        .work
        .run_mutation(async move {
            http.rotate_key(async move { proxy.revoke_http_requests().await })
                .await
        })
        .await;
    match result {
        Ok(data) => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

fn unavailable() -> Response {
    failure(
        StatusCode::SERVICE_UNAVAILABLE,
        "unsupported_capability",
        "Owned runtime unavailable",
    )
}

async fn state(State(owner): State<Arc<Management>>) -> Response {
    let (Some(proxy), Some(http)) = (owner.hooks.proxy.clone(), owner.hooks.http.clone()) else {
        return unavailable();
    };
    let settings = http.settings().await;
    let snapshot = ProxyHttpSnapshot {
        bound_addr: http.bound_addr().await,
        port: settings.port,
        allow_lan: settings.allow_lan,
        auth_ready: http.auth_ready(),
    };
    let task = async move { mom_core::mcp_proxy::dto::proxy_state(&proxy, snapshot).await };
    match owner.work.run(task).await {
        Ok(Ok(data)) => Json(json!({"ok":true,"data":data})).into_response(),
        Ok(Err(error)) | Err(error) => core_failure(error),
    }
}

async fn settings(State(owner): State<Arc<Management>>) -> Response {
    let Some(proxy) = owner.hooks.proxy.clone() else {
        return unavailable();
    };
    match owner
        .work
        .run(async move {
            let config = proxy.config().await;
            McpProxySettingsDto {
                enabled: config.gateway.enabled,
                idle_timeout: config.gateway.idle_timeout_secs,
                max_units: config.gateway.max_units,
                revision: config.revision,
            }
        })
        .await
    {
        Ok(data) => Json(json!({"ok":true,"data":data})).into_response(),
        Err(error) => core_failure(error),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsWrite {
    settings: McpProxySettingsDto,
    expected_revision: u64,
}

async fn save_settings(
    State(owner): State<Arc<Management>>,
    body: Result<Json<SettingsWrite>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(proxy) = owner.hooks.proxy.clone() else {
        return unsupported_mutation("Owned runtime unavailable");
    };
    let result = owner
        .work
        .run_mutation(async move {
            let operation = mom_core::logging::operation(
                mom_core::logging::LogType::McpProxy,
                "mcp_proxy_settings_save",
            );
            let result = proxy
                .save_gateway_settings(
                    mom_core::mcp_proxy::config::GatewaySettings {
                        enabled: body.settings.enabled,
                        idle_timeout_secs: body.settings.idle_timeout,
                        max_units: body.settings.max_units,
                    },
                    body.expected_revision,
                )
                .await;
            operation.finish(&result);
            result
        })
        .await;
    match result {
        Ok(data) => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

async fn server(
    State(owner): State<Arc<Management>>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    let Some(proxy) = owner.hooks.proxy.clone() else {
        return unavailable();
    };
    match owner
        .work
        .run(async move {
            let config = proxy.config().await;
            config
                .services
                .iter()
                .find(|service| service.id == id)
                .map(|s| mom_core::mcp_proxy::dto::server_dto_from_config(s))
                .ok_or_else(|| mom_core::error::AppError::not_found("Proxy server not found"))
        })
        .await
    {
        Ok(Ok(data)) => Json(json!({"ok":true,"data":data})).into_response(),
        Ok(Err(error)) | Err(error) => core_failure(error),
    }
}

async fn http_settings(State(owner): State<Arc<Management>>) -> Response {
    let Some(http) = owner.hooks.http.clone() else {
        return unavailable();
    };
    match owner.work.run(async move { http.settings().await }).await {
        Ok(data) => Json(json!({"ok":true,"data":data})).into_response(),
        Err(error) => core_failure(error),
    }
}
