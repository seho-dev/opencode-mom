use super::*;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/projects", post(add))
        .route("/api/v1/projects/remove", post(remove))
        .route("/api/v1/projects/select", post(select))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Add {
    path: String,
}

async fn add(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Add>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        let root = paths.validate_project_directory(std::path::Path::new(&body.path))?;
        let path = root.to_str().ok_or_else(|| {
            mom_core::error::AppError::validation("Project path must be valid UTF-8")
        })?;
        mom_core::models::add_project(&paths.config_file(), path).map_err(uncertain)
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    id: Option<String>,
}

async fn remove(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Identity>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        let id = body
            .id
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| mom_core::error::AppError::validation("Invalid project identity"))?;
        mom_core::models::remove_project(&paths.config_file(), id).map_err(uncertain)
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
    providers::execute(owner, true, move |paths| {
        let id = body
            .id
            .map(|id| {
                id.parse()
                    .map_err(|_| mom_core::error::AppError::validation("Invalid project identity"))
            })
            .transpose()?;
        mom_core::models::select_project(&paths.config_file(), id).map_err(uncertain)
    })
    .await
}

fn uncertain(error: mom_core::error::AppError) -> mom_core::error::AppError {
    if error.outcome.is_some() {
        error
    } else {
        error.with_outcome(mom_core::error::MutationDisposition::Unknown)
    }
}
