use crate::document::JsoncDoc;
use crate::error::AppError;
use crate::paths::ConfigPaths;
use crate::providers::editor::{
    self, Editor, ModelFields, ModelSummary, ProviderFields, ProviderSummary,
};
use crate::providers::ModelRef;
use crate::resource_file::Snapshot;
use serde::Serialize;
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

/// Returned by `rename_model_fields`. The `reload_recommended` flag is true when
/// the currently-selected group referenced the renamed model — the frontend should
/// prompt the user to re-select so the projection picks up the new ID.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelRenameResult {
    pub summary: ModelSummary,
    pub revision: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reload_recommended: bool,
}

/// Boundary: the editor (stage_rename_model/rename_model) owns only the in-memory key
/// move, `name` sync, and field patching of the model itself inside opencode.jsonc.
/// This use case owns everything else a rename implies: folding inline-agent patches into
/// the same opencode.jsonc document, staging reference migrations across config.json,
/// markdown agents, slim and OMO files, issuing a single checked batch for all JSONC /
/// markdown files, then writing config.json via its own atomic path.
/// reload_recommended is derived from the same config snapshot used for batching,
/// not an independent read.
pub fn rename_model_fields(
    paths: &ConfigPaths,
    identity: &ModelRef,
    new_model_id: &str,
    revision: &str,
    fields: ModelFields,
) -> Result<ModelRenameResult, AppError> {
    let _write = crate::models::config_write_lock();

    let old_ref_str = identity.as_str();
    let new_ref = ModelRef::new(&identity.provider_id, new_model_id)?;
    let new_ref_str = new_ref.as_str();
    let opencode_path = paths.opencode_file();

    // --- Staging phase: validate + build all in-memory patches before any write ---

    // 1. Stage model rename in opencode.jsonc (validation, field patch, key move).
    let (oc_snapshot, mut oc_doc, summary) = editor_mutation_result(editor::stage_rename_model(
        &opencode_path,
        identity,
        new_model_id,
        revision,
        fields,
    ))?;

    // 2. Fold inline-agent patches into the SAME opencode.jsonc document.
    //    agent_config_files() includes opencode.jsonc; other files get separate entries.
    let mut extra_oc: Vec<(Snapshot, String)> = Vec::new();
    for path in paths.agent_config_files() {
        if *path == oc_snapshot.path {
            // Same file as opencode.jsonc — fold patches in.
            let agents = crate::agent_sources::inline_agents(oc_doc.raw())?;
            let affected: Vec<String> = agents
                .iter()
                .filter(|(_, v)| {
                    v.get("model").and_then(Value::as_str) == Some(old_ref_str.as_str())
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in &affected {
                oc_doc.patch(
                    &["agents", id, "model"],
                    Some(Value::String(new_ref_str.clone())),
                )?;
            }
        } else {
            let Some(snap) = Snapshot::read(path)? else {
                continue;
            };
            let mut doc = JsoncDoc::parse(&snap.content)?;
            let agents = crate::agent_sources::inline_agents(doc.raw())?;
            let affected: Vec<String> = agents
                .iter()
                .filter(|(_, v)| {
                    v.get("model").and_then(Value::as_str) == Some(old_ref_str.as_str())
                })
                .map(|(id, _)| id.clone())
                .collect();
            if affected.is_empty() {
                continue;
            }
            for id in &affected {
                doc.patch(
                    &["agents", id, "model"],
                    Some(Value::String(new_ref_str.clone())),
                )?;
            }
            extra_oc.push((snap, doc.content().to_owned()));
        }
    }

    // 3. Stage markdown agent patches.
    let mut md_updates: Vec<(Snapshot, String)> = Vec::new();
    for path in crate::agent_sources::collect_markdown_files_in_roots(paths)? {
        let Some(snap) = Snapshot::read(&path)? else {
            continue;
        };
        let mut doc = crate::agents_md::MarkdownAgentDocument::parse(&snap.content)?;
        if doc.get_field("model").and_then(Value::as_str) != Some(old_ref_str.as_str()) {
            continue;
        }
        doc.set_field("model", Value::String(new_ref_str.clone()));
        md_updates.push((snap, doc.serialize()));
    }

    // 4. Stage slim preset patches.
    let slim_update: Option<(Snapshot, String)> = stage_slim(paths, &old_ref_str, &new_ref_str)?;

    // 5. Stage OMO patches.
    let omo_update: Option<(Snapshot, String)> = stage_omo(paths, &old_ref_str, &new_ref_str)?;

    // 6. Load config.json once: derive reload_recommended and stage group-binding migration
    //    from the same snapshot so both are consistent and there is no independent fail-open read.
    let config_path = paths.config_file();
    let (reload_recommended, config_update) =
        stage_config(identity, &config_path, &old_ref_str, &new_ref_str)?;

    // --- Commit phase ---

    // 7. All files in one checked batch — malformed staging above aborts here before
    //    replace_checked touches disk.
    let mut batch: Vec<(Snapshot, String)> = Vec::new();
    batch.push((oc_snapshot, oc_doc.content().to_owned()));
    batch.extend(extra_oc);
    batch.extend(md_updates);
    if let Some(u) = slim_update {
        batch.push(u);
    }
    if let Some(u) = omo_update {
        batch.push(u);
    }
    if let Some(u) = config_update {
        batch.push(u);
    }

    crate::resource_file::replace_checked(&batch, |_| Ok(()))?;

    // 8. Re-read revision from the committed opencode.jsonc.
    let committed = editor::source_after_rename(&opencode_path, new_model_id)
        .map_err(|e| e.with_outcome(crate::error::MutationDisposition::Applied))?;

    Ok(ModelRenameResult {
        summary,
        revision: committed,
        reload_recommended,
    })
}

/// Loads config.json once via Snapshot (for CAS batching), derives `reload_recommended`
/// from the pre-rename state, rewrites group binding model_ref strings in memory, and
/// returns a `(Snapshot, String)` batch entry when anything changed.
/// Returns `(false, None)` when config.json is absent (default empty config, no groups).
fn stage_config(
    model_ref: &ModelRef,
    config_path: &std::path::Path,
    old_ref: &str,
    new_ref: &str,
) -> Result<(bool, Option<(Snapshot, String)>), AppError> {
    let Some(snapshot) = Snapshot::read(config_path)? else {
        // Absent config means no groups, so no reload signal and nothing to migrate.
        return Ok((false, None));
    };
    let mut config: crate::models::AppConfig =
        serde_json::from_str(&snapshot.content).map_err(|error| {
            AppError::validation(format!("application config: invalid JSON: {error}"))
        })?;

    // Derive reload signal from pre-rename config.
    let reload_recommended = {
        let selected_id = config.state.selected_group_id;
        selected_id.is_some_and(|id| {
            config
                .groups
                .iter()
                .find(|g| g.id == id)
                .is_some_and(|group| {
                    crate::models::group_model_references(group)
                        .any(|(_, _, r)| ModelRef::parse(r).is_ok_and(|r| r == *model_ref))
                })
        })
    };

    // Rewrite group bindings in memory.
    let mut changed = false;
    for group in &mut config.groups {
        for binding in &mut group.open_code_agent_overrides {
            if binding.model_ref == old_ref {
                binding.model_ref = new_ref.to_owned();
                changed = true;
            }
        }
        for bindings in [
            group.slim_agent_overrides.as_mut(),
            group.omo_agent_overrides.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            for binding in bindings.iter_mut() {
                if binding.model_ref == old_ref {
                    binding.model_ref = new_ref.to_owned();
                    changed = true;
                }
            }
        }
        if let Some(mappings) = group.omo_category_mappings.as_mut() {
            for mapping in mappings.iter_mut() {
                if mapping.model_ref == old_ref {
                    mapping.model_ref = new_ref.to_owned();
                    changed = true;
                }
            }
        }
    }

    let batch_entry = if changed {
        let serialized = crate::models::serialize_config(&config)?;
        Some((snapshot, serialized))
    } else {
        None
    };
    Ok((reload_recommended, batch_entry))
}

/// Stage slim preset patches in memory. Returns None if file absent or unaffected.
fn stage_slim(
    paths: &ConfigPaths,
    old_ref: &str,
    new_ref: &str,
) -> Result<Option<(Snapshot, String)>, AppError> {
    let Some(snapshot) = Snapshot::read(&paths.slim_file())? else {
        return Ok(None);
    };
    let mut document = JsoncDoc::parse(&snapshot.content)?;
    let Some(presets) = document.raw().get("presets").and_then(Value::as_object) else {
        return Ok(None);
    };
    let affected: Vec<(String, String)> = presets
        .iter()
        .flat_map(|(preset, entries)| {
            entries
                .as_object()
                .into_iter()
                .flat_map(|e| e.iter())
                .filter(|(_, entry)| entry.get("model").and_then(Value::as_str) == Some(old_ref))
                .map(|(agent, _)| (preset.clone(), agent.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    if affected.is_empty() {
        return Ok(None);
    }
    for (preset, agent) in &affected {
        document.patch(
            &["presets", preset, agent, "model"],
            Some(Value::String(new_ref.to_owned())),
        )?;
    }
    Ok(Some((snapshot, document.content().to_owned())))
}

/// Stage OMO file patches in memory. Returns None if file absent or unaffected.
fn stage_omo(
    paths: &ConfigPaths,
    old_ref: &str,
    new_ref: &str,
) -> Result<Option<(Snapshot, String)>, AppError> {
    let Some(snapshot) = Snapshot::read(&paths.omo_file())? else {
        return Ok(None);
    };
    let mut document = JsoncDoc::parse(&snapshot.content)?;
    let Some(opencode_block) = document.raw().get("opencode").and_then(Value::as_object) else {
        return Ok(None);
    };
    let mut affected: Vec<(&'static str, String)> = Vec::new();
    for section in ["agents", "categories"] {
        if let Some(entries) = opencode_block.get(section).and_then(Value::as_object) {
            for (name, entry) in entries {
                if entry.get("model").and_then(Value::as_str) == Some(old_ref) {
                    affected.push((section, name.clone()));
                }
            }
        }
    }
    if affected.is_empty() {
        return Ok(None);
    }
    for (section, name) in &affected {
        document.patch(
            &["opencode", section, name, "model"],
            Some(Value::String(new_ref.to_owned())),
        )?;
    }
    Ok(Some((snapshot, document.content().to_owned())))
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
