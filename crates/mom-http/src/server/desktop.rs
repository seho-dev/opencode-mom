use super::*;
use serde_json::Value;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/notifications/{operation}", post(notifications))
        .route("/api/v1/island/{operation}", post(island))
        .layer(DefaultBodyLimit::max(512 * 1024))
}

async fn notifications(
    State(owner): State<Arc<Management>>,
    axum::extract::Path(operation): axum::extract::Path<String>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let mutation = match operation.as_str() {
        "settings" | "permission" => false,
        "set-settings" | "request-permission" => true,
        _ => return failure(StatusCode::NOT_FOUND, "not_found", "API route not found"),
    };
    dispatch(owner, format!("notifications/{operation}"), body, mutation).await
}

async fn island(
    State(owner): State<Arc<Management>>,
    axum::extract::Path(operation): axum::extract::Path<String>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let mutation = match operation.as_str() {
        "state" | "messages" | "refresh" => false,
        "enable" | "view" | "send" | "reply-permission" | "reply-question" | "cancel-question"
        | "interrupt" => true,
        _ => return failure(StatusCode::NOT_FOUND, "not_found", "API route not found"),
    };
    dispatch(owner, format!("island/{operation}"), body, mutation).await
}

async fn dispatch(
    owner: Arc<Management>,
    operation: String,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
    mutation: bool,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) if !mutation => {
            return failure(error.status(), "validation_failed", "Invalid request body");
        }
        Err(error) => return providers::invalid_json(error),
    };
    let Some(handler) = owner.hooks.desktop_operation.clone() else {
        return if mutation {
            unsupported_mutation("Desktop capability unavailable")
        } else {
            failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "unsupported_capability",
                "Desktop capability unavailable",
            )
        };
    };
    let task = async move { handler(operation, body).await };
    let result = if mutation {
        owner.work.run_mutation(task).await
    } else {
        owner.work.run(task).await.and_then(|result| result)
    };
    match result {
        Ok(data) if mutation => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Ok(data) => Json(json!({"ok":true,"data":data})).into_response(),
        Err(error) if mutation && error.outcome.is_none() => {
            core_failure(error.with_outcome(mom_core::error::MutationDisposition::Unknown))
        }
        Err(error) => core_failure(error),
    }
}
