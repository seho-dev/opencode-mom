use super::*;
use axum::extract::Path;
use mom_core::error::{AppError, MutationDisposition};
use mom_core::logging::LogType;
use mom_core::paths::ConfigPaths;
use mom_core::providers::editor::{
    self, ModelFields, ModelSection, ProviderFields, ProviderSection,
};
use mom_core::providers::ModelRef;
use mom_core::use_cases::ModelRenameResult;
use serde::Serialize;

/// Unified response type for PUT /api/v1/models — rename path adds reloadRecommended.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelRenameResponse {
    summary: mom_core::providers::editor::ModelSummary,
    revision: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reload_recommended: bool,
}

impl ModelRenameResponse {
    fn from_rename(r: ModelRenameResult) -> Self {
        Self {
            summary: r.summary,
            revision: r.revision,
            reload_recommended: r.reload_recommended,
        }
    }
    fn from_update(
        e: mom_core::providers::editor::Editor<mom_core::providers::editor::ModelSummary>,
    ) -> Self {
        Self {
            summary: e.summary,
            revision: e.revision,
            reload_recommended: false,
        }
    }
}

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/providers", get(list).post(create))
        .route("/api/v1/providers/{id}/editor", get(read))
        .route("/api/v1/providers/{id}/section", post(section))
        .route(
            "/api/v1/providers/{id}",
            axum::routing::put(update).delete(delete),
        )
        .route("/api/v1/models/editor", post(model_read))
        .route("/api/v1/models/section", post(model_section))
        .route(
            "/api/v1/models",
            post(model_create).put(model_update).delete(model_delete),
        )
        .layer(DefaultBodyLimit::max(64 * 1024))
}

pub(super) async fn execute<T: Serialize + Send + 'static>(
    owner: Arc<Management>,
    mutation: bool,
    action: impl FnOnce(ConfigPaths) -> Result<T, AppError> + Send + 'static,
) -> Response {
    let Some(paths) = owner.paths.clone() else {
        let error = AppError::new(
            mom_core::error::ErrorCode::ServiceUnavailable,
            "Configuration unavailable",
        );
        return core_failure(if mutation {
            error.with_outcome(MutationDisposition::NotDispatched)
        } else {
            error
        });
    };
    let task = async move {
        tokio::task::spawn_blocking(move || {
            let result = action(paths);
            if mutation {
                result.map_err(|error| {
                    if error.outcome.is_some() {
                        error
                    } else {
                        error.with_outcome(MutationDisposition::Unknown)
                    }
                })
            } else {
                result
            }
        })
        .await
        .map_err(|_| {
            AppError::configuration("Configuration worker unavailable")
                .with_outcome(MutationDisposition::Unknown)
        })?
    };
    let result = if mutation {
        owner.work.run_mutation(task).await
    } else {
        match owner.work.run(task).await {
            Ok(result) => result,
            Err(error) => Err(error),
        }
    };
    match result {
        Ok(data) if mutation => {
            Json(json!({"ok":true,"data":data,"outcome":{"disposition":"applied"}})).into_response()
        }
        Ok(data) => Json(json!({"ok":true,"data":data})).into_response(),
        Err(error) => core_failure(error),
    }
}

pub(super) fn invalid_json(error: axum::extract::rejection::JsonRejection) -> Response {
    let status = if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        StatusCode::PAYLOAD_TOO_LARGE
    } else {
        StatusCode::BAD_REQUEST
    };
    let code = if status == StatusCode::PAYLOAD_TOO_LARGE {
        "payload_too_large"
    } else {
        "validation_failed"
    };
    super::boundary_failure(status, code, "Invalid management request", true)
}

async fn list(State(owner): State<Arc<Management>>) -> Response {
    execute(owner, false, |paths| {
        editor::list_provider_summaries(&paths.opencode_file())
    })
    .await
}

async fn delete(State(owner): State<Arc<Management>>, Path(id): Path<String>) -> Response {
    execute(owner, true, move |paths| {
        let operation = mom_core::logging::operation(LogType::Resource, "provider_delete");
        let result = mom_core::providers::delete_provider_guarded(&paths, &id);
        operation.finish(&result);
        result
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelIdentity {
    provider_id: String,
    model_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelCreate {
    provider_id: String,
    model_id: String,
    fields: ModelFields,
}

/// Wire type for the update-fields path.  `fields.model_id` carries the rename target;
/// keeping it in a wrapper avoids widening the shared `ModelFields` / create contract.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelUpdateFields {
    model_id: Option<String>,
    #[serde(flatten)]
    fields: ModelFields,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelUpdate {
    provider_id: String,
    model_id: String,
    expected_revision: String,
    fields: ModelUpdateFields,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ModelSectionRequest {
    provider_id: String,
    model_id: String,
    expected_revision: String,
    section: ModelSection,
}

async fn model_read(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ModelIdentity>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, false, move |paths| {
        let identity = ModelRef::new(body.provider_id, body.model_id)?;
        editor::model_editor(&paths.opencode_file(), &identity)
    })
    .await
}

async fn model_section(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ModelSectionRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, false, move |paths| {
        let identity = ModelRef::new(body.provider_id, body.model_id)?;
        editor::model_section(
            &paths.opencode_file(),
            &identity,
            &body.expected_revision,
            body.section,
        )
    })
    .await
}

async fn model_create(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ModelCreate>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, true, move |paths| {
        let identity = ModelRef::new(body.provider_id, body.model_id)?;
        let operation = mom_core::logging::operation(LogType::Resource, "model_create");
        let result = mom_core::use_cases::create_model_fields(&paths, &identity, body.fields);
        operation.finish(&result);
        result
    })
    .await
}

async fn model_update(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ModelUpdate>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, true, move |paths| {
        let identity = ModelRef::new(body.provider_id, body.model_id)?;
        // Extract rename target at the HTTP boundary; do not forward as a model property.
        let new_model_id = body.fields.model_id;
        let fields = body.fields.fields;
        if let Some(new_id) = new_model_id
            .as_deref()
            .filter(|id| !id.is_empty() && *id != identity.model_id.as_str())
        {
            let operation = mom_core::logging::operation(LogType::Resource, "model_rename");
            let result = mom_core::use_cases::editor_mutation_result(
                mom_core::use_cases::rename_model_fields(
                    &paths,
                    &identity,
                    new_id,
                    &body.expected_revision,
                    fields,
                ),
            );
            operation.finish(&result);
            result.map(ModelRenameResponse::from_rename)
        } else {
            let operation = mom_core::logging::operation(LogType::Resource, "model_update");
            let result = mom_core::use_cases::update_model_fields(
                &paths,
                &identity,
                &body.expected_revision,
                fields,
            );
            operation.finish(&result);
            result.map(ModelRenameResponse::from_update)
        }
    })
    .await
}

async fn model_delete(
    State(owner): State<Arc<Management>>,
    body: Result<Json<ModelIdentity>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, true, move |paths| {
        let identity = ModelRef::new(body.provider_id, body.model_id)?;
        let operation = mom_core::logging::operation(LogType::Resource, "model_delete");
        let result = mom_core::providers::delete_model_guarded(&paths, &identity.as_str());
        operation.finish(&result);
        result
    })
    .await
}

async fn read(State(owner): State<Arc<Management>>, Path(id): Path<String>) -> Response {
    execute(owner, false, move |paths| {
        editor::provider_editor(&paths.opencode_file(), &id)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    id: String,
    fields: ProviderFields,
}

async fn create(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Create>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, true, move |paths| {
        let operation = mom_core::logging::operation(LogType::Resource, "provider_create");
        let result = mom_core::use_cases::create_provider_fields(&paths, &body.id, body.fields);
        operation.finish(&result);
        result
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Update {
    expected_revision: String,
    fields: ProviderFields,
}

async fn update(
    State(owner): State<Arc<Management>>,
    Path(id): Path<String>,
    body: Result<Json<Update>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, true, move |paths| {
        let operation = mom_core::logging::operation(LogType::Resource, "provider_update");
        let result = mom_core::use_cases::update_provider_fields(
            &paths,
            &id,
            &body.expected_revision,
            body.fields,
        );
        operation.finish(&result);
        result
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Section {
    expected_revision: String,
    section: ProviderSection,
}

async fn section(
    State(owner): State<Arc<Management>>,
    Path(id): Path<String>,
    body: Result<Json<Section>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return invalid_json(error),
    };
    execute(owner, false, move |paths| {
        editor::provider_section(
            &paths.opencode_file(),
            &id,
            &body.expected_revision,
            body.section,
        )
    })
    .await
}
