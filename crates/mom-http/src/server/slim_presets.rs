use super::*;
use axum::extract::Path;
use axum::routing::delete;
use serde::Deserialize;
use serde_json::Value;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/slim-presets", get(list).put(upsert))
        .route("/api/v1/slim-presets/{name}", delete(delete_preset))
        .layer(DefaultBodyLimit::max(64 * 1024))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upsert {
    name: String,
    config: Value,
    #[serde(default, rename = "originalName")]
    original_name: Option<String>,
}

async fn list(State(owner): State<Arc<Management>>) -> Response {
    providers::execute(owner, false, |paths| {
        mom_core::slim_presets::list_slim_presets(&paths.slim_file(), &paths.config_file())
    })
    .await
}

async fn upsert(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Upsert>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        if let Some(original) = body.original_name.as_deref() {
            // Rename: ignore body.config (the preset content is preserved as-is during rename).
            mom_core::slim_presets::rename_slim_preset_native(
                &paths.slim_file(),
                &paths.config_file(),
                original,
                &body.name,
            )
        } else {
            mom_core::slim_presets::upsert_slim_preset(
                &paths.slim_file(),
                &paths.config_file(),
                &body.name,
                body.config,
            )
        }
    })
    .await
}

async fn delete_preset(
    State(owner): State<Arc<Management>>,
    Path(name): Path<String>,
) -> Response {
    providers::execute(owner, true, move |paths| {
        mom_core::slim_presets::delete_slim_preset_native(
            &paths.slim_file(),
            &paths.config_file(),
            &name,
        )
    })
    .await
}
