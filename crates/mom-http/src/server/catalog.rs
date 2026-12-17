use super::*;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/capabilities", get(capabilities))
        .route("/api/v1/groups", get(groups))
        .route("/api/v1/groups/current", get(current_group))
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
