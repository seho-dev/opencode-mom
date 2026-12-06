use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::document::{JsoncDoc, OMO_SCHEMA, OPENCODE_SCHEMA, SLIM_SCHEMA};
use crate::error::{AppError, MutationDisposition};
use crate::models::{self, AppConfig, GroupType, ModelGroup};
use crate::paths::ConfigPaths;
use crate::projection;
use crate::resource_file::{self, Directory, Snapshot};

fn read_opencode(path: &Path) -> Result<(Option<Snapshot>, JsoncDoc), AppError> {
    let snapshot = Snapshot::read(path)?;
    let document = match &snapshot {
        Some(snapshot) => JsoncDoc::parse(&snapshot.content)?,
        None => JsoncDoc::bootstrap(OPENCODE_SCHEMA),
    };
    Ok((snapshot, document))
}

fn publish_opencode(
    path: &Path,
    snapshot: Option<Snapshot>,
    document: &JsoncDoc,
) -> Result<bool, AppError> {
    if let Some(snapshot) = snapshot {
        if snapshot.content == document.content() {
            snapshot.validate()?;
            return Ok(false);
        }
        resource_file::replace_checked(&[(snapshot, document.content().to_owned())], |_| Ok(()))?;
        return Ok(true);
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| AppError::validation("invalid source filename"))?;
    Directory::ensure(parent)?.create_file_checked(name, document.content(), || Ok(()))?;
    Ok(true)
}

fn load(paths: &ConfigPaths) -> Result<AppConfig, AppError> {
    let config = models::load_config(&paths.config_file())?;
    config.validate()?;

    Ok(config)
}

fn find_enabled_group(config: &AppConfig, group_id: Uuid) -> Result<&ModelGroup, AppError> {
    let group = config
        .groups
        .iter()
        .find(|group| group.id == group_id)
        .ok_or_else(|| {
            AppError::not_found("group not found").with_outcome(MutationDisposition::NotDispatched)
        })?;
    if !group.is_enabled {
        return Err(AppError::validation("group is disabled"));
    }

    Ok(group)
}

/// Saves a group and re-projects Slim/OMO/OpenCode files when the group is selected or
/// was selected before. Plain sequential writes.
pub fn save_group(
    paths: &ConfigPaths,
    group: ModelGroup,
) -> Result<(ModelGroup, AppConfig), AppError> {
    group_mutation_result(save_group_inner(paths, group))
}

fn save_group_inner(
    paths: &ConfigPaths,
    mut group: ModelGroup,
) -> Result<(ModelGroup, AppConfig), AppError> {
    for binding in group
        .open_code_agent_overrides
        .iter_mut()
        .chain(group.slim_agent_overrides.iter_mut().flatten())
        .chain(group.omo_agent_overrides.iter_mut().flatten())
    {
        binding.variant = binding
            .variant
            .take()
            .filter(|value| !value.trim().is_empty());
    }
    for mapping in group.omo_category_mappings.iter_mut().flatten() {
        mapping.variant = mapping
            .variant
            .take()
            .filter(|value| !value.trim().is_empty());
    }
    let _write = models::config_write_lock();
    let mut config = load(paths)?;
    if config
        .groups
        .iter()
        .any(|item| item.id != group.id && item.name.trim().eq_ignore_ascii_case(group.name.trim()))
    {
        return Err(AppError::validation("duplicate group name"));
    }
    validate_group_drafts(paths, &config, &group)?;
    let previous = config
        .groups
        .iter()
        .find(|item| item.id == group.id)
        .cloned();
    group.updated_at = time::OffsetDateTime::now_utc();

    if config.state.selected_group_id == Some(group.id) && !group.is_enabled {
        return Err(AppError::validation(
            "the selected group cannot be disabled; select another group first",
        ));
    }

    if let Some(existing) = config.groups.iter_mut().find(|item| item.id == group.id) {
        *existing = group.clone();
    } else {
        config.groups.push(group.clone());
    }

    if config.state.selected_group_id == Some(group.id) {
        config.state.selected_group_name = Some(group.name.clone());
    }

    config.validate()?;

    persist_group_lifecycle(paths, previous.as_ref(), &group, config)?;
    let config = load(paths).map_err(applied_after_publication)?;

    Ok((group, config))
}

pub fn copy_group(
    paths: &ConfigPaths,
    id: Uuid,
    name: Option<String>,
) -> Result<(ModelGroup, AppConfig), AppError> {
    let _write = models::config_write_lock();
    let mut config = load(paths)?;
    let source = config
        .groups
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or_else(|| {
            AppError::not_found("group not found").with_outcome(MutationDisposition::NotDispatched)
        })?;
    let copied = ModelGroup {
        id: Uuid::new_v4(),
        name: match name {
            Some(name) => {
                let name = name.trim().to_owned();
                if name.is_empty()
                    || config
                        .groups
                        .iter()
                        .any(|group| group.name.trim().eq_ignore_ascii_case(&name))
                {
                    return Err(AppError::validation("duplicate group name"));
                }
                name
            }
            None => unique_copy_group_name(&source.name, &config.groups)?,
        },
        updated_at: time::OffsetDateTime::now_utc(),
        ..source
    };
    config.groups.push(copied.clone());
    config.validate()?;
    models::save_config(&paths.config_file(), &config)?;

    Ok((copied, config))
}

/// Removes a group from opencode-mom's own config only. Target config files are left
/// untouched, so their mappings stay behind as residual configuration.
pub fn delete_group(paths: &ConfigPaths, id: Uuid) -> Result<AppConfig, AppError> {
    let _write = models::config_write_lock();
    let mut config = load(paths)?;
    let index = config
        .groups
        .iter()
        .position(|item| item.id == id)
        .ok_or_else(|| {
            AppError::not_found("group not found").with_outcome(MutationDisposition::NotDispatched)
        })?;
    let deleted = config.groups.remove(index);
    if config.state.selected_group_id == Some(deleted.id) {
        config.state.selected_group_id = None;
        config.state.selected_group_name = None;
    }

    config.validate()?;
    models::save_config(&paths.config_file(), &config)?;

    Ok(config)
}

/// Switches the active selection and projects the group into the managed target files.
/// Switching to the already-selected group is a no-op.
pub fn switch_group(
    paths: &ConfigPaths,
    group_id: Uuid,
    checkpoint: impl FnMut(&'static str),
) -> Result<(), AppError> {
    group_mutation_result(switch_group_inner(paths, group_id, checkpoint))
}

fn group_mutation_result<T>(result: Result<T, AppError>) -> Result<T, AppError> {
    result.map_err(|error| {
        if error.outcome.is_some() {
            error
        } else {
            error.with_outcome(MutationDisposition::NotDispatched)
        }
    })
}

fn partial_after_publication(error: AppError) -> AppError {
    match error.outcome.map(|outcome| outcome.disposition) {
        Some(MutationDisposition::Partial | MutationDisposition::Unknown) => error,
        Some(
            MutationDisposition::Applied
            | MutationDisposition::NotDispatched
            | MutationDisposition::NotApplied,
        )
        | None => error.with_outcome(MutationDisposition::Partial),
    }
}

fn applied_after_publication(error: AppError) -> AppError {
    if error.outcome.is_some() {
        error
    } else {
        error.with_outcome(MutationDisposition::Applied)
    }
}

fn switch_group_inner(
    paths: &ConfigPaths,
    group_id: Uuid,
    mut checkpoint: impl FnMut(&'static str),
) -> Result<(), AppError> {
    let _write = models::config_write_lock();
    let mut config = load(paths)?;
    let group = find_enabled_group(&config, group_id)?.clone();
    checkpoint("group_switch_validated");
    if config.state.selected_group_id == Some(group_id) {
        return Ok(());
    }

    let mut published = false;
    if group.group_type == GroupType::Slim {
        let slim_file = paths.slim_file();
        let source = JsoncDoc::read(&slim_file, SLIM_SCHEMA)?;
        let document = projection::project_slim_active(&group, &source)?;
        document.save(&slim_file).map_err(|error| {
            if published {
                partial_after_publication(error)
            } else {
                error
            }
        })?;
        published = true;
        checkpoint("group_switch_projection_complete");
    }

    if group.group_type == GroupType::Omo {
        let omo_file = paths.omo_file();
        let source = JsoncDoc::read(&omo_file, OMO_SCHEMA)?;
        let document = projection::project_omo(&group, &source)?;
        document.save(&omo_file).map_err(|error| {
            if published {
                partial_after_publication(error)
            } else {
                error
            }
        })?;
        published = true;
        checkpoint("group_switch_projection_complete");
    }

    if group.group_type == GroupType::Native && projection::has_effective_opencode_overrides(&group)
    {
        let opencode_file = paths.opencode_file();
        let (snapshot, source) = read_opencode(&opencode_file)?;
        let (document, warnings) = projection::project_opencode(&group, &source)?;
        published = publish_opencode(&opencode_file, snapshot, &document).map_err(|error| {
            if published {
                partial_after_publication(error)
            } else {
                error
            }
        })?;
        checkpoint("group_switch_projection_complete");
        if !warnings.is_empty() {
            eprintln!("warning: group projection skipped unavailable agent mappings");
        }
    }

    config.state.selected_group_id = Some(group.id);
    config.state.selected_group_name = Some(group.name);
    models::save_config(&paths.config_file(), &config).map_err(|error| {
        if published {
            partial_after_publication(error)
        } else {
            error
        }
    })
}

/// Persists a group mutation plus all dependent projections using a two-phase commit.
/// Phase 1 (Plan / Preflight): in-memory read and transform of all target documents.
/// Phase 2 (Publish): saves all planned documents and finally commits AppConfig.
fn persist_group_lifecycle(
    paths: &ConfigPaths,
    previous: Option<&ModelGroup>,
    group: &ModelGroup,
    config: AppConfig,
) -> Result<(), AppError> {
    let selected = config.state.selected_group_id == Some(group.id);

    let mut slim_plan: Option<(PathBuf, JsoncDoc)> = None;
    let mut omo_plan: Option<(PathBuf, JsoncDoc)> = None;
    let mut opencode_plan: Option<(PathBuf, Option<Snapshot>, JsoncDoc)> = None;

    if group.group_type == GroupType::Slim || switches_away_from_slim(previous, group) {
        let slim_file = paths.slim_file();
        let source = JsoncDoc::read(&slim_file, SLIM_SCHEMA)?;
        let mut document = source;
        if group.group_type == GroupType::Slim {
            if let Some(previous) = previous.filter(|item| item.group_type == GroupType::Slim) {
                if previous.name != group.name {
                    document =
                        projection::rename_slim_preset(&document, &previous.name, &group.name)?;
                }
            }
            document = projection::update_slim_preset(
                &document,
                &group.name,
                group.slim_agent_overrides.as_deref(),
                group.slim_agent_config.as_ref(),
                previous
                    .filter(|p| p.group_type == GroupType::Slim && p.name == group.name)
                    .and_then(|p| p.slim_agent_config.as_ref()),
            )?;
            if selected {
                document = projection::project_slim_active(group, &document)?;
            }
        } else if let Some(previous) = previous.filter(|item| item.group_type == GroupType::Slim) {
            document = projection::delete_slim_preset(&document, &previous.name)?;
        }
        slim_plan = Some((slim_file, document));
    }

    let switched_from_omo = selected
        && previous.is_some_and(|item| item.group_type == GroupType::Omo)
        && group.group_type != GroupType::Omo;
    if (group.group_type == GroupType::Omo && selected) || switched_from_omo {
        let omo_file = paths.omo_file();
        let source = JsoncDoc::read(&omo_file, OMO_SCHEMA)?;
        let document = if group.group_type == GroupType::Omo && selected {
            projection::project_omo(group, &source)?
        } else if let Some(previous) = previous {
            projection::remove_omo_mappings(previous, &source)?
        } else {
            source
        };
        omo_plan = Some((omo_file, document));
    }

    let switched_from_native = selected
        && previous.is_some_and(|item| item.group_type == GroupType::Native)
        && group.group_type != GroupType::Native;
    if selected
        && group.group_type == GroupType::Native
        && projection::has_effective_opencode_overrides(group)
    {
        let opencode_file = paths.opencode_file();
        let (snapshot, source) = read_opencode(&opencode_file)?;
        let (document, _) = projection::project_opencode(group, &source)?;
        opencode_plan = Some((opencode_file, snapshot, document));
    } else if switched_from_native {
        if let Some(previous) =
            previous.filter(|item| projection::has_effective_opencode_overrides(item))
        {
            let opencode_file = paths.opencode_file();
            let (snapshot, source) = read_opencode(&opencode_file)?;
            let document = projection::remove_opencode_overrides(previous, &source)?;
            opencode_plan = Some((opencode_file, snapshot, document));
        }
    }

    let mut published = false;
    if let Some((path, doc)) = slim_plan {
        doc.save(&path)?;
        published = true;
    }

    if let Some((path, doc)) = omo_plan {
        doc.save(&path).map_err(|error| {
            if published {
                partial_after_publication(error)
            } else {
                error
            }
        })?;
        published = true;
    }

    if let Some((path, snapshot, doc)) = opencode_plan {
        published |= publish_opencode(&path, snapshot, &doc).map_err(|error| {
            if published {
                partial_after_publication(error)
            } else {
                error
            }
        })?;
    }

    models::save_config(&paths.config_file(), &config).map_err(|error| {
        if published {
            partial_after_publication(error)
        } else {
            error
        }
    })
}

fn switches_away_from_slim(previous: Option<&ModelGroup>, group: &ModelGroup) -> bool {
    previous.is_some_and(|item| item.group_type == GroupType::Slim)
        && group.group_type != GroupType::Slim
}

fn validate_group_drafts(
    paths: &ConfigPaths,
    _config: &AppConfig,
    group: &ModelGroup,
) -> Result<(), AppError> {
    let providers = crate::providers::list_providers(&paths.opencode_file())?;
    for (field, name, model) in models::group_model_references(group) {
        let model_ref = crate::providers::ModelRef::parse(model).map_err(|error| {
            AppError::validation(format!(
                "invalid model reference in group '{}', {field} '{name}': {error}",
                group.name
            ))
        })?;
        let exists = providers
            .iter()
            .find(|provider| provider.name == model_ref.provider_id)
            .is_some_and(|provider| provider.models.contains_key(&model_ref.model_id));
        if !exists {
            return Err(AppError::validation(format!(
                "model '{}' does not exist for group '{}', {field} '{name}'",
                model_ref.as_str(),
                group.name
            )));
        }
    }

    Ok(())
}

fn unique_copy_group_name(source: &str, groups: &[ModelGroup]) -> Result<String, AppError> {
    let base = if source.trim().is_empty() {
        "Copy".to_owned()
    } else {
        format!("{} Copy", source.trim())
    };
    if !groups
        .iter()
        .any(|group| group.name.trim().eq_ignore_ascii_case(&base))
    {
        return Ok(base);
    }
    (2..=groups.len().saturating_add(2))
        .map(|number| format!("{base} {number}"))
        .find(|candidate| {
            !groups
                .iter()
                .any(|group| group.name.trim().eq_ignore_ascii_case(candidate))
        })
        .ok_or_else(|| AppError::configuration("Could not find an available group copy name"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{ErrorCode, MutationDisposition};
    use serde_json::Value;
    use std::fs;

    const OPENCODE_FIXTURE: &str = r#"{
  // keep
  "$schema": "https://opencode.ai/config.json",
  "owned": false
}
"#;
    const EXTERNAL_FIXTURE: &str = r#"{
  "$schema": "https://opencode.ai/config.json",
  "owned": "external"
}
"#;
    const NATIVE_FIXTURE: &str = r#"{
  "$schema": "https://opencode.ai/config.json",
  "agents": { "reviewer": { "model": "acme/old" } }
}
"#;
    const NOOP_NATIVE_FIXTURE: &str = r#"{
  "$schema": "https://opencode.ai/config.json",
  "agents": { "reviewer": { "model": "acme/new" } }
}
"#;
    const SLIM_FIXTURE: &str = r#"{
  "$schema": "https://unpkg.com/oh-my-opencode-slim@latest/oh-my-opencode-slim.schema.json",
  "presets": {}
}
"#;

    fn opencode_fixture(content: &str) -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("opencode.json");
        fs::write(&path, content).unwrap();
        (temp, path)
    }

    fn native_group(id: Uuid, name: &str, model_ref: &str) -> ModelGroup {
        ModelGroup {
            id,
            name: name.to_owned(),
            description: String::new(),
            group_type: GroupType::Native,
            open_code_agent_overrides: vec![crate::models::AgentModelBinding {
                agent_name: "reviewer".to_owned(),
                model_ref: model_ref.to_owned(),
                variant: None,
            }],
            slim_agent_overrides: None,
            omo_agent_overrides: None,
            omo_category_mappings: None,
            slim_agent_config: None,
            is_enabled: true,
            updated_at: time::OffsetDateTime::now_utc(),
        }
    }

    fn app_config_with_group(group: ModelGroup) -> AppConfig {
        AppConfig {
            groups: vec![group],
            ..Default::default()
        }
    }

    fn slim_group(id: Uuid, name: &str) -> ModelGroup {
        ModelGroup {
            id,
            name: name.to_owned(),
            description: String::new(),
            group_type: GroupType::Slim,
            open_code_agent_overrides: Vec::new(),
            slim_agent_overrides: Some(vec![crate::models::AgentModelBinding {
                agent_name: "reviewer".to_owned(),
                model_ref: "acme/fast".to_owned(),
                variant: None,
            }]),
            omo_agent_overrides: None,
            omo_category_mappings: None,
            slim_agent_config: None,
            is_enabled: true,
            updated_at: time::OffsetDateTime::now_utc(),
        }
    }

    fn missing_opencode_path(temp: &tempfile::TempDir) -> PathBuf {
        temp.path().join(".config/opencode/opencode.json")
    }

    fn assert_no_publish_artifacts(parent: &Path) {
        let artifacts: Vec<_> = fs::read_dir(parent)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp") || name.contains(".bak"))
            .collect();
        assert!(
            artifacts.is_empty(),
            "unexpected publish artifacts: {artifacts:?}"
        );
    }

    #[cfg(unix)]
    fn file_identity(path: &Path) -> (u64, u64, u32) {
        use std::os::unix::fs::MetadataExt;

        let metadata = fs::symlink_metadata(path).unwrap();
        (metadata.dev(), metadata.ino(), metadata.mode())
    }

    #[test]
    fn switch_preserves_validation_noop_and_projection_results() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        let mut steps = Vec::new();
        let id = Uuid::new_v4();
        assert_eq!(
            switch_group_inner(&paths, id, |event| steps.push(event))
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        assert!(steps.is_empty());
        let group = ModelGroup {
            id,
            name: "Switch test".to_owned(),
            description: String::new(),
            group_type: GroupType::Slim,
            open_code_agent_overrides: Vec::new(),
            slim_agent_overrides: None,
            omo_agent_overrides: None,
            omo_category_mappings: None,
            slim_agent_config: None,
            is_enabled: false,
            updated_at: time::OffsetDateTime::now_utc(),
        };
        let mut config = AppConfig {
            groups: vec![group],
            ..Default::default()
        };
        models::save_config(&paths.config_file(), &config).unwrap();
        assert_eq!(
            switch_group_inner(&paths, id, |event| steps.push(event))
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
        assert!(steps.is_empty());

        config.groups[0].is_enabled = true;
        config.state.selected_group_id = Some(id);
        models::save_config(&paths.config_file(), &config).unwrap();
        assert!(switch_group_inner(&paths, id, |event| steps.push(event)).is_ok());
        assert_eq!(steps, ["group_switch_validated"]);
        steps.clear();
        assert!(!paths.slim_file().exists());

        config.state.selected_group_id = None;
        models::save_config(&paths.config_file(), &config).unwrap();
        fs::create_dir_all(paths.slim_file().parent().unwrap()).unwrap();
        fs::write(paths.slim_file(), "{").unwrap();
        assert!(switch_group_inner(&paths, id, |event| steps.push(event)).is_err());
        assert_eq!(steps, ["group_switch_validated"]);
        steps.clear();
        assert_eq!(fs::read_to_string(paths.slim_file()).unwrap(), "{");
        assert_eq!(models::load_config(&paths.config_file()).unwrap(), config);

        fs::write(paths.slim_file(), "{}").unwrap();
        switch_group_inner(&paths, id, |event| steps.push(event)).unwrap();
        assert_eq!(
            steps,
            ["group_switch_validated", "group_switch_projection_complete"]
        );
        steps.clear();
        assert_eq!(
            models::load_config(&paths.config_file())
                .unwrap()
                .state
                .selected_group_id,
            Some(id)
        );
        assert_ne!(fs::read_to_string(paths.slim_file()).unwrap(), "{}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            models::save_config(&paths.config_file(), &config).unwrap();
            fs::write(paths.slim_file(), "{}").unwrap();
            let directory = paths.config_file().parent().unwrap().to_owned();
            let permissions = fs::metadata(&directory).unwrap().permissions();
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o500)).unwrap();
            let result = switch_group_inner(&paths, id, |event| steps.push(event));
            fs::set_permissions(&directory, permissions).unwrap();
            assert!(result.is_err());
            assert_eq!(
                steps,
                ["group_switch_validated", "group_switch_projection_complete"]
            );
            assert_ne!(fs::read_to_string(paths.slim_file()).unwrap(), "{}");
            assert_eq!(models::load_config(&paths.config_file()).unwrap(), config);
        }

        steps.clear();
        config.groups[0].group_type = GroupType::Native;
        models::save_config(&paths.config_file(), &config).unwrap();
        switch_group_inner(&paths, id, |event| steps.push(event)).unwrap();
        assert_eq!(steps, ["group_switch_validated"]);
        assert!(!paths.opencode_file().exists());
    }

    #[test]
    fn switch_partial_outcome_when_projection_publishes_before_config_failure() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        let id = Uuid::new_v4();
        let mut config = app_config_with_group(native_group(id, "native", "acme/new"));
        config.state.selected_group_id = None;
        models::save_config(&paths.config_file(), &config).unwrap();
        fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();
        fs::write(paths.opencode_file(), NATIVE_FIXTURE).unwrap();
        let target_before = fs::read(paths.opencode_file()).unwrap();
        #[cfg(unix)]
        let identity_before = file_identity(&paths.opencode_file());
        let config_before = fs::read(paths.config_file()).unwrap();
        let config_path = paths.config_file();
        let backup = config_path.with_file_name("config.json.before-failed-publish");
        let mut checkpoints = Vec::new();

        let error = switch_group_inner(&paths, id, |checkpoint| {
            checkpoints.push(checkpoint);
            if checkpoint == "group_switch_projection_complete" {
                fs::rename(&config_path, &backup).unwrap();
                fs::create_dir(&config_path).unwrap();
            }
        })
        .unwrap_err();

        assert_eq!(
            error.outcome.map(|outcome| outcome.disposition),
            Some(MutationDisposition::Partial)
        );
        assert_eq!(
            checkpoints,
            ["group_switch_validated", "group_switch_projection_complete"]
        );
        let projected = fs::read_to_string(paths.opencode_file()).unwrap();
        assert!(projected.contains("\"model\": \"acme/new\""), "{projected}");
        assert_ne!(fs::read(paths.opencode_file()).unwrap(), target_before);
        #[cfg(unix)]
        assert_ne!(file_identity(&paths.opencode_file()), identity_before);
        assert_eq!(fs::read(&backup).unwrap(), config_before);
        assert!(config_path.is_dir());
        assert_no_publish_artifacts(paths.opencode_file().parent().unwrap());
    }

    #[test]
    fn switch_noop_projection_config_failure_is_not_partial() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        let id = Uuid::new_v4();
        let config = app_config_with_group(native_group(id, "native", "acme/new"));
        models::save_config(&paths.config_file(), &config).unwrap();
        fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();
        fs::write(paths.opencode_file(), NOOP_NATIVE_FIXTURE).unwrap();
        let config_before = fs::read(paths.config_file()).unwrap();
        #[cfg(unix)]
        let identity_before = file_identity(&paths.opencode_file());
        let mut checkpoints = Vec::new();

        let error = switch_group_inner(&paths, id, |checkpoint| {
            checkpoints.push(checkpoint);
            if checkpoint == "group_switch_projection_complete" {
                fs::rename(
                    paths.config_file(),
                    paths.config_file().with_extension("json.backup"),
                )
                .unwrap();
                fs::create_dir(paths.config_file()).unwrap();
            }
        })
        .unwrap_err();

        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(error.outcome, None);
        assert_eq!(
            checkpoints,
            ["group_switch_validated", "group_switch_projection_complete"]
        );
        assert_eq!(
            fs::read(paths.config_file().with_extension("json.backup")).unwrap(),
            config_before
        );
        assert!(paths.config_file().is_dir());
        assert_eq!(
            fs::read_to_string(paths.opencode_file()).unwrap(),
            NOOP_NATIVE_FIXTURE
        );
        #[cfg(unix)]
        assert_eq!(file_identity(&paths.opencode_file()), identity_before);
        assert_no_publish_artifacts(paths.opencode_file().parent().unwrap());
    }

    #[test]
    fn save_group_duplicate_name_is_not_dispatched() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        let existing = native_group(Uuid::new_v4(), "same name", "acme/old");
        let incoming = native_group(Uuid::new_v4(), " Same Name ", "acme/new");
        let config = app_config_with_group(existing);
        models::save_config(&paths.config_file(), &config).unwrap();
        let config_before = fs::read(paths.config_file()).unwrap();

        let error = save_group(&paths, incoming).unwrap_err();

        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert_eq!(
            error.outcome.map(|outcome| outcome.disposition),
            Some(MutationDisposition::NotDispatched)
        );
        assert_eq!(fs::read(paths.config_file()).unwrap(), config_before);
        assert!(!paths.opencode_file().exists());
    }

    #[test]
    fn switch_missing_group_is_not_dispatched() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());

        let error = switch_group(&paths, Uuid::new_v4(), |_| {}).unwrap_err();

        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(
            error.outcome.map(|outcome| outcome.disposition),
            Some(MutationDisposition::NotDispatched)
        );
        assert!(!paths.config_file().exists());
        assert!(!paths.opencode_file().exists());
    }

    #[test]
    fn switch_group_selected_noop_is_success() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        let id = Uuid::new_v4();
        let group = native_group(id, "selected", "acme/new");
        let mut config = app_config_with_group(group);
        config.state.selected_group_id = Some(id);
        config.state.selected_group_name = Some("selected".to_owned());
        models::save_config(&paths.config_file(), &config).unwrap();
        let config_before = fs::read(paths.config_file()).unwrap();

        switch_group(&paths, id, |_| {}).unwrap();

        assert_eq!(fs::read(paths.config_file()).unwrap(), config_before);
        assert!(!paths.opencode_file().exists());
        assert!(!paths.slim_file().exists());
    }

    #[test]
    fn persist_group_lifecycle_partial_when_slim_projection_publishes_before_config_failure() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp.path());
        let id = Uuid::new_v4();
        let group = slim_group(id, "lifecycle-slim");
        let mut config = app_config_with_group(group.clone());
        config.state.selected_group_id = Some(id);
        config.state.selected_group_name = Some(group.name.clone());

        fs::create_dir_all(paths.slim_file().parent().unwrap()).unwrap();
        fs::write(paths.slim_file(), SLIM_FIXTURE).unwrap();
        fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();
        fs::write(paths.opencode_file(), OPENCODE_FIXTURE).unwrap();
        fs::create_dir_all(paths.app_config_dir()).unwrap();
        let unrelated = paths.app_config_dir().join("unrelated.txt");
        fs::write(&unrelated, b"unrelated").unwrap();
        let config_dir = paths.config_file();
        fs::create_dir(&config_dir).unwrap();
        let marker = config_dir.join("marker.txt");
        fs::write(&marker, b"marker").unwrap();

        let error = persist_group_lifecycle(&paths, None, &group, config).unwrap_err();

        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(
            error.outcome.map(|outcome| outcome.disposition),
            Some(MutationDisposition::Partial)
        );
        let slim_after = fs::read_to_string(paths.slim_file()).unwrap();
        assert_ne!(slim_after, SLIM_FIXTURE);
        assert!(slim_after.contains("lifecycle-slim"), "{slim_after}");
        assert!(slim_after.contains("acme/fast"), "{slim_after}");
        assert!(config_dir.is_dir());
        assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated".to_vec());
        assert_eq!(fs::read(&marker).unwrap(), b"marker".to_vec());
        assert_eq!(
            fs::read(paths.opencode_file()).unwrap(),
            OPENCODE_FIXTURE.as_bytes().to_vec()
        );
        assert_no_publish_artifacts(paths.slim_file().parent().unwrap());
        assert_no_publish_artifacts(&config_dir);
    }

    #[test]
    fn copy_name_search_skips_existing_suffixes_case_insensitively() {
        let groups = ["  Team Copy  ", "team copy 2", "TEAM COPY 3"].map(|name| ModelGroup {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            description: String::new(),
            group_type: GroupType::Native,
            open_code_agent_overrides: Vec::new(),
            slim_agent_overrides: None,
            omo_agent_overrides: None,
            omo_category_mappings: None,
            slim_agent_config: None,
            is_enabled: true,
            updated_at: time::OffsetDateTime::now_utc(),
        });
        assert_eq!(
            unique_copy_group_name("Team", &groups).unwrap(),
            "Team Copy 4"
        );
        assert_eq!(unique_copy_group_name("  ", &[]).unwrap(), "Copy");
    }

    #[test]
    fn save_group_two_phase_commit_aborts_before_writing_when_target_is_corrupt() {
        let temp_dir = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(temp_dir.path());

        fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();
        fs::write(
            paths.opencode_file(),
            r#"{
  "$schema": "https://opencode.ai/config.json",
  "providers": {
    "acme": {
      "models": {
        "fast": {}
      }
    }
  }
}"#,
        )
        .unwrap();

        fs::create_dir_all(paths.slim_file().parent().unwrap()).unwrap();
        fs::write(paths.slim_file(), "{\n  \"presets\": {}\n}\n").unwrap();

        fs::create_dir_all(paths.omo_file().parent().unwrap()).unwrap();
        fs::write(paths.omo_file(), "{\n}\n").unwrap();

        let slim_group = ModelGroup {
            id: Uuid::new_v4(),
            name: "test-slim".to_owned(),
            description: "test".to_owned(),
            group_type: GroupType::Slim,
            open_code_agent_overrides: Vec::new(),
            slim_agent_overrides: Some(vec![crate::models::AgentModelBinding {
                agent_name: "reviewer".to_owned(),
                model_ref: "acme/fast".to_owned(),
                variant: None,
            }]),
            omo_agent_overrides: None,
            omo_category_mappings: None,
            slim_agent_config: None,
            is_enabled: true,
            updated_at: time::OffsetDateTime::now_utc(),
        };

        let (saved_group, _) = save_group(&paths, slim_group).unwrap();
        switch_group(&paths, saved_group.id, |_| {}).unwrap();

        let slim_content_before = fs::read_to_string(paths.slim_file()).unwrap();
        assert!(slim_content_before.contains("test-slim"));
        assert!(slim_content_before.contains("acme/fast"));

        // Corrupt OMO file so Phase 1 parsing will fail.
        fs::write(paths.omo_file(), "{").unwrap();

        // Switch selected group type from Slim to OMO.
        let mut omo_group = saved_group.clone();
        omo_group.group_type = GroupType::Omo;
        omo_group.omo_agent_overrides = Some(vec![crate::models::AgentModelBinding {
            agent_name: "reviewer".to_owned(),
            model_ref: "acme/fast".to_owned(),
            variant: None,
        }]);

        let result = save_group(&paths, omo_group);
        assert!(
            result.is_err(),
            "save_group must fail on corrupt OMO target"
        );

        // Slim file must be completely untouched - preset preserved!
        let slim_content_after = fs::read_to_string(paths.slim_file()).unwrap();
        assert_eq!(
            slim_content_after, slim_content_before,
            "Slim preset must remain unmodified when commit aborts in Phase 1"
        );

        // AppConfig must still hold the original Slim group.
        let config = models::load_config(&paths.config_file()).unwrap();
        let group_in_config = config
            .groups
            .iter()
            .find(|g| g.id == saved_group.id)
            .expect("group exists in config");
        assert_eq!(group_in_config.group_type, GroupType::Slim);
    }

    #[test]
    fn read_opencode_parses_existing_snapshot_and_bootstraps_missing_source() {
        let (temp, path) = opencode_fixture(OPENCODE_FIXTURE);
        let (snapshot, document) = read_opencode(&path).unwrap();
        let snapshot = snapshot.expect("existing source snapshot");
        assert_eq!(snapshot.content, OPENCODE_FIXTURE);
        assert_eq!(document.content(), OPENCODE_FIXTURE);
        assert_eq!(document.raw().get("owned"), Some(&Value::Bool(false)));
        assert!(document.content().contains("// keep"));

        let missing = missing_opencode_path(&temp);
        let (snapshot, document) = read_opencode(&missing).unwrap();
        assert!(snapshot.is_none());
        assert!(!missing.exists());
        let bootstrap = JsoncDoc::bootstrap(OPENCODE_SCHEMA);
        assert_eq!(document.content(), bootstrap.content());
        assert_eq!(
            document.raw().get("$schema"),
            Some(&Value::String(OPENCODE_SCHEMA.to_owned()))
        );
    }

    #[test]
    fn read_opencode_rejects_malformed_source_without_touching_bytes() {
        const MALFORMED: &str = "{\n  \"$schema\": ";
        let (temp, path) = opencode_fixture(MALFORMED);
        let error = read_opencode(&path)
            .err()
            .expect("malformed source must fail parsing");
        assert_eq!(error.code, ErrorCode::ValidationFailed);
        assert_eq!(fs::read_to_string(&path).unwrap(), MALFORMED);
        assert_no_publish_artifacts(temp.path());
    }

    #[test]
    fn publish_opencode_validated_noop_preserves_inode_and_revision() {
        let (temp, path) = opencode_fixture(OPENCODE_FIXTURE);
        let (snapshot, document) = read_opencode(&path).unwrap();
        let snapshot = snapshot.expect("existing source snapshot");
        let revision_before = snapshot.revision();
        #[cfg(unix)]
        let identity_before = file_identity(&path);

        let published = publish_opencode(&path, Some(snapshot), &document).unwrap();
        assert!(
            !published,
            "unchanged document must report a false publication"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), OPENCODE_FIXTURE);

        let (after_snapshot, after_document) = read_opencode(&path).unwrap();
        let after_snapshot = after_snapshot.expect("unchanged source snapshot");
        assert_eq!(after_snapshot.revision(), revision_before);
        assert_eq!(after_document.content(), document.content());
        #[cfg(unix)]
        assert_eq!(file_identity(&path), identity_before);
        assert_no_publish_artifacts(temp.path());
    }

    #[test]
    fn publish_opencode_replaces_existing_source_and_reports_publication() {
        let (temp, path) = opencode_fixture(OPENCODE_FIXTURE);
        let (snapshot, mut document) = read_opencode(&path).unwrap();
        let snapshot = snapshot.expect("existing source snapshot");
        let revision_before = snapshot.revision();
        #[cfg(unix)]
        let identity_before = file_identity(&path);
        document.patch(&["owned"], Some(Value::Bool(true))).unwrap();
        assert_ne!(document.content(), OPENCODE_FIXTURE);

        let published = publish_opencode(&path, Some(snapshot), &document).unwrap();
        assert!(
            published,
            "changed existing source must report a true publication"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), document.content());

        let (after_snapshot, read_back) = read_opencode(&path).unwrap();
        let after_snapshot = after_snapshot.expect("published source snapshot");
        assert_eq!(read_back.raw().get("owned"), Some(&Value::Bool(true)));
        assert!(read_back.content().contains("// keep"));
        assert_ne!(after_snapshot.revision(), revision_before);
        #[cfg(unix)]
        assert_ne!(file_identity(&path), identity_before);
        assert_no_publish_artifacts(temp.path());
    }

    #[test]
    fn publish_opencode_rejects_external_change_without_touching_external_bytes() {
        let (temp, path) = opencode_fixture(OPENCODE_FIXTURE);
        let (snapshot, mut document) = read_opencode(&path).unwrap();
        let snapshot = snapshot.expect("existing source snapshot");
        document.patch(&["owned"], Some(Value::Bool(true))).unwrap();
        fs::write(&path, EXTERNAL_FIXTURE).unwrap();

        let error = publish_opencode(&path, Some(snapshot), &document).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(fs::read_to_string(&path).unwrap(), EXTERNAL_FIXTURE);
        assert_no_publish_artifacts(temp.path());
    }

    #[test]
    fn publish_opencode_creates_missing_source_exclusively() {
        let temp = tempfile::tempdir().unwrap();
        let path = missing_opencode_path(&temp);
        let (snapshot, mut document) = read_opencode(&path).unwrap();
        assert!(snapshot.is_none());
        document.patch(&["owned"], Some(Value::Bool(true))).unwrap();

        let published = publish_opencode(&path, snapshot, &document).unwrap();
        assert!(
            published,
            "missing source must report a true exclusive create"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), document.content());

        let (snapshot, read_back) = read_opencode(&path).unwrap();
        assert!(snapshot.is_some());
        assert_eq!(read_back.raw().get("owned"), Some(&Value::Bool(true)));
        assert_eq!(
            read_back.raw().get("$schema"),
            Some(&Value::String(OPENCODE_SCHEMA.to_owned()))
        );
        assert_no_publish_artifacts(path.parent().unwrap());
    }

    #[test]
    fn publish_opencode_refuses_competing_create_and_preserves_competitor_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let path = missing_opencode_path(&temp);
        let (snapshot, mut document) = read_opencode(&path).unwrap();
        assert!(snapshot.is_none());
        document
            .patch(&["owned"], Some(Value::String("planned".to_owned())))
            .unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, EXTERNAL_FIXTURE).unwrap();

        let error = publish_opencode(&path, snapshot, &document).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(fs::read_to_string(&path).unwrap(), EXTERNAL_FIXTURE);
        assert_no_publish_artifacts(path.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn publish_opencode_rejects_symlink_retarget_without_touching_targets() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let target_a = temp.path().join("target-a.json");
        let target_b = temp.path().join("target-b.json");
        let link = temp.path().join("opencode.json");
        fs::write(&target_a, OPENCODE_FIXTURE).unwrap();
        fs::write(&target_b, EXTERNAL_FIXTURE).unwrap();
        symlink(&target_a, &link).unwrap();

        let (snapshot, mut document) = read_opencode(&link).unwrap();
        let snapshot = snapshot.expect("symlink source snapshot");
        assert_eq!(snapshot.path, fs::canonicalize(&target_a).unwrap());
        assert_eq!(snapshot.aliases, vec![link.clone()]);
        document.patch(&["owned"], Some(Value::Bool(true))).unwrap();

        fs::remove_file(&link).unwrap();
        symlink(&target_b, &link).unwrap();
        let error = publish_opencode(&link, Some(snapshot), &document).unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(fs::read_to_string(&target_a).unwrap(), OPENCODE_FIXTURE);
        assert_eq!(fs::read_to_string(&target_b).unwrap(), EXTERNAL_FIXTURE);
        assert_eq!(fs::read_link(&link).unwrap(), target_b);
        assert_no_publish_artifacts(temp.path());
    }
}
