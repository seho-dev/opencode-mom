use super::*;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/logging", get(state).put(enabled))
        .route("/api/v1/logging/query", post(query))
        .route("/api/v1/logging/clear", post(clear))
}

fn unavailable() -> Response {
    failure(
        StatusCode::SERVICE_UNAVAILABLE,
        "unsupported_capability",
        "Logging unavailable",
    )
}

async fn state(State(owner): State<Arc<Management>>) -> Response {
    let Some(logging) = owner.hooks.logging.clone() else {
        return unavailable();
    };
    providers::execute(owner, false, move |_| Ok(logging.state())).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enabled {
    enabled: bool,
}

async fn enabled(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Enabled>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(logging) = owner.hooks.logging.clone() else {
        return unsupported_mutation("Logging unavailable");
    };
    providers::execute(owner, true, move |_| {
        logging.set_enabled(body.enabled).map_err(uncertain)
    })
    .await
}

async fn query(
    State(owner): State<Arc<Management>>,
    body: Result<Json<mom_core::logging::LogQuery>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let Some(logging) = owner.hooks.logging.clone() else {
        return unavailable();
    };
    providers::execute(owner, false, move |_| logging.query(body)).await
}

async fn clear(State(owner): State<Arc<Management>>) -> Response {
    let Some(logging) = owner.hooks.logging.clone() else {
        return unsupported_mutation("Logging unavailable");
    };
    providers::execute(owner, true, move |_| logging.clear().map_err(uncertain)).await
}

fn uncertain(error: mom_core::error::AppError) -> mom_core::error::AppError {
    if error.outcome.is_some() {
        error
    } else {
        error.with_outcome(mom_core::error::MutationDisposition::Unknown)
    }
}
