use crate::error::AppError;
use crate::paths::ConfigPaths;
use crate::providers::editor::{
    self, Editor, ModelFields, ModelSummary, ProviderFields, ProviderSummary,
};
use crate::providers::ModelRef;
use serde_json::Value;

pub fn create_provider_fields(
    paths: &ConfigPaths,
    id: &str,
    fields: ProviderFields,
) -> Result<Editor<ProviderSummary>, AppError> {
    let _write = crate::models::config_write_lock();
    editor_mutation_result(editor::create_provider(&paths.opencode_file(), id, fields))
}

pub fn update_provider_fields(
    paths: &ConfigPaths,
    id: &str,
    revision: &str,
    fields: ProviderFields,
) -> Result<Editor<ProviderSummary>, AppError> {
    let _write = crate::models::config_write_lock();
    editor_mutation_result(editor::update_provider(
        &paths.opencode_file(),
        id,
        revision,
        fields,
    ))
}

pub fn create_model_fields(
    paths: &ConfigPaths,
    identity: &ModelRef,
    fields: ModelFields,
) -> Result<Editor<ModelSummary>, AppError> {
    let _write = crate::models::config_write_lock();
    editor_mutation_result(editor::create_model(
        &paths.opencode_file(),
        identity,
        fields,
    ))
}

pub fn update_model_fields(
    paths: &ConfigPaths,
    identity: &ModelRef,
    revision: &str,
    fields: ModelFields,
) -> Result<Editor<ModelSummary>, AppError> {
    let _write = crate::models::config_write_lock();
    editor_mutation_result(editor::update_model(
        &paths.opencode_file(),
        identity,
        revision,
        fields,
    ))
}

pub fn editor_mutation_result<T>(result: Result<T, AppError>) -> Result<T, AppError> {
    result.map_err(|error| {
        if error.outcome.is_some() {
            error
        } else {
            error.with_outcome(crate::error::MutationDisposition::NotDispatched)
        }
    })
}

pub fn delete_mcp(
    paths: &ConfigPaths,
    project_id: Option<uuid::Uuid>,
    name: &str,
    expected_source_path: Option<&str>,
    expected_source_snapshot: Option<&str>,
) -> Result<(), AppError> {
    let _write = crate::models::config_write_lock();
    if project_id.is_some() {
        let source = expected_source_path.ok_or_else(|| {
            AppError::validation("Project MCP deletion requires a source snapshot")
        })?;
        let snapshot = expected_source_snapshot.ok_or_else(|| {
            AppError::validation("Project MCP deletion requires a source snapshot")
        })?;
        crate::mcp::delete_project(&paths.for_project(project_id)?, name, source, snapshot)
    } else if expected_source_path.is_some() || expected_source_snapshot.is_some() {
        Err(AppError::validation(
            "MCP source snapshots require project scope",
        ))
    } else {
        crate::mcp::delete(paths, name)
    }
}

pub fn create_agent(
    paths: &ConfigPaths,
    project_id: Option<uuid::Uuid>,
    request: crate::agents::AgentCreate,
) -> Result<crate::agents::AgentDefinition, AppError> {
    let _write = crate::models::config_write_lock();
    crate::paths::reject_project_write(project_id)?;
    validate_agent_model_reference(paths, &request.fields)?;
    crate::agents::create(paths, request)
}

pub fn update_agent(
    paths: &ConfigPaths,
    project_id: Option<uuid::Uuid>,
    id: &str,
    storage: crate::agents::AgentStorage,
    mutation: crate::agents::AgentMutation,
) -> Result<crate::agents::AgentDefinition, AppError> {
    let _write = crate::models::config_write_lock();
    crate::paths::reject_project_write(project_id)?;
    validate_agent_model_reference(paths, &mutation.fields)?;
    crate::agents::update(paths, id, storage, mutation)
}

pub fn validate_agent_model_reference(
    paths: &ConfigPaths,
    fields: &serde_json::Map<String, Value>,
) -> Result<(), AppError> {
    let Some(model) = fields.get("model") else {
        return Ok(());
    };
    let model = model
        .as_str()
        .ok_or_else(|| AppError::validation("agent model must be a string when provided"))?;
    if model.is_empty() {
        return Ok(());
    }

    let model_ref = crate::providers::ModelRef::parse(model).map_err(|error| {
        AppError::validation(format!("agent model must be provider/model: {error}"))
    })?;
    let provider = crate::providers::get_provider(&paths.opencode_file(), &model_ref.provider_id)
        .map_err(|error| {
        AppError::validation(format!(
            "agent model '{}' does not exist: {error}",
            model_ref.as_str()
        ))
    })?;
    if provider.models.contains_key(&model_ref.model_id) {
        Ok(())
    } else {
        Err(AppError::validation(format!(
            "agent model '{}' does not exist",
            model_ref.as_str()
        )))
    }
}
