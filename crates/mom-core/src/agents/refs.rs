pub use crate::agents::collect_agent_references;
use crate::document::JsoncDoc;
use crate::error::AppError;
pub use crate::model_ref::{AgentReference, AgentReferenceIndex, AgentReferenceKind};
use crate::paths::ConfigPaths;
use serde_json::Value;

// Re-export so callers that address these types via `refs::*` continue to compile.
pub use crate::model_ref::{
    model_reference_locations, ModelRef, ModelReference, ModelReferenceIndex, ReferenceSource,
};

const OMO_OPENCODE_BLOCK: &str = "opencode";

/// Scans Slim and OMO files for model references used by deletion protection.
pub fn scan_plugin_references(paths: &ConfigPaths) -> Result<Vec<ModelReference>, AppError> {
    let mut references = Vec::new();
    if let Some(content) = crate::document::read_text(&paths.slim_file())? {
        let document = JsoncDoc::parse(&content)?;
        scan_slim(&document, &mut references)?;
    }

    if let Some(content) = crate::document::read_text(&paths.omo_file())? {
        let document = JsoncDoc::parse(&content)?;
        scan_omo(&document, &mut references)?;
    }
    references.sort();

    Ok(references)
}

fn scan_slim(document: &JsoncDoc, references: &mut Vec<ModelReference>) -> Result<(), AppError> {
    let Some(presets) = document.raw().get("presets") else {
        return Ok(());
    };
    let presets = presets
        .as_object()
        .ok_or_else(|| AppError::validation("Slim presets must be an object"))?;

    for (preset, entries) in presets {
        let entries = entries.as_object().ok_or_else(|| {
            AppError::validation(format!("Slim presets.{preset} must be an object"))
        })?;

        for (agent, entry) in entries {
            let entry = entry.as_object().ok_or_else(|| {
                AppError::validation(format!("Slim presets.{preset}.{agent} must be an object"))
            })?;
            if let Some(model) = entry.get("model").and_then(Value::as_str) {
                if !model.is_empty() {
                    references.push(ModelReference {
                        source: ReferenceSource::SlimPreset,
                        location: format!("presets.{preset}.{agent}.model"),
                        model_ref: ModelRef::parse(model)?,
                    });
                }
            }
        }
    }

    Ok(())
}

fn scan_omo(document: &JsoncDoc, references: &mut Vec<ModelReference>) -> Result<(), AppError> {
    let Some(opencode) = document.raw().get(OMO_OPENCODE_BLOCK) else {
        return Ok(());
    };
    let opencode = opencode
        .as_object()
        .ok_or_else(|| AppError::validation("OMO opencode must be an object"))?;

    for (key, source) in [
        ("agents", ReferenceSource::OmoAgent),
        ("categories", ReferenceSource::OmoCategory),
    ] {
        let Some(entries) = opencode.get(key) else {
            continue;
        };
        let entries = entries
            .as_object()
            .ok_or_else(|| AppError::validation(format!("OMO opencode.{key} must be an object")))?;

        for (name, entry) in entries {
            let entry = entry.as_object().ok_or_else(|| {
                AppError::validation(format!("OMO opencode.{key}.{name} must be an object"))
            })?;
            if let Some(model) = entry.get("model").and_then(Value::as_str) {
                if !model.is_empty() {
                    references.push(ModelReference {
                        source,
                        location: format!("{OMO_OPENCODE_BLOCK}.{key}.{name}.model"),
                        model_ref: ModelRef::parse(model)?,
                    });
                }
            }
        }
    }

    Ok(())
}

/// Builds the index used to protect models from deletion while still referenced.
pub fn collect_model_references(paths: &ConfigPaths) -> Result<ModelReferenceIndex, AppError> {
    let mut references = crate::agent_sources::model_references(paths)?;
    let config = crate::models::load_config(&paths.config_file())?;
    for group in &config.groups {
        for (field, name, model) in crate::models::group_model_references(group) {
            references.push(ModelReference {
                source: ReferenceSource::ApplicationGroup,
                location: format!("group.{}.{field}.{name}.model", group.id),
                model_ref: ModelRef::parse(model).map_err(|error| {
                    if field == "omoCategoryMappings" {
                        AppError::validation(format!(
                            "invalid model reference in group '{}', category '{name}': {error}",
                            group.name
                        ))
                    } else {
                        AppError::validation(format!(
                            "invalid model reference in group '{}', field '{field}', agent '{name}': {error}",
                            group.name
                        ))
                    }
                })?,
            });
        }
    }
    references.extend(scan_plugin_references(paths)?);

    Ok(ModelReferenceIndex::new(references))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(
        source: ReferenceSource,
        location: &str,
        provider: &str,
        model: &str,
    ) -> ModelReference {
        ModelReference {
            source,
            location: location.to_owned(),
            model_ref: ModelRef::new(provider, model).unwrap(),
        }
    }

    #[test]
    fn index_preserves_order_deduplicates_exact_matches_and_filters_exactly() {
        use ReferenceSource::*;

        let expected = vec![
            reference(OpenCodeInlineAgent, "z", "acme", "fast"),
            reference(MarkdownAgent, "a", "acme", "fast"),
            reference(MarkdownAgent, "b", "acme", "fast"),
            reference(MarkdownAgent, "b", "acme", "slow"),
            reference(MarkdownAgent, "b", "acme-extra", "fast"),
            reference(ApplicationGroup, "a", "acme", "fast"),
            reference(SlimPreset, "a", "acme", "fast"),
            reference(OmoAgent, "a", "acme", "fast"),
            reference(OmoCategory, "a", "acme", "fast"),
        ];
        let index =
            ModelReferenceIndex::new(expected.iter().rev().cloned().chain([expected[2].clone()]));

        assert_eq!(index.references, expected);
        assert_eq!(
            index.for_model(&ModelRef::new("acme", "fast").unwrap()),
            [0, 1, 2, 5, 6, 7, 8].map(|i| expected[i].clone())
        );
        assert_eq!(
            index.for_provider("acme"),
            [0, 1, 2, 3, 5, 6, 7, 8].map(|i| expected[i].clone())
        );
        assert_eq!(index.for_provider("acme-extra"), [expected[4].clone()]);
        assert!(index.for_provider("acm").is_empty());
        assert!(index
            .for_model(&ModelRef::new("acme", "fas").unwrap())
            .is_empty());
    }

    #[test]
    fn empty_index_and_locations_remain_empty() {
        let index = ModelReferenceIndex::new([]);
        assert_eq!(index, ModelReferenceIndex::default());
        assert!(index.for_provider("acme").is_empty());
        assert!(index
            .for_model(&ModelRef::new("acme", "fast").unwrap())
            .is_empty());
        assert_eq!(model_reference_locations(&[]), "");
    }

    #[test]
    fn locations_keep_source_labels_input_order_and_duplicates() {
        use ReferenceSource::*;

        let references = [
            OmoCategory,
            OmoAgent,
            SlimPreset,
            ApplicationGroup,
            MarkdownAgent,
            OpenCodeInlineAgent,
            OmoCategory,
        ]
        .map(|source| reference(source, "place", "acme", "fast"));

        assert_eq!(
            model_reference_locations(&references),
            concat!(
                "omo-category at place, omo-agent at place, slim-preset at place, ",
                "application-group at place, markdown-agent at place, ",
                "opencode-inline-agent at place, omo-category at place"
            )
        );
    }
}
