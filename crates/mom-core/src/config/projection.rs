use serde_json::{Map, Value};

use crate::document::JsoncDoc;
use crate::models::{AgentModelBinding, GroupType, ModelGroup, OmoCategoryMapping};

/// Projects the active Slim group: merges its preset entries and activates the preset.
pub fn project_slim_active(
    group: &ModelGroup,
    source: &JsoncDoc,
) -> Result<JsoncDoc, crate::error::AppError> {
    let mut document = source.clone();
    if group.group_type != GroupType::Slim {
        return Ok(document);
    }
    merge_slim_preset(
        &mut document,
        &group.name,
        group.slim_agent_overrides.as_deref(),
        group.slim_agent_config.as_ref(),
        None, // activation: preserve all existing preset keys, no removal
    )?;
    document.patch(&["preset"], Some(Value::String(group.name.clone())))?;

    Ok(document)
}

/// Merges the group's Slim overrides into its named preset, preserving residual entries.
pub fn update_slim_preset(
    source: &JsoncDoc,
    name: &str,
    overrides: Option<&[AgentModelBinding]>,
    agent_config: Option<&Map<String, Value>>,
    previous_agent_config: Option<&Map<String, Value>>,
) -> Result<JsoncDoc, crate::error::AppError> {
    let mut document = source.clone();
    merge_slim_preset(
        &mut document,
        name,
        overrides,
        agent_config,
        previous_agent_config,
    )?;

    Ok(document)
}

pub fn rename_slim_preset(
    source: &JsoncDoc,
    old_name: &str,
    new_name: &str,
) -> Result<JsoncDoc, crate::error::AppError> {
    let mut document = source.clone();
    if let Some(preset) = slim_preset(source, old_name) {
        let entries: Vec<(String, Value)> =
            preset.iter().map(|(k, v)| (k.clone(), v.clone())).collect();

        for (key, value) in entries {
            document.patch(&["presets", new_name, key.as_str()], Some(value))?;
        }
        document.patch(&["presets", old_name], None)?;
    }

    if active_slim_preset(source) == Some(old_name) {
        document.patch(&["preset"], Some(Value::String(new_name.to_owned())))?;
    }

    Ok(document)
}

pub fn delete_slim_preset(
    source: &JsoncDoc,
    name: &str,
) -> Result<JsoncDoc, crate::error::AppError> {
    let mut document = source.clone();
    document.patch(&["presets", name], None)?;
    if active_slim_preset(source) == Some(name) {
        document.patch(&["preset"], None)?;
    }

    Ok(document)
}

fn slim_preset<'a>(document: &'a JsoncDoc, name: &str) -> Option<&'a Map<String, Value>> {
    document
        .raw()
        .get("presets")
        .and_then(Value::as_object)
        .and_then(|presets| presets.get(name))
        .and_then(Value::as_object)
}

fn active_slim_preset(document: &JsoncDoc) -> Option<&str> {
    document.raw().get("preset").and_then(Value::as_str)
}

fn merge_slim_preset(
    document: &mut JsoncDoc,
    name: &str,
    overrides: Option<&[AgentModelBinding]>,
    agent_config: Option<&Map<String, Value>>,
    previous_agent_config: Option<&Map<String, Value>>,
) -> Result<(), crate::error::AppError> {
    // Build binding map: agent_name -> {model, variant?} from slim_agent_overrides.
    let bindings: Map<String, Value> = overrides
        .unwrap_or_default()
        .iter()
        .filter(|b| is_effective_binding(b))
        .map(|b| (b.agent_name.clone(), binding_value(b)))
        .collect();

    // Collect all current agent names (union of bindings + current extras).
    let agent_names: std::collections::BTreeSet<&str> = bindings
        .keys()
        .map(|k| k.as_str())
        .chain(
            agent_config
                .iter()
                .flat_map(|m| m.keys().map(|k| k.as_str())),
        )
        .collect();

    if agent_names.is_empty() {
        // Ensure the preset object exists even when empty.
        if slim_preset(document, name).is_none() {
            document.patch(&["presets", name], Some(Value::Object(Map::new())))?;
        }
        // Remove extras-only agents dropped from the previous config.
        if let Some(prev) = previous_agent_config {
            for prev_agent in prev.keys() {
                document.patch(&["presets", name, prev_agent.as_str()], None)?;
            }
        }
        return Ok(());
    }

    // For each current agent: read existing preset entry, remove stale extras keys,
    // apply binding, apply new extras — then write merged object back.
    for agent in &agent_names {
        // Read the existing entry from the document (preserves unrelated keys like mcps, permission).
        let existing: Map<String, Value> = {
            let raw = document.raw();
            let agent_obj = raw
                .get("presets")
                .and_then(Value::as_object)
                .and_then(|presets| presets.get(name))
                .and_then(Value::as_object)
                .and_then(|p| p.get(*agent))
                .and_then(Value::as_object);
            agent_obj.cloned().unwrap_or_default()
        };

        let mut entry = existing;

        // Remove keys that were in the previous extras for this agent (stale managed keys).
        if let Some(prev_extras) = previous_agent_config
            .and_then(|m| m.get(*agent))
            .and_then(Value::as_object)
        {
            for prev_key in prev_extras.keys() {
                entry.remove(prev_key);
            }
        }
        // Remove binding-managed keys so they can be refreshed.
        entry.remove("model");
        entry.remove("variant");

        // Apply binding model/variant.
        if let Some(Value::Object(bval)) = bindings.get(*agent) {
            for (k, v) in bval {
                entry.insert(k.clone(), v.clone());
            }
        }

        // Extras overlay (extras win over binding for model/variant too).
        if let Some(extras_obj) = agent_config.and_then(|m| m.get(*agent)) {
            if let Some(extras_map) = extras_obj.as_object() {
                for (k, v) in extras_map {
                    entry.insert(k.clone(), v.clone());
                }
            }
        }

        document.patch(&["presets", name, agent], Some(Value::Object(entry)))?;
    }

    // Remove extras-only agents that existed in the previous config but are no longer present.
    if let Some(prev) = previous_agent_config {
        for prev_agent in prev.keys() {
            if !agent_names.contains(prev_agent.as_str()) {
                // Only remove if the agent has no binding (was extras-only).
                if !bindings.contains_key(prev_agent.as_str()) {
                    document.patch(&["presets", name, prev_agent.as_str()], None)?;
                }
            }
        }
    }

    Ok(())
}

fn binding_value(binding: &AgentModelBinding) -> Value {
    model_value(&binding.model_ref, binding.variant.as_deref())
}

/// Patches the freeform `opencode` agent/category mappings of an active OMO group.
/// Existing entries not represented by the group are residual and left untouched.
pub fn project_omo(
    group: &ModelGroup,
    source: &JsoncDoc,
) -> Result<JsoncDoc, crate::error::AppError> {
    let mut document = source.clone();
    if group.group_type != GroupType::Omo {
        return Ok(document);
    }

    for (name, value) in mapping_values(group.omo_agent_overrides.as_deref().unwrap_or_default()) {
        document.patch(&["opencode", "agents", name.as_str()], Some(value))?;
    }

    for (name, value) in category_values(group.omo_category_mappings.as_deref().unwrap_or_default())
    {
        document.patch(&["opencode", "categories", name.as_str()], Some(value))?;
    }

    Ok(document)
}

/// Removes only the OMO mappings owned by the group; residual entries are preserved.
pub fn remove_omo_mappings(
    group: &ModelGroup,
    source: &JsoncDoc,
) -> Result<JsoncDoc, crate::error::AppError> {
    let mut document = source.clone();
    for (name, _) in mapping_values(group.omo_agent_overrides.as_deref().unwrap_or_default()) {
        document.patch(&["opencode", "agents", name.as_str()], None)?;
    }

    for (name, _) in category_values(group.omo_category_mappings.as_deref().unwrap_or_default()) {
        document.patch(&["opencode", "categories", name.as_str()], None)?;
    }

    Ok(document)
}

pub fn has_effective_opencode_overrides(group: &ModelGroup) -> bool {
    group
        .open_code_agent_overrides
        .iter()
        .any(is_effective_binding)
}

/// Patches native OpenCode agent models/variants for the group. Never creates agents;
/// missing ones produce warnings.
pub fn project_opencode(
    group: &ModelGroup,
    source: &JsoncDoc,
) -> Result<(JsoncDoc, Vec<String>), crate::error::AppError> {
    let mut document = source.clone();
    let mut warnings = Vec::new();
    if group.group_type != GroupType::Native {
        return Ok((document, warnings));
    }

    if !document.raw().get("agents").is_some_and(Value::is_object) {
        for binding in group
            .open_code_agent_overrides
            .iter()
            .filter(|binding| is_effective_binding(binding))
        {
            warnings.push(format!(
                "OpenCode config has no valid top-level 'agents' object; skipped model override for '{}'.",
                binding.agent_name
            ));
        }

        return Ok((document, warnings));
    }

    for binding in group
        .open_code_agent_overrides
        .iter()
        .filter(|binding| is_effective_binding(binding))
    {
        let agents = document.raw().get("agents").and_then(Value::as_object);
        if !agents
            .and_then(|agents| agents.get(&binding.agent_name))
            .is_some_and(Value::is_object)
        {
            warnings.push(format!(
                "OpenCode agent '{}' was not found; skipped model override.",
                binding.agent_name
            ));
            continue;
        }
        // V2 joins the variant onto the selector: provider/model#variant.
        let selector = match binding
            .variant
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            Some(variant) => format!("{}#{}", binding.model_ref, variant),
            None => binding.model_ref.clone(),
        };
        let path = ["agents", binding.agent_name.as_str(), "model"];
        document.patch(&path, Some(Value::String(selector)))?;
    }

    Ok((document, warnings))
}

/// Reads the per-agent resource keys (`mcps`, `skills`, `disabled_mcps`) from the
/// group-owned preset in a Slim document. Returns `None` when the group is not Slim,
/// has no exact-name preset, or the preset has no agent resource entries.
/// Never writes to the document.
pub fn read_slim_agent_config(
    group: &ModelGroup,
    slim_doc: &JsoncDoc,
) -> Option<Map<String, Value>> {
    if group.group_type != GroupType::Slim {
        return None;
    }
    let preset = slim_preset(slim_doc, &group.name)?;

    let mut agent_config = group.slim_agent_config.clone().unwrap_or_default();
    for (agent_name, agent_val) in preset {
        if let Some(agent_obj) = agent_val.as_object() {
            let mut entry = Map::new();
            for key in &["mcps", "skills", "disabled_mcps"] {
                if let Some(v) = agent_obj.get(*key) {
                    entry.insert((*key).to_owned(), v.clone());
                }
            }
            if !entry.is_empty() {
                let stored = agent_config
                    .entry(agent_name.clone())
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(stored) = stored.as_object_mut() {
                    stored.extend(entry);
                } else {
                    *stored = Value::Object(entry);
                }
            }
        }
    }

    if agent_config.is_empty() {
        None
    } else {
        Some(agent_config)
    }
}

pub fn remove_opencode_overrides(
    group: &ModelGroup,
    source: &JsoncDoc,
) -> Result<JsoncDoc, crate::error::AppError> {
    let mut document = source.clone();
    for binding in group
        .open_code_agent_overrides
        .iter()
        .filter(|binding| is_effective_binding(binding))
    {
        document.patch(&["agents", binding.agent_name.as_str(), "model"], None)?;
    }

    Ok(document)
}

fn is_effective_binding(binding: &AgentModelBinding) -> bool {
    !binding.agent_name.trim().is_empty() && !binding.model_ref.trim().is_empty()
}

fn mapping_values(bindings: &[AgentModelBinding]) -> Map<String, Value> {
    bindings
        .iter()
        .filter(|binding| is_effective_binding(binding))
        .map(|binding| {
            (
                binding.agent_name.clone(),
                model_value(&binding.model_ref, binding.variant.as_deref()),
            )
        })
        .collect()
}

fn category_values(bindings: &[OmoCategoryMapping]) -> Map<String, Value> {
    bindings
        .iter()
        .filter(|binding| {
            !binding.category_name.trim().is_empty() && !binding.model_ref.trim().is_empty()
        })
        .map(|binding| {
            (
                binding.category_name.clone(),
                model_value(&binding.model_ref, binding.variant.as_deref()),
            )
        })
        .collect()
}

fn model_value(model: &str, variant: Option<&str>) -> Value {
    let mut value = Map::new();
    value.insert("model".to_owned(), Value::String(model.to_owned()));
    if let Some(variant) = variant.filter(|value| !value.trim().is_empty()) {
        value.insert("variant".to_owned(), Value::String(variant.to_owned()));
    }
    Value::Object(value)
}
