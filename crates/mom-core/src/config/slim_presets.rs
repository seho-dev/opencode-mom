use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::document::{JsoncDoc, SLIM_SCHEMA};
use crate::error::AppError;
use crate::models::{GroupType, load_config};

/// One user-managed native Slim preset: its name and raw JSON config object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlimPresetEntry {
    pub name: String,
    pub config: Value,
}

/// Returns all native (non-group-owned) preset entries from the Slim file.
///
/// Group-owned presets are those whose name equals the `name` of any Slim group in the
/// app config. These are managed by the group lifecycle and excluded from CRUD.
pub fn list_slim_presets(
    slim_path: &Path,
    config_file: &Path,
) -> Result<Vec<SlimPresetEntry>, AppError> {
    let document = JsoncDoc::read(slim_path, SLIM_SCHEMA)?;
    let group_names = slim_group_names(config_file)?;
    Ok(preset_entries(&document, &group_names))
}

/// Creates or replaces a native preset in the Slim file.
///
/// Rejects names that belong to a Slim group (group-owned names are reserved).
pub fn upsert_slim_preset(
    slim_path: &Path,
    config_file: &Path,
    name: &str,
    config: Value,
) -> Result<(), AppError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::validation("preset name must not be blank"));
    }
    let group_names = slim_group_names(config_file)?;
    if group_names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        return Err(AppError::validation(
            "preset name is reserved by an existing Slim group",
        ));
    }
    if !config.is_object() {
        return Err(AppError::validation("preset config must be a JSON object"));
    }

    let mut document = JsoncDoc::read(slim_path, SLIM_SCHEMA)?;
    document.patch(&["presets", name], Some(config))?;
    document.save(slim_path)
}

/// Deletes a native preset from the Slim file.
///
/// Group-owned names (preset name == group name) are not reachable via this API.
pub fn delete_slim_preset_native(
    slim_path: &Path,
    config_file: &Path,
    name: &str,
) -> Result<(), AppError> {
    let config = load_config(config_file)?;

    // Block if it is a group-owned name (would corrupt group lifecycle).
    let group_names = slim_group_names_from_config(&config);
    if group_names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        return Err(AppError::validation(
            "preset name is reserved by an existing Slim group",
        ));
    }

    let mut document = JsoncDoc::read(slim_path, SLIM_SCHEMA)?;
    if document
        .raw()
        .get("presets")
        .and_then(Value::as_object)
        .and_then(|presets| {
            presets
                .keys()
                .find(|key| key.eq_ignore_ascii_case(name))
                .map(|key| key.to_owned())
        })
        .is_none()
    {
        return Err(AppError::not_found("preset not found"));
    }

    document.patch(&["presets", name], None)?;
    document.save(slim_path)
}

/// Renames a native preset in the Slim file and updates all references atomically.
///
/// Updates:
/// - The preset key itself (`presets.<old>` → `presets.<new>`)
/// - `preset` active reference if it points at the old name
///
/// Rejects:
/// - `old_name` that does not exist as a native preset (not group-owned)
/// - `new_name` that collides with a group-owned name or existing preset
pub fn rename_slim_preset_native(
    slim_path: &Path,
    config_file: &Path,
    old_name: &str,
    new_name: &str,
) -> Result<(), AppError> {
    let old_name = old_name.trim();
    let new_name = new_name.trim();
    if old_name.is_empty() || new_name.is_empty() {
        return Err(AppError::validation("preset name must not be blank"));
    }
    if old_name.eq_ignore_ascii_case(new_name) {
        // No-op rename: nothing to do.
        return Ok(());
    }

    // Hold the config write lock for the entire operation so the Slim write and config
    // write are serialized against any concurrent group saves.
    let _write = crate::models::config_write_lock();

    let config = crate::models::load_config(config_file)?;
    let group_names = slim_group_names_from_config(&config);

    // Source must be native (not group-owned).
    if group_names.iter().any(|n| n.eq_ignore_ascii_case(old_name)) {
        return Err(AppError::validation(
            "preset name is reserved by an existing Slim group",
        ));
    }

    // Destination must not collide with group-owned names.
    if group_names.iter().any(|n| n.eq_ignore_ascii_case(new_name)) {
        return Err(AppError::validation(
            "new preset name is reserved by an existing Slim group",
        ));
    }

    let document = JsoncDoc::read(slim_path, SLIM_SCHEMA)?;

    // Source must exist.
    let exists = document
        .raw()
        .get("presets")
        .and_then(Value::as_object)
        .is_some_and(|presets| presets.keys().any(|k| k.eq_ignore_ascii_case(old_name)));
    if !exists {
        return Err(AppError::not_found("preset not found"));
    }

    // Destination must not already exist.
    let taken = document
        .raw()
        .get("presets")
        .and_then(Value::as_object)
        .is_some_and(|presets| {
            presets
                .keys()
                .any(|k| k.eq_ignore_ascii_case(new_name) && !k.eq_ignore_ascii_case(old_name))
        });
    if taken {
        return Err(AppError::validation(
            "a preset with that name already exists",
        ));
    }

    // Rewrite Slim file (preset key + active ref).
    let updated = crate::projection::rename_slim_preset(&document, old_name, new_name)?;
    updated.save(slim_path)?;

    Ok(())
}

// --- helpers ---

fn slim_group_names(config_file: &Path) -> Result<Vec<String>, AppError> {
    let config = load_config(config_file)?;
    Ok(slim_group_names_from_config(&config))
}

fn slim_group_names_from_config(config: &crate::models::AppConfig) -> Vec<String> {
    config
        .groups
        .iter()
        .filter(|group| group.group_type == GroupType::Slim)
        .map(|group| group.name.clone())
        .collect()
}

fn preset_entries(document: &JsoncDoc, exclude_names: &[String]) -> Vec<SlimPresetEntry> {
    let Some(presets) = document.raw().get("presets").and_then(Value::as_object) else {
        return Vec::new();
    };
    presets
        .iter()
        .filter(|(key, _)| {
            !exclude_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(key.as_str()))
        })
        .map(|(key, value)| SlimPresetEntry {
            name: key.clone(),
            config: value.clone(),
        })
        .collect()
}
