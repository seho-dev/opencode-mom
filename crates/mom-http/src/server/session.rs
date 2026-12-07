use super::*;
use serde::Deserialize;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/pairing", post(pair))
        .route("/api/v1/session", post(logout))
        .route("/api/v1/capabilities", get(capabilities))
        .route("/api/v1/groups", get(groups))
        .route("/api/v1/groups/current", get(current_group))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairingRequest {
    code: String,
}

async fn pair(
    State(owner): State<Arc<Management>>,
    body: Result<Json<PairingRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return failure(
            StatusCode::BAD_REQUEST,
            "validation_failed",
            "Invalid pairing request",
        );
    };
    // Exchange the pairing code for a cookie session. The browser never receives
    // the raw token; it is stored in an HttpOnly cookie so JS cannot read it.
    match owner.sessions.exchange_cookie(&body.code) {
        Some(token) => {
            let cookie = owner.boundary.session_cookie(&token);
            let mut response = Json(json!({"ok":true,"data":{}})).into_response();
            if let Ok(value) = HeaderValue::from_str(&cookie) {
                response.headers_mut().insert(header::SET_COOKIE, value);
            }
            response
        }
        None => failure(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "Pairing unavailable or rejected",
        ),
    }
}

async fn logout(State(owner): State<Arc<Management>>, request: Request) -> Response {
    // Bearer logout (CLI tooling / GUI).
    if let Some(token) = bearer(&request) {
        owner.sessions.revoke_bearer(token);
    }
    // Cookie logout: revoke the session and expire the cookie.
    if let Some(token) = extract_session_cookie(owner.boundary.cookie_name(), request.headers()) {
        owner.sessions.revoke_cookie(token);
    }
    let mut response = Json(json!({"ok":true,"data":null})).into_response();
    // Always send an expired cookie so the browser clears it on logout,
    // regardless of whether a valid cookie session existed.
    if cookie_auth(&owner, &request)
        || extract_session_cookie(owner.boundary.cookie_name(), request.headers()).is_some()
    {
        let expired = owner.boundary.expired_session_cookie();
        if let Ok(value) = HeaderValue::from_str(&expired) {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    response
}

async fn capabilities(State(owner): State<Arc<Management>>) -> Json<serde_json::Value> {
    Json(json!({
        "ok": true,
        "data": {
            "management": true,
            "groupsRead": owner.paths.is_some(),
            "groupsWrite": owner.paths.is_some(),
            "providersRead": owner.paths.is_some(),
            "providersWrite": owner.paths.is_some(),
            "modelsRead": owner.paths.is_some(),
            "modelsWrite": owner.paths.is_some(),
            "targetWrite": owner.hooks.target_setter.is_some(),
            "preferencesWrite": owner.hooks.preferences_saver.is_some(),
            "logging": owner.hooks.logging.is_some(),
            "projectsWrite": owner.paths.is_some(),
            "agentsRead": owner.paths.is_some(),
            "agentsWrite": owner.paths.is_some(),
            "notifications": owner.hooks.desktop_operation.is_some(),
            "island": owner.hooks.desktop_operation.is_some(),
            "proxy": owner.hooks.proxy.is_some(),
            "externalHttp": owner.hooks.http.is_some()
        }
    }))
}

async fn groups(State(owner): State<Arc<Management>>) -> Response {
    read_groups(owner, false).await
}

async fn current_group(State(owner): State<Arc<Management>>) -> Response {
    read_groups(owner, true).await
}

async fn read_groups(owner: Arc<Management>, current: bool) -> Response {
    let Some(paths) = owner.paths.clone() else {
        return failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            "Configuration unavailable",
        );
    };
    let result = owner
        .work
        .run(async move {
            tokio::task::spawn_blocking(move || {
                let config = mom_core::models::load_config(&paths.config_file())?;
                config.validate()?;

                // Attempt to read slim file once for hydration; non-fatal if absent or corrupt.
                let slim_doc = mom_core::document::JsoncDoc::read(
                    &paths.slim_file(),
                    mom_core::document::SLIM_SCHEMA,
                )
                .ok();

                let groups = config
                    .groups
                    .iter()
                    .map(|group| {
                        let mut obj = json!({
                            "id":group.id,
                            "name":group.name,
                            "type":group.group_type,
                            "enabled":group.is_enabled,
                            "selected":Some(group.id)==config.state.selected_group_id
                        });
                        // Hydrate slimAgentConfig from the group-owned preset (exact name match).
                        if let Some(doc) = &slim_doc {
                            if let Some(live) =
                                mom_core::projection::read_slim_agent_config(group, doc)
                            {
                                obj["slimAgentConfig"] = serde_json::Value::Object(live);
                            }
                        }
                        obj
                    })
                    .collect::<Vec<_>>();
                let data = if current {
                    groups
                        .into_iter()
                        .find(|group| group["selected"] == true)
                        .unwrap_or(serde_json::Value::Null)
                } else {
                    json!(groups)
                };
                Ok::<_, mom_core::error::AppError>(data)
            })
            .await
            .map_err(|_| {
                mom_core::error::AppError::configuration("Configuration worker unavailable")
            })?
        })
        .await;
    match result {
        Ok(Ok(groups)) => Json(json!({"ok":true,"data":groups})).into_response(),
        Ok(Err(error)) | Err(error) => core_failure(error),
    }
}
