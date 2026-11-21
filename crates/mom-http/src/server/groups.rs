use super::*;
use mom_core::models::ModelGroup;
use serde::Deserialize;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/groups/save", post(save))
        .route("/api/v1/groups/use", post(select))
        .route("/api/v1/groups/delete", post(delete))
        .route("/api/v1/groups/copy", post(copy))
        .layer(DefaultBodyLimit::max(64 * 1024))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    group: ModelGroup,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Copy {
    id: String,
    name: Option<String>,
}

async fn save(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Save>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        mom_core::groups::save_group(&paths, body.group).map(|(group, _)| group)
    })
    .await
}

async fn select(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Identity>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    let notify = owner.hooks.group_switched.clone();
    providers::execute(owner, true, move |paths| {
        let id = match body.id.parse() {
            Ok(id) => id,
            Err(_) => {
                let config = mom_core::models::load_config(&paths.config_file())?;
                config.validate()?;
                let mut matches = config.groups.iter().filter(|group| group.name == body.id);
                let group = matches.next().ok_or_else(|| {
                    mom_core::error::AppError::not_found("Group not found")
                        .with_outcome(mom_core::error::MutationDisposition::NotDispatched)
                })?;
                if matches.next().is_some() {
                    return Err(
                        mom_core::error::AppError::validation("Group name is ambiguous")
                            .with_outcome(mom_core::error::MutationDisposition::NotDispatched),
                    );
                }
                group.id
            }
        };
        let operation =
            mom_core::logging::operation(mom_core::logging::LogType::Group, "group_switch");
        let result =
            mom_core::groups::switch_group(&paths, id, |event| operation.checkpoint(event));
        operation.finish(&result);
        if result.is_ok() {
            if let Some(notify) = notify {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| notify())).is_err() {
                    mom_core::logging::record(
                        mom_core::logging::LogType::Group,
                        mom_core::logging::LogStatus::Error,
                        "group_switch_committed_notify_failed",
                    );
                }
            }
        }
        result
    })
    .await
}

async fn delete(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Identity>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        let id = body.id.parse().map_err(|_| {
            mom_core::error::AppError::validation("Invalid group identity")
                .with_outcome(mom_core::error::MutationDisposition::NotDispatched)
        })?;
        mom_core::groups::delete_group(&paths, id).map(|_| ())
    })
    .await
}

async fn copy(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Copy>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        let id = body.id.parse().map_err(|_| {
            mom_core::error::AppError::validation("Invalid group identity")
                .with_outcome(mom_core::error::MutationDisposition::NotDispatched)
        })?;
        mom_core::groups::copy_group(&paths, id, body.name).map(|(group, _)| group)
    })
    .await
}
