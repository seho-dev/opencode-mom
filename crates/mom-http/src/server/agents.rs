use super::*;
use axum::extract::{Path, Query};
use mom_core::agents::dto::{AgentDefinitionDto, AgentStorageDto};
use mom_core::logging::LogType;

/// 256 KiB: covers the full serialized source document used as the update
/// `expectedContent` precondition (the whole OpenCode config for inline
/// storage, or the whole Markdown file), plus request envelope overhead.
const AGENT_WRITE_LIMIT: usize = 256 * 1024;

pub(super) fn router() -> Router<Arc<Management>> {
    Router::new()
        .route("/api/v1/agents", get(list))
        .route("/api/v1/agents/{id}", get(read))
        .route("/api/v1/agents/delete", post(delete))
        .merge(
            Router::new()
                .route("/api/v1/agents/create", post(create))
                .route("/api/v1/agents/update", post(update))
                .layer(DefaultBodyLimit::max(AGENT_WRITE_LIMIT)),
        )
}

async fn list(State(owner): State<Arc<Management>>, Query(scope): Query<Scope>) -> Response {
    providers::execute(owner, false, move |paths| {
        let agents = mom_core::agents::list(&paths.for_project(scope.project_id)?)?;
        Ok(agents
            .into_iter()
            .map(mom_core::agents::dto::summary)
            .collect::<Vec<_>>())
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scope {
    project_id: Option<uuid::Uuid>,
}

async fn read(
    State(owner): State<Arc<Management>>,
    Path(id): Path<String>,
    Query(scope): Query<Scope>,
) -> Response {
    providers::execute(owner, false, move |paths| {
        mom_core::agents::get(&paths.for_project(scope.project_id)?, &id)
            .map(AgentDefinitionDto::from)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    agent: AgentDefinitionDto,
    project_id: Option<uuid::Uuid>,
}

async fn create(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Draft>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        mom_core::paths::reject_project_write(body.project_id).map_err(not_dispatched)?;
        let agent = body.agent;
        let storage = agent
            .storage
            .ok_or_else(|| {
                mom_core::error::AppError::validation(
                    "Agent creation requires an explicit storage target",
                )
            })
            .map_err(not_dispatched)?;
        let mutation = agent.mutation.unwrap_or_default();
        let operation = mom_core::logging::operation(LogType::Resource, "agent_create");
        let result = mom_core::use_cases::create_agent(
            &paths,
            body.project_id,
            mom_core::agents::AgentCreate {
                id: agent.id,
                storage: storage.into(),
                fields: mutation.fields,
                prompt: mutation.prompt,
            },
        )
        .map(AgentDefinitionDto::from);
        operation.finish(&result);
        result
    })
    .await
}

async fn update(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Draft>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        mom_core::paths::reject_project_write(body.project_id).map_err(not_dispatched)?;
        let agent = body.agent;
        let storage = agent
            .storage
            .ok_or_else(|| {
                mom_core::error::AppError::validation(
                    "Agent update requires an explicit storage target",
                )
            })
            .map_err(not_dispatched)?;
        let operation = mom_core::logging::operation(LogType::Resource, "agent_update");
        let result = mom_core::use_cases::update_agent(
            &paths,
            body.project_id,
            &agent.id,
            storage.into(),
            agent.mutation.unwrap_or_default(),
        )
        .map(AgentDefinitionDto::from);
        operation.finish(&result);
        result
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Delete {
    id: String,
    storage: Option<AgentStorageDto>,
    project_id: Option<uuid::Uuid>,
}

async fn delete(
    State(owner): State<Arc<Management>>,
    body: Result<Json<Delete>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let body = match body {
        Ok(Json(body)) => body,
        Err(error) => return providers::invalid_json(error),
    };
    providers::execute(owner, true, move |paths| {
        mom_core::paths::reject_project_write(body.project_id).map_err(not_dispatched)?;
        let operation = mom_core::logging::operation(LogType::Resource, "agent_delete");
        let result =
            mom_core::agents::delete_guarded(&paths, &body.id, body.storage.map(Into::into))
                .map(|_| ());
        operation.finish(&result);
        result
    })
    .await
}

fn not_dispatched(error: mom_core::error::AppError) -> mom_core::error::AppError {
    error.with_outcome(mom_core::error::MutationDisposition::NotDispatched)
}
