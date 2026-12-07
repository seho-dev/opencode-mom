use super::*;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/opencode/status", get(status))
        .route("/api/v1/opencode/active-sessions", get(active_sessions))
        .route("/api/v1/opencode/target", axum::routing::put(set_target))
        .route("/api/v1/opencode/installation", get(installation))
        .route("/api/v1/opencode/update", get(update))
        .route("/api/v1/opencode/reload", post(reload))
        .route("/api/v1/opencode/models", get(models))
        .route("/api/v1/opencode/usage/records", get(usage_records))
        .route("/api/v1/opencode/usage/snapshot", post(usage_snapshot))
        .route("/api/v1/opencode/upgrade", post(upgrade))
        .route("/api/v1/prompt-generation", post(generate))
        .layer(DefaultBodyLimit::max(512 * 1024))
}

async fn active_sessions(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |_| {
        mom_core::opencode::active::active_sessions_via_service()
    })
    .await
}

async fn usage_records(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |_| {
        mom_core::opencode::token_usage::token_usage_records_via_service()
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Usage {
    refresh: bool,
    known_revision: Option<u64>,
}

async fn usage_snapshot(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Usage>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, false, move |_| {
        mom_core::opencode::token_usage::token_usage_snapshot(body.refresh, body.known_revision)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Upgrade {
    expected_binary_path: String,
    expected_version: String,
    target_version: String,
}

async fn upgrade(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Upgrade>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |_| {
        mom_core::opencode::installation::upgrade(
            &body.expected_binary_path,
            &body.expected_version,
            &body.target_version,
        )
        .map_err(|error| {
            if error.outcome.is_some() {
                error
            } else {
                error.with_outcome(mom_core::error::MutationDisposition::Unknown)
            }
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    url: Option<String>,
    password: Option<String>,
}

async fn set_target(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Target>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(setter) = owner.hooks.target_setter.clone() else {
        return unsupported_mutation("Target changes unavailable");
    };
    providers::execute(owner, true, move |_| setter(body.url, body.password)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogQuery {
    provider: Option<String>,
}

async fn models(
    State(owner): State<Arc<Management>>,
    axum::extract::Query(query): axum::extract::Query<CatalogQuery>,
) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::opencode::models::list_models_via_service(&paths, query.provider.as_deref())
    })
    .await
}

async fn generate(
    State(owner): State<Arc<Management>>,
    body: Result<
        Json<mom_core::opencode::generate::PromptGenerationRequest>,
        axum::extract::rejection::JsonRejection,
    >,
) -> Response {
    let request = match body {
        Ok(Json(request)) => request,
        Err(error) => return providers::invalid_json(error),
    };
    match owner
        .work
        .run_mutation(mom_core::opencode::generate::generate_prompt(request))
        .await
    {
        Ok(text) => {
            Json(json!({"ok":true,"data":text,"outcome":{"disposition":"applied"}})).into_response()
        }
        Err(error) => core_failure(error),
    }
}

async fn status(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |_| {
        mom_core::opencode::transport::get_status()
    })
    .await
}

async fn installation(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |_| {
        mom_core::opencode::installation::get_installation()
    })
    .await
}

async fn update(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |_| {
        mom_core::opencode::installation::check_for_update()
    })
    .await
}

async fn reload(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, true, |_| {
        mom_core::opencode::reload::reload_via_service().map(|_| ())
    })
    .await
}
