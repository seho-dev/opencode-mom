use super::*;
use mom_core::opencode::plugins::{self, PluginRemovalPlan, PluginRemovalTarget};

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/plugins/runtime", get(runtime))
        .route("/api/v1/plugins/update", post(update))
        .route("/api/v1/plugins/removal-preview", post(preview))
        .route("/api/v1/plugins/remove", post(remove))
        .layer(DefaultBodyLimit::max(1024 * 1024))
}

async fn runtime(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| plugins::list(&paths)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    target: String,
}

async fn update(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Update>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        plugins::update(&paths, &body.target).map(|_| ())
    })
    .await
}

async fn preview(
    State(owner): State<Arc<Management>>,
    body: Result<Json<PluginRemovalTarget>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let target = match body {
        Ok(Json(target)) => target,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, false, move |paths| {
        plugins::prepare_removal(&paths, target)
    })
    .await
}

async fn remove(
    State(owner): State<Arc<Management>>,
    body: Result<Json<PluginRemovalPlan>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let plan = match body {
        Ok(Json(plan)) => plan,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        let _write = mom_core::models::config_write_lock();
        plugins::remove_declaration(&paths, plan).map_err(|error| {
            if error.outcome.is_some() {
                error
            } else {
                error.with_outcome(mom_core::error::MutationDisposition::Unknown)
            }
        })
    })
    .await
}
