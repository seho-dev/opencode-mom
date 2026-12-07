use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::{
    ModelCapabilities, ModelCost, ModelDef, ModelLimit, ModelVariant, ProviderDef,
};
use crate::{document::JsoncDoc, error::AppError, resource_file::Snapshot};
use std::path::Path;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Editor<T> {
    pub summary: T,
    pub revision: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderSection {
    Package,
    ApiKey,
    BaseUrl,
    Headers,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSection {
    Settings,
    Headers,
    Variants,
}

pub fn provider_section(
    path: &Path,
    id: &str,
    expected_revision: &str,
    section: ProviderSection,
) -> Result<Option<Value>, AppError> {
    super::validate_id(id, super::IdKind::Provider)?;
    let snapshot = source(path)?;
    check_revision(&snapshot, expected_revision)?;
    let document = JsoncDoc::parse(&snapshot.content)?;
    let provider = super::provider_from_root_value(document.raw(), id)?;
    let value = match section {
        ProviderSection::Package => provider.package.map(Value::String),
        ProviderSection::ApiKey => provider
            .settings
            .and_then(|settings| settings.api_key)
            .map(Value::String),
        ProviderSection::BaseUrl => provider
            .settings
            .and_then(|settings| settings.base_url)
            .map(Value::String),
        ProviderSection::Headers => provider
            .headers
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| AppError::validation("invalid provider section"))?,
    };
    Ok(value)
}

pub fn list_provider_summaries(path: &Path) -> Result<Vec<ProviderSummary>, AppError> {
    Ok(super::list_providers(path)?
        .iter()
        .map(ProviderSummary::from)
        .collect())
}

pub fn provider_editor(path: &Path, id: &str) -> Result<Editor<ProviderSummary>, AppError> {
    super::validate_id(id, super::IdKind::Provider)?;
    let snapshot = source(path)?;
    let document = JsoncDoc::parse(&snapshot.content)?;
    let provider = super::provider_from_root_value(document.raw(), id)?;
    Ok(Editor {
        summary: (&provider).into(),
        revision: snapshot.revision(),
    })
}

pub fn model_section(
    path: &Path,
    model_ref: &super::ModelRef,
    expected_revision: &str,
    section: ModelSection,
) -> Result<Option<Value>, AppError> {
    super::ModelRef::new(&model_ref.provider_id, &model_ref.model_id)?;
    let snapshot = source(path)?;
    check_revision(&snapshot, expected_revision)?;
    let document = JsoncDoc::parse(&snapshot.content)?;
    let provider = super::provider_from_root_value(document.raw(), &model_ref.provider_id)?;
    let model = provider
        .models
        .get(&model_ref.model_id)
        .ok_or_else(|| AppError::not_found("model not found"))?;
    let value = match section {
        ModelSection::Settings => model.settings.as_ref().map(serde_json::to_value),
        ModelSection::Headers => model.headers.as_ref().map(serde_json::to_value),
        ModelSection::Variants => model.variants.as_ref().map(serde_json::to_value),
    };
    value
        .transpose()
        .map_err(|_| AppError::validation("invalid model section"))
}

pub fn model_editor(
    path: &Path,
    model_ref: &super::ModelRef,
) -> Result<Editor<ModelSummary>, AppError> {
    super::ModelRef::new(&model_ref.provider_id, &model_ref.model_id)?;
    let snapshot = source(path)?;
    let document = JsoncDoc::parse(&snapshot.content)?;
    let provider = super::provider_from_root_value(document.raw(), &model_ref.provider_id)?;
    let model = provider
        .models
        .get(&model_ref.model_id)
        .ok_or_else(|| AppError::not_found("model not found"))?;
    Ok(Editor {
        summary: model.into(),
        revision: snapshot.revision(),
    })
}

fn source(path: &Path) -> Result<Snapshot, AppError> {
    Snapshot::read(path)?.ok_or_else(|| AppError::not_found("provider source not found"))
}

pub fn create_provider(
    path: &Path,
    id: &str,
    fields: ProviderFields,
) -> Result<Editor<ProviderSummary>, AppError> {
    super::validate_id(id, super::IdKind::Provider)?;
    if !matches!(&fields.package, FieldOp::Replace { value } if !value.trim().is_empty()) {
        return Err(AppError::validation("provider package is required"));
    }
    let snapshot = Snapshot::read(path)?;
    let mut document = match &snapshot {
        Some(snapshot) => JsoncDoc::parse(&snapshot.content)?,
        None => JsoncDoc::bootstrap(crate::document::OPENCODE_SCHEMA),
    };
    if super::providers_from_root(document.raw())?
        .iter()
        .any(|provider| provider.name == id)
    {
        return Err(AppError::validation("provider already exists"));
    }
    document.patch(
        &["providers", id],
        Some(serde_json::json!({ "models": {} })),
    )?;
    patch(&mut document, &["providers", id, "package"], fields.package)?;
    patch(
        &mut document,
        &["providers", id, "settings", "apiKey"],
        fields.api_key,
    )?;
    patch(
        &mut document,
        &["providers", id, "settings", "baseURL"],
        fields.base_url,
    )?;
    patch(&mut document, &["providers", id, "headers"], fields.headers)?;
    let provider = super::provider_from_root_value(document.raw(), id)?;
    super::validate_provider(&provider)?;
    publish_create(path, snapshot, &document, (&provider).into())
}

pub fn create_model(
    path: &Path,
    model_ref: &super::ModelRef,
    fields: ModelFields,
) -> Result<Editor<ModelSummary>, AppError> {
    super::ModelRef::new(&model_ref.provider_id, &model_ref.model_id)?;
    let snapshot = source(path)?;
    let mut document = JsoncDoc::parse(&snapshot.content)?;
    super::ensure_custom_provider_in_doc(document.raw(), &model_ref.provider_id)?;
    let provider = super::provider_from_root_value(document.raw(), &model_ref.provider_id)?;
    if provider.models.contains_key(&model_ref.model_id) {
        return Err(AppError::validation("model already exists"));
    }
    let base = [
        "providers",
        &model_ref.provider_id,
        "models",
        &model_ref.model_id,
    ];
    document.patch(
        &base,
        Some(serde_json::json!({ "name": model_ref.model_id })),
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "family"],
        fields.family,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "disabled"],
        fields.disabled,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "capabilities"],
        fields.capabilities,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "cost"],
        fields.cost,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "limit"],
        fields.limit,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "settings"],
        fields.settings,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "headers"],
        fields.headers,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "variants"],
        fields.variants,
    )?;
    let provider = super::provider_from_root_value(document.raw(), &model_ref.provider_id)?;
    super::validate_provider(&provider)?;
    let model = provider
        .models
        .get(&model_ref.model_id)
        .ok_or_else(|| AppError::not_found("model not found"))?;
    publish(path, snapshot, &document, model.into())
}

fn publish_create<T>(
    path: &Path,
    snapshot: Option<Snapshot>,
    document: &JsoncDoc,
    summary: T,
) -> Result<Editor<T>, AppError> {
    if let Some(snapshot) = snapshot {
        return publish(path, snapshot, document, summary);
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| AppError::validation("invalid source filename"))?;
    let directory = crate::resource_file::Directory::ensure(parent)?;
    directory.create_file_checked(name, document.content(), || Ok(()))?;
    let committed = source(path)
        .and_then(|current| {
            if current.path != directory.resolved.join(name)
                || current.content != document.content()
            {
                return Err(AppError::configuration(
                    "configuration source changed during save",
                ));
            }
            current.validate()?;
            Ok(current)
        })
        .map_err(|error| error.with_outcome(crate::error::MutationDisposition::Applied))?;
    Ok(Editor {
        summary,
        revision: committed.revision(),
    })
}

pub fn update_provider(
    path: &Path,
    id: &str,
    expected_revision: &str,
    fields: ProviderFields,
) -> Result<Editor<ProviderSummary>, AppError> {
    super::validate_id(id, super::IdKind::Provider)?;
    let snapshot = source(path)?;
    check_revision(&snapshot, expected_revision)?;
    let mut document = JsoncDoc::parse(&snapshot.content)?;
    super::provider_from_root_value(document.raw(), id)?;
    let base = ["providers", id];
    patch(
        &mut document,
        &[base[0], base[1], "package"],
        fields.package,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], "headers"],
        fields.headers,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], "settings", "apiKey"],
        fields.api_key,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], "settings", "baseURL"],
        fields.base_url,
    )?;
    let provider = super::provider_from_root_value(document.raw(), id)?;
    super::validate_provider(&provider)?;
    publish(path, snapshot, &document, (&provider).into())
}

fn check_revision(snapshot: &Snapshot, expected: &str) -> Result<(), AppError> {
    if expected != snapshot.revision() {
        return Err(AppError::configuration(
            "configuration source changed; reload the editor",
        ));
    }
    Ok(())
}

pub fn update_model(
    path: &Path,
    model_ref: &super::ModelRef,
    expected_revision: &str,
    fields: ModelFields,
) -> Result<Editor<ModelSummary>, AppError> {
    super::ModelRef::new(&model_ref.provider_id, &model_ref.model_id)?;
    let snapshot = source(path)?;
    check_revision(&snapshot, expected_revision)?;
    let mut document = JsoncDoc::parse(&snapshot.content)?;
    super::ensure_custom_provider_in_doc(document.raw(), &model_ref.provider_id)?;
    super::ensure_model_exists(document.raw(), model_ref)?;
    let base = [
        "providers",
        model_ref.provider_id.as_str(),
        "models",
        model_ref.model_id.as_str(),
    ];
    let name_changed = !matches!(&fields.name, FieldOp::Preserve);
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "name"],
        fields.name,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "family"],
        fields.family,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "disabled"],
        fields.disabled,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "capabilities"],
        fields.capabilities,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "cost"],
        fields.cost,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "limit"],
        fields.limit,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "settings"],
        fields.settings,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "headers"],
        fields.headers,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "variants"],
        fields.variants,
    )?;
    // name always equals the JSON key; normalize when the caller touched it.
    if name_changed {
        document.patch(
            &[base[0], base[1], base[2], base[3], "name"],
            Some(Value::String(model_ref.model_id.clone())),
        )?;
    }
    let provider = super::provider_from_root_value(document.raw(), &model_ref.provider_id)?;
    super::validate_provider(&provider)?;
    let model = provider
        .models
        .get(&model_ref.model_id)
        .ok_or_else(|| AppError::not_found("model not found"))?;
    publish(path, snapshot, &document, model.into())
}

/// Editor-level rename: moves the model key and force-syncs `name` in opencode.jsonc
/// after applying the same field patch used by ordinary update. Reference migration
/// (groups, agents, slim, OMO) lives in the use case layer — keep it out of here.
pub fn rename_model(
    path: &Path,
    model_ref: &super::ModelRef,
    new_model_id: &str,
    expected_revision: &str,
    fields: ModelFields,
) -> Result<Editor<ModelSummary>, AppError> {
    let (snapshot, document, summary) =
        stage_rename_model(path, model_ref, new_model_id, expected_revision, fields)?;
    publish(path, snapshot, &document, summary)
}

/// Stage a rename without writing: validates, builds the patched document, and returns the
/// snapshot and document so the caller can batch this write with others via replace_checked.
/// The returned snapshot must be published before anything else writes to `path`.
pub fn stage_rename_model(
    path: &Path,
    model_ref: &super::ModelRef,
    new_model_id: &str,
    expected_revision: &str,
    fields: ModelFields,
) -> Result<(Snapshot, JsoncDoc, ModelSummary), AppError> {
    super::ModelRef::new(&model_ref.provider_id, new_model_id)?;
    let snapshot = source(path)?;
    check_revision(&snapshot, expected_revision)?;
    let mut document = JsoncDoc::parse(&snapshot.content)?;
    super::ensure_custom_provider_in_doc(document.raw(), &model_ref.provider_id)?;
    super::ensure_model_exists(document.raw(), model_ref)?;

    // Reject collision on the new ID.
    if new_model_id != model_ref.model_id {
        let provider = super::provider_from_root_value(document.raw(), &model_ref.provider_id)?;
        if provider.models.contains_key(new_model_id) {
            return Err(AppError::validation("model already exists"));
        }
    }

    // Apply field patches under the OLD key (name is handled below).
    let base = [
        "providers",
        model_ref.provider_id.as_str(),
        "models",
        model_ref.model_id.as_str(),
    ];
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "family"],
        fields.family,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "disabled"],
        fields.disabled,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "capabilities"],
        fields.capabilities,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "cost"],
        fields.cost,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "limit"],
        fields.limit,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "settings"],
        fields.settings,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "headers"],
        fields.headers,
    )?;
    patch(
        &mut document,
        &[base[0], base[1], base[2], base[3], "variants"],
        fields.variants,
    )?;
    // name always tracks the JSON key; set it to new_model_id unconditionally.
    document.patch(
        &[base[0], base[1], base[2], base[3], "name"],
        Some(Value::String(new_model_id.to_owned())),
    )?;

    // Move the patched object from old key to new key.
    if new_model_id != model_ref.model_id {
        let old_path = super::model_path_vec(model_ref);
        let patched_value = document
            .raw()
            .get("providers")
            .and_then(Value::as_object)
            .and_then(|p| p.get(&model_ref.provider_id))
            .and_then(Value::as_object)
            .and_then(|p| p.get("models"))
            .and_then(Value::as_object)
            .and_then(|m| m.get(&model_ref.model_id))
            .ok_or_else(|| AppError::not_found("model not found"))?
            .clone();
        let new_ref = super::ModelRef::new(&model_ref.provider_id, new_model_id)?;
        let new_path = super::model_path_vec(&new_ref);
        let new_path_refs: Vec<&str> = new_path.iter().map(String::as_str).collect();
        document.patch(&new_path_refs, Some(patched_value))?;
        let old_path_refs: Vec<&str> = old_path.iter().map(String::as_str).collect();
        document.patch(&old_path_refs, None)?;
    }

    let provider = super::provider_from_root_value(document.raw(), &model_ref.provider_id)?;
    super::validate_provider(&provider)?;
    let summary: ModelSummary = provider
        .models
        .get(new_model_id)
        .ok_or_else(|| AppError::not_found("model not found after rename"))?
        .into();
    Ok((snapshot, document, summary))
}

fn publish<T>(
    path: &Path,
    snapshot: Snapshot,
    document: &JsoncDoc,
    summary: T,
) -> Result<Editor<T>, AppError> {
    publish_with(path, snapshot, document, summary, || {})
}

fn publish_with<T>(
    path: &Path,
    snapshot: Snapshot,
    document: &JsoncDoc,
    summary: T,
    after_publish: impl FnOnce(),
) -> Result<Editor<T>, AppError> {
    if document.content() == snapshot.content {
        snapshot.validate()?;
        return Ok(Editor {
            summary,
            revision: snapshot.revision(),
        });
    }
    let expected_path = snapshot.path.clone();
    crate::resource_file::replace_checked(
        &[(snapshot, document.content().to_owned())],
        |_| Ok(()),
    )?;
    after_publish();
    let committed = source(path)
        .and_then(|current| {
            if current.path != expected_path || current.content != document.content() {
                return Err(AppError::configuration(
                    "configuration source changed during save",
                ));
            }
            current.validate()?;
            Ok(current)
        })
        .map_err(|error| error.with_outcome(crate::error::MutationDisposition::Applied))?;
    Ok(Editor {
        summary,
        revision: committed.revision(),
    })
}

/// Re-read the committed opencode.jsonc after a rename and return the model's
/// current revision. Called by the use case after the batch commit; errors are
/// marked `Applied` because the rename already succeeded on disk.
pub fn source_after_rename(path: &Path, new_model_id: &str) -> Result<String, AppError> {
    let snapshot = source(path)?;
    snapshot.validate()?;
    let document = JsoncDoc::parse(&snapshot.content)?;
    // Model must exist under the new key; use a temporary ModelRef-less lookup.
    let root = document.raw();
    let provider_ids: Vec<String> = root
        .get("providers")
        .and_then(Value::as_object)
        .map(|providers| providers.keys().cloned().collect())
        .unwrap_or_default();
    for provider_id in provider_ids {
        let new_ref = match super::ModelRef::new(&provider_id, new_model_id) {
            Ok(new_ref) => new_ref,
            Err(_) => continue,
        };
        if root
            .get("providers")
            .and_then(Value::as_object)
            .and_then(|p| p.get(&provider_id))
            .and_then(Value::as_object)
            .and_then(|p| p.get("models"))
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(&new_ref.model_id))
        {
            let _ = new_ref;
            return Ok(snapshot.revision());
        }
    }
    Err(AppError::not_found("model not found after rename"))
}

fn patch<T: Serialize>(
    document: &mut JsoncDoc,
    path: &[&str],
    operation: FieldOp<T>,
) -> Result<(), AppError> {
    match operation {
        FieldOp::Preserve => Ok(()),
        FieldOp::Clear => document.patch(path, None),
        FieldOp::Replace { value } => {
            let value = serde_json::to_value(value)
                .map_err(|_| AppError::validation("invalid field replacement"))?;
            if contains_mask_placeholder(&value) {
                return Err(AppError::validation("masked placeholders cannot be saved"));
            }
            document.patch(path, Some(value))
        }
    }
}

fn contains_mask_placeholder(value: &Value) -> bool {
    match value {
        Value::String(value) => matches!(value.as_str(), "********" | "••••••••"),
        Value::Array(values) => values.iter().any(contains_mask_placeholder),
        Value::Object(values) => values.values().any(contains_mask_placeholder),
        _ => false,
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldOp<T> {
    #[default]
    Preserve,
    Replace {
        value: T,
    },
    Clear,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSummary {
    pub name: String,
    pub package: Option<String>,
    pub has_package: bool,
    pub has_api_key: bool,
    pub has_base_url: bool,
    pub has_headers: bool,
    pub models: BTreeMap<String, ModelSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelSummary {
    pub id: String,
    pub name: Option<String>,
    pub family: Option<String>,
    pub disabled: Option<bool>,
    pub capabilities: Option<ModelCapabilities>,
    pub cost: Option<ModelCost>,
    pub limit: Option<ModelLimit>,
    pub has_settings: bool,
    pub has_headers: bool,
    pub has_variants: bool,
    pub variants: Vec<VariantSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VariantSummary {
    pub id: String,
}

impl From<&ProviderDef> for ProviderSummary {
    fn from(provider: &ProviderDef) -> Self {
        Self {
            name: provider.name.clone(),
            package: None,
            has_package: provider.package.is_some(),
            has_api_key: provider
                .settings
                .as_ref()
                .is_some_and(|settings| settings.api_key.is_some()),
            has_base_url: provider
                .settings
                .as_ref()
                .is_some_and(|settings| settings.base_url.is_some()),
            has_headers: provider.headers.is_some(),
            models: provider
                .models
                .iter()
                .map(|(id, model)| (id.clone(), model.into()))
                .collect(),
        }
    }
}

impl From<&ModelDef> for ModelSummary {
    fn from(model: &ModelDef) -> Self {
        Self {
            id: model.id.clone(),
            name: model.name.clone(),
            family: model.family.clone(),
            disabled: model.disabled,
            capabilities: model.capabilities.clone(),
            cost: model.cost.clone(),
            limit: model.limit.clone(),
            has_settings: model.settings.is_some(),
            has_headers: model.headers.is_some(),
            has_variants: model.variants.is_some(),
            variants: model
                .variants
                .iter()
                .flatten()
                .map(|variant| VariantSummary {
                    id: variant.id.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderFields {
    #[serde(default)]
    pub package: FieldOp<String>,
    #[serde(default)]
    pub api_key: FieldOp<String>,
    #[serde(default)]
    pub base_url: FieldOp<String>,
    #[serde(default)]
    pub headers: FieldOp<BTreeMap<String, String>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct ModelFields {
    #[serde(default)]
    pub name: FieldOp<String>,
    #[serde(default)]
    pub family: FieldOp<String>,
    #[serde(default)]
    pub disabled: FieldOp<bool>,
    #[serde(default)]
    pub capabilities: FieldOp<ModelCapabilities>,
    #[serde(default)]
    pub cost: FieldOp<ModelCost>,
    #[serde(default)]
    pub limit: FieldOp<ModelLimit>,
    #[serde(default)]
    pub settings: FieldOp<BTreeMap<String, Value>>,
    #[serde(default)]
    pub headers: FieldOp<BTreeMap<String, String>>,
    #[serde(default)]
    pub variants: FieldOp<Vec<ModelVariant>>,
}

#[cfg(test)]
mod tests;
