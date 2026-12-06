pub mod dto;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[cfg(test)]
use crate::agent_sources::collect_markdown_files;
pub use crate::agent_sources::{
    collect_markdown_files_in_roots, model_references, AgentStorage, InlineAgentSource,
    MarkdownAgentSource,
};
use crate::agent_sources::{
    inline_agents, scan_inline, scan_inline_for_id, scan_markdown, scan_markdown_for_id,
};
use crate::agents_md::MarkdownAgentDocument;
use crate::document::{JsoncDoc, OPENCODE_SCHEMA};
use crate::error::{AppError, ErrorCode};
use crate::providers::ModelRef;
use crate::resource_file::{self, Directory, Snapshot};

const AGENT_CATALOG_JSON: &str = include_str!("../../../../shared/agents.catalog.json");

#[derive(Deserialize)]
struct AgentCatalogEntry {
    id: String,
}

#[derive(Deserialize)]
struct AgentCatalog {
    agents: Vec<AgentCatalogEntry>,
}

fn built_in_agent_ids() -> &'static BTreeSet<String> {
    static IDS: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    IDS.get_or_init(|| {
        let catalog: AgentCatalog = serde_json::from_str(AGENT_CATALOG_JSON)
            .expect("shared agents.catalog.json must be valid JSON");
        catalog.agents.into_iter().map(|entry| entry.id).collect()
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentSource {
    Inline,
    Markdown,
    Both,
}

// Agent reference value types live in the leaf `model_ref` module to break import cycles.
pub use crate::model_ref::{AgentReference, AgentReferenceIndex, AgentReferenceKind};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFieldOverride {
    pub field: String,
    pub inline: Value,
    pub markdown: Value,
    pub effective: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDefinition {
    pub id: String,
    pub source: AgentSource,
    pub inline: Option<InlineAgentSource>,
    pub inline_sources: Vec<InlineAgentSource>,
    pub markdown: Vec<MarkdownAgentSource>,
    pub effective: Value,
    pub overrides: Vec<AgentFieldOverride>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMutation {
    #[serde(default)]
    pub fields: Map<String, Value>,
    pub prompt: Option<String>,
    #[serde(default)]
    pub clear_fields: Vec<String>,
    // Bind updates to the resolved target shown with the draft, not a retargetable alias.
    pub expected_path: Option<PathBuf>,
    pub expected_content: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCreate {
    pub id: String,
    pub storage: AgentStorage,
    #[serde(default)]
    pub fields: Map<String, Value>,
    pub prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDeleteResult {
    pub id: String,
    pub deleted_storage: AgentStorage,
    pub replacement: Option<AgentDefinition>,
    pub another_source_takes_over: bool,
}

fn invalid(detail: impl Into<String>) -> AppError {
    AppError::validation(detail)
}

fn not_found(id: &str) -> AppError {
    AppError::not_found(format!("agent '{id}' was not found"))
}

/// Lists every agent definition merged from inline (OpenCode config) and Markdown sources.
pub fn list(paths: &crate::paths::ConfigPaths) -> Result<Vec<AgentDefinition>, AppError> {
    paths.validate_resource_root()?;
    let inline = scan_inline(paths)?;
    let markdown = scan_markdown(paths)?;
    let ids = inline
        .keys()
        .chain(markdown.keys())
        .cloned()
        .collect::<BTreeSet<_>>();

    ids.into_iter()
        .map(|id| definition_from_sources(&id, inline.get(&id), markdown.get(&id)))
        .collect()
}

pub fn get(paths: &crate::paths::ConfigPaths, id: &str) -> Result<AgentDefinition, AppError> {
    validate_agent_id(id)?;
    list(paths)?
        .into_iter()
        .find(|definition| definition.id == id)
        .ok_or_else(|| not_found(id))
}

fn read_single(paths: &crate::paths::ConfigPaths, id: &str) -> Result<AgentDefinition, AppError> {
    paths.validate_resource_root()?;
    let inline = scan_inline_for_id(paths, id)?;
    let markdown = scan_markdown_for_id(paths, id)?;
    if inline.is_empty() && markdown.is_empty() {
        return Err(not_found(id));
    }
    definition_from_sources(
        id,
        if inline.is_empty() {
            None
        } else {
            Some(&inline)
        },
        if markdown.is_empty() {
            None
        } else {
            Some(&markdown)
        },
    )
}

pub fn create(
    paths: &crate::paths::ConfigPaths,
    request: AgentCreate,
) -> Result<AgentDefinition, AppError> {
    paths.ensure_global_write()?;
    create_inner(paths, request, |_| {})
}

fn create_inner(
    paths: &crate::paths::ConfigPaths,
    request: AgentCreate,
    mut before_publish: impl FnMut(&Path),
) -> Result<AgentDefinition, AppError> {
    validate_agent_id(&request.id)?;
    validate_model(&request.fields)?;
    let (fields, prompt, _) = normalize_mutation(request.fields, request.prompt, Vec::new())?;

    match request.storage {
        AgentStorage::Inline => {
            create_inline(paths, &request.id, fields, prompt, &mut before_publish)?
        }
        AgentStorage::GlobalMarkdown => {
            let path = markdown_path(paths, request.storage, &request.id, false)?;
            if path.exists() {
                return Err(invalid(format!(
                    "agent '{}' already exists at {}",
                    request.id,
                    path.display()
                )));
            }

            let mut document = MarkdownAgentDocument::empty();
            document.apply_fields(&fields, prompt)?;
            let filename = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| invalid("Markdown agent filename must be valid UTF-8"))?;
            let parent = Directory::ensure(
                path.parent()
                    .ok_or_else(|| invalid("Markdown agent path must have a parent"))?,
            )?;
            parent.create_file_checked(filename, &document.serialize(), || {
                before_publish(&path);
                if markdown_path(paths, request.storage, &request.id, false)? != path {
                    return Err(agent_changed());
                }
                resource_file::absent(&path)
            })?;
        }
    }
    read_single(paths, &request.id)
        .map_err(|error| error.with_outcome(crate::error::MutationDisposition::Applied))
}

pub fn update(
    paths: &crate::paths::ConfigPaths,
    id: &str,
    storage: AgentStorage,
    mutation: AgentMutation,
) -> Result<AgentDefinition, AppError> {
    paths.ensure_global_write()?;
    update_inner(paths, id, storage, mutation, |_| {})
}

fn update_inner(
    paths: &crate::paths::ConfigPaths,
    id: &str,
    storage: AgentStorage,
    mutation: AgentMutation,
    mut before_replace: impl FnMut(&Path),
) -> Result<AgentDefinition, AppError> {
    validate_agent_id(id)?;
    validate_model(&mutation.fields)?;
    let expected_path = mutation.expected_path.as_deref().ok_or_else(|| {
        invalid("agent update requires an expected source path and content; reload before saving")
    })?;
    let expected_content = mutation.expected_content.as_deref().ok_or_else(|| {
        invalid("agent update requires an expected source path and content; reload before saving")
    })?;
    let (fields, prompt, clear_fields) =
        normalize_mutation(mutation.fields, mutation.prompt, mutation.clear_fields)?;

    match storage {
        AgentStorage::Inline => {
            let path = paths.opencode_file();
            let (snapshot, mut document) = read_inline(&path)?;
            let existing = inline_agents(document.raw())?
                .get(id)
                .ok_or_else(|| not_found(id))?;
            validate_expected(
                snapshot.as_ref().ok_or_else(|| not_found(id))?,
                &existing.to_string(),
                expected_path,
                expected_content,
            )?;
            update_inline(&mut document, id, fields, prompt, clear_fields)?;
            persist_inline(&path, snapshot, &document, &mut before_replace)?;
        }
        AgentStorage::GlobalMarkdown => {
            let path = markdown_path(paths, storage, id, false)?;
            let snapshot = Snapshot::read(&path)?.ok_or_else(|| not_found(id))?;
            validate_expected(
                &snapshot,
                &snapshot.content,
                expected_path,
                expected_content,
            )?;
            let mut document = MarkdownAgentDocument::parse(&snapshot.content)?;
            document.apply_fields(&fields, prompt)?;
            document.remove_fields(&clear_fields);
            if clear_fields.iter().any(|field| field == "prompt") {
                document.clear_prompt();
            }
            resource_file::replace(&[(snapshot, document.serialize())], |resolved| {
                before_replace(resolved);
                if markdown_path(paths, storage, id, false)? != path {
                    return Err(agent_changed());
                }

                Ok(())
            })?;
        }
    }
    read_single(paths, id)
        .map_err(|error| error.with_outcome(crate::error::MutationDisposition::Applied))
}

fn agent_changed() -> AppError {
    AppError::configuration("Agent source changed; reload before saving")
        .with_outcome(crate::error::MutationDisposition::NotDispatched)
}

fn validate_expected(
    snapshot: &Snapshot,
    content: &str,
    expected_path: &Path,
    expected_content: &str,
) -> Result<(), AppError> {
    if snapshot.path != expected_path || content != expected_content {
        return Err(agent_changed());
    }

    Ok(())
}

pub fn delete_guarded(
    paths: &crate::paths::ConfigPaths,
    id: &str,
    storage: Option<AgentStorage>,
) -> Result<AgentDeleteResult, AppError> {
    let _write = crate::models::config_write_lock();
    paths.ensure_global_write()?;
    let storage = match storage {
        Some(storage) => storage,
        None => {
            let current = get(paths, id)?;
            match current.source {
                AgentSource::Inline => AgentStorage::Inline,
                AgentSource::Both => {
                    return Err(invalid(
                        "agent has multiple sources; provide an explicit storage target",
                    ));
                }
                AgentSource::Markdown => {
                    let mut storages = current.markdown.iter().map(|source| source.storage);
                    let first = storages.next().ok_or_else(|| {
                        invalid("agent has multiple sources; provide an explicit storage target")
                    })?;
                    if storages.all(|candidate| candidate == first) {
                        first
                    } else {
                        return Err(invalid(
                            "agent has multiple sources; provide an explicit storage target",
                        ));
                    }
                }
            }
        }
    };
    let references = collect_agent_references(paths)?;
    delete(paths, id, storage, &references)
}

pub fn delete(
    paths: &crate::paths::ConfigPaths,
    id: &str,
    storage: AgentStorage,
    references: &AgentReferenceIndex,
) -> Result<AgentDeleteResult, AppError> {
    paths.ensure_global_write()?;
    validate_agent_id(id)?;
    if built_in_agent_ids().contains(id) {
        return Err(AppError::references(
            format!(
                "built-in agent '{id}' cannot be physically deleted; use an overlay or disable it"
            ),
            "built-in agents are protected",
        ));
    }

    if let Some(agent_references) = references.get(id) {
        if !agent_references.is_empty() {
            let locations = agent_references
                .iter()
                .map(|reference| format!("{:?} at {}", reference.kind, reference.owner))
                .collect::<Vec<_>>()
                .join(", ");

            return Err(AppError::references(
                format!("agent '{id}' is still referenced"),
                locations,
            ));
        }
    }

    match storage {
        AgentStorage::Inline => delete_inline(paths, id)?,
        AgentStorage::GlobalMarkdown => {
            let path = markdown_path(paths, storage, id, true)?;
            let snapshot = Snapshot::read(&path)?.ok_or_else(|| not_found(id))?;
            let parent = Directory::ensure(
                path.parent()
                    .ok_or_else(|| invalid("Markdown agent path must have a parent"))?,
            )?;
            snapshot.validate()?;
            parent.validate()?;
            let resolved = parent.resolved.join(
                path.file_name()
                    .ok_or_else(|| invalid("Markdown agent path must have a filename"))?,
            );
            fs::remove_file(&resolved).map_err(|error| AppError::io("remove", &path, error))?;
        }
    }

    let replacement = match get(paths, id) {
        Ok(definition) => Some(definition),
        Err(error) if error.code == ErrorCode::NotFound => None,
        Err(error) => return Err(error.with_outcome(crate::error::MutationDisposition::Applied)),
    };
    Ok(AgentDeleteResult {
        id: id.to_owned(),
        deleted_storage: storage,
        another_source_takes_over: replacement.is_some(),
        replacement,
    })
}

fn create_inline(
    paths: &crate::paths::ConfigPaths,
    id: &str,
    fields: Map<String, Value>,
    prompt: Option<String>,
    before_publish: impl FnMut(&Path),
) -> Result<(), AppError> {
    let opencode_file = paths.opencode_file();
    let (snapshot, mut document) = read_inline(&opencode_file)?;
    let agents = inline_agents(document.raw())?;
    if agents.contains_key(id) {
        return Err(invalid(format!("inline agent '{id}' already exists")));
    }

    let mut value = fields;
    if let Some(prompt) = prompt {
        value.insert("system".to_owned(), Value::String(prompt));
    }
    document.patch(&["agents", id], Some(Value::Object(value)))?;
    persist_inline(&opencode_file, snapshot, &document, before_publish)
}

fn update_inline(
    document: &mut JsoncDoc,
    id: &str,
    fields: Map<String, Value>,
    prompt: Option<String>,
    clear_fields: Vec<String>,
) -> Result<(), AppError> {
    let agents = inline_agents(document.raw())?;
    let existing = agents.get(id).ok_or_else(|| not_found(id))?;
    if !existing.is_object() {
        return Err(invalid(format!("inline agent '{id}' must be an object")));
    }

    let mut values = fields;
    let prompt_is_set = prompt.is_some();
    if let Some(prompt) = prompt {
        values.insert("system".to_owned(), Value::String(prompt));
    }

    for (key, value) in values {
        document.patch(&["agents", id, &key], Some(value))?;
    }

    for key in clear_fields {
        // The V2 inline prompt field is `system`; `prompt` is the DTO-level name.
        let key = if key == "prompt" {
            "system"
        } else {
            key.as_str()
        };
        if key == "system" && prompt_is_set {
            continue;
        }
        document.patch(&["agents", id, key], None)?;
    }

    Ok(())
}

fn delete_inline(paths: &crate::paths::ConfigPaths, id: &str) -> Result<(), AppError> {
    let opencode_file = paths.opencode_file();
    let (snapshot, mut document) = read_inline(&opencode_file)?;
    if !inline_agents(document.raw())?.contains_key(id) {
        return Err(not_found(id));
    }
    document.patch(&["agents", id], None)?;
    persist_inline(&opencode_file, snapshot, &document, |_| {})
}

fn read_inline(path: &Path) -> Result<(Option<Snapshot>, JsoncDoc), AppError> {
    if path.file_name().and_then(|name| name.to_str()).is_none() {
        return Err(invalid("invalid config filename"));
    }
    let snapshot = Snapshot::read(path)?;
    let document = match &snapshot {
        Some(snapshot) => JsoncDoc::parse(&snapshot.content)?,
        None => JsoncDoc::bootstrap(OPENCODE_SCHEMA),
    };

    Ok((snapshot, document))
}

fn persist_inline(
    path: &Path,
    snapshot: Option<Snapshot>,
    document: &JsoncDoc,
    mut before_publish: impl FnMut(&Path),
) -> Result<(), AppError> {
    if let Some(snapshot) = snapshot {
        resource_file::replace(&[(snapshot, document.content().to_owned())], |resolved| {
            before_publish(resolved);

            Ok(())
        })
    } else {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("invalid config filename"))?;
        let parent = Directory::ensure(
            path.parent()
                .ok_or_else(|| invalid("config path must have a parent"))?,
        )?;
        parent.create_file_checked(name, document.content(), || {
            before_publish(path);
            resource_file::absent(path)
        })
    }
}

fn markdown_path(
    paths: &crate::paths::ConfigPaths,
    storage: AgentStorage,
    id: &str,
    for_deletion: bool,
) -> Result<PathBuf, AppError> {
    let root = match storage {
        AgentStorage::Inline => {
            return Err(invalid("inline storage does not have a Markdown path"))
        }
        AgentStorage::GlobalMarkdown => paths.global_agents_dir(),
    };
    let mut targets = BTreeMap::new();
    let mut logical_paths = BTreeSet::new();
    for root in paths.agent_dirs() {
        let path = root.join(id).with_extension("md");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(AppError::io("read", &path, error)),
            Ok(_) => {}
        }

        let canonical =
            fs::canonicalize(&path).map_err(|error| AppError::io("resolve", &path, error))?;
        logical_paths.insert(path.clone());
        targets.insert(canonical, path);
    }

    if targets.len() > 1 || (for_deletion && logical_paths.len() > 1) {
        return Err(invalid(format!(
            "agent '{id}' has multiple Markdown paths; resolve ambiguous aliases before editing"
        )));
    }

    Ok(targets
        .into_values()
        .next()
        .unwrap_or_else(|| root.join(id).with_extension("md")))
}

fn definition_from_sources(
    id: &str,
    inline: Option<&Vec<InlineAgentSource>>,
    markdown: Option<&Vec<MarkdownAgentSource>>,
) -> Result<AgentDefinition, AppError> {
    let inline_sources = inline.cloned().unwrap_or_default();
    let mut inline = None;
    for source in &inline_sources {
        if !source.raw.is_object() {
            return Err(invalid(format!("inline agent '{id}' must be an object")));
        }

        let aggregate = inline.get_or_insert_with(|| InlineAgentSource {
            path: source.path.clone(),
            resolved_path: source.resolved_path.clone(),
            raw: Value::Object(Map::new()),
        });
        deep_merge(&mut aggregate.raw, source.raw.clone());
        aggregate.path = source.path.clone();
        aggregate.resolved_path = source.resolved_path.clone();
    }

    let markdown = markdown.cloned().unwrap_or_default();
    let source = match (inline.is_some(), markdown.is_empty()) {
        (true, true) => AgentSource::Inline,
        (false, false) => AgentSource::Markdown,
        (true, false) => AgentSource::Both,
        (false, true) => return Err(not_found(id)),
    };
    let mut effective = inline
        .as_ref()
        .map(|source| source.raw.clone())
        .unwrap_or_else(|| Value::Object(Map::new()));
    if !effective.is_object() {
        return Err(invalid(format!("inline agent '{id}' must be an object")));
    }

    let mut overrides = Vec::new();
    for markdown_source in &markdown {
        let fields = markdown_effective_fields(markdown_source);
        if let (Some(inline), Value::Object(markdown)) = (inline.as_ref(), &fields) {
            let inline = inline
                .raw
                .as_object()
                .ok_or_else(|| invalid(format!("inline agent '{id}' must be an object")))?;

            for (field, markdown_value) in markdown {
                if let Some(inline_value) = inline.get(field) {
                    overrides.push(AgentFieldOverride {
                        field: field.clone(),
                        inline: inline_value.clone(),
                        markdown: markdown_value.clone(),
                        effective: markdown_value.clone(),
                    });
                }
            }
        }
        deep_merge(&mut effective, fields);
    }
    Ok(AgentDefinition {
        id: id.to_owned(),
        source,
        inline,
        inline_sources,
        markdown,
        effective,
        overrides,
    })
}

fn markdown_effective_fields(source: &MarkdownAgentSource) -> Value {
    let mut fields = source.frontmatter.clone();
    // The V2 system prompt of a Markdown agent lives in the body.
    fields.insert("system".to_owned(), Value::String(source.prompt.clone()));
    Value::Object(fields)
}

fn deep_merge(destination: &mut Value, overlay: Value) {
    match (destination, overlay) {
        (Value::Object(destination), Value::Object(overlay)) => {
            for (key, value) in overlay {
                match destination.get_mut(&key) {
                    Some(existing) => deep_merge(existing, value),
                    None => {
                        destination.insert(key, value);
                    }
                }
            }
        }
        (destination, overlay) => *destination = overlay,
    }
}

fn validate_agent_id(id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.starts_with('/')
        || id.ends_with('/')
        || id.contains('\\')
        || id.split('/').any(|segment| {
            segment.is_empty()
                || matches!(segment, "." | "..")
                || !segment.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                })
        })
    {
        return Err(invalid(format!("invalid agent id '{id}'")));
    }

    Ok(())
}

fn validate_model(fields: &Map<String, Value>) -> Result<(), AppError> {
    let Some(model) = fields.get("model") else {
        return Ok(());
    };
    let valid = model.as_str().is_some_and(|model| {
        // V2 selectors: provider/model with an optional #variant suffix.
        let base = model.split('#').next().unwrap_or("");
        let variant = model.split('#').nth(1);
        let variant_ok = variant.is_none() || variant.is_some_and(|value| !value.is_empty());
        variant_ok && model.matches('#').count() <= 1 && ModelRef::parse(base).is_ok()
    });
    if valid {
        Ok(())
    } else {
        Err(invalid(
            "agent model must be empty or a complete provider/model reference",
        ))
    }
}

type NormalizedMutation = (Map<String, Value>, Option<String>, Vec<String>);

fn normalize_mutation(
    mut fields: Map<String, Value>,
    prompt: Option<String>,
    clear_fields: Vec<String>,
) -> Result<NormalizedMutation, AppError> {
    let frontmatter_prompt = fields.remove("prompt");
    let prompt = match (prompt, frontmatter_prompt) {
        (Some(prompt), _) => Some(prompt),
        (None, Some(Value::String(prompt))) => Some(prompt),
        (None, Some(_)) => {
            return Err(invalid("agent prompt must be a string"));
        }
        (None, None) => None,
    };
    let clear_fields = clear_fields
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if let Some(field) = clear_fields.iter().find(|field| field.trim().is_empty()) {
        return Err(invalid(format!(
            "agent field to clear must not be empty: '{field}'"
        )));
    }

    if let Some(field) = clear_fields
        .iter()
        .find(|field| fields.contains_key(*field))
    {
        return Err(invalid(format!(
            "agent field '{field}' cannot be set and cleared together"
        )));
    }

    Ok((fields, prompt, clear_fields))
}

#[cfg(all(test, unix))]
mod safety_tests;

#[cfg(all(test, unix))]
mod guarded_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn markdown_create_handles_non_utf8_parent_directories() {
        use std::os::unix::ffi::OsStringExt;

        let temporary = tempfile::tempdir().unwrap();
        let home = temporary
            .path()
            .join(std::ffi::OsString::from_vec(b"home-\xff".to_vec()));
        let paths = crate::paths::ConfigPaths::for_home(&home);
        let agent = create(
            &paths,
            AgentCreate {
                id: "helper".to_owned(),
                storage: AgentStorage::GlobalMarkdown,
                fields: Map::new(),
                prompt: Some("body".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(agent.id, "helper");
        assert!(
            fs::read_to_string(paths.global_agents_dir().join("helper.md"))
                .unwrap()
                .ends_with("body")
        );
    }

    #[test]
    fn inline_update_without_source_returns_not_found() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::ConfigPaths::for_home(home.path());
        let error = update(
            &paths,
            "missing",
            AgentStorage::Inline,
            AgentMutation {
                expected_path: Some(paths.opencode_file()),
                expected_content: Some("{}".to_owned()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert!(!paths.opencode_file().exists());
    }

    #[test]
    fn validate_model_accepts_valid_selectors() {
        let cases = [
            "openrouter/anthropic/claude",
            "openrouter/anthropic/claude#high",
            "openai/gpt-4o",
            "openai/gpt-4o#fast",
        ];

        for model in cases {
            let mut fields = Map::new();
            fields.insert("model".to_owned(), Value::String(model.to_owned()));
            assert!(
                validate_model(&fields).is_ok(),
                "expected '{model}' to be valid"
            );
        }
    }

    #[test]
    fn validate_model_rejects_invalid_selectors() {
        let cases = [
            "openrouter/anthropic/claude#",
            "openrouter/anthropic/claude#high#low",
            "no_provider",
            "provider with space/model",
            "provider/model with space",
            "",
        ];

        for model in cases {
            let mut fields = Map::new();
            fields.insert("model".to_owned(), Value::String(model.to_owned()));
            assert!(
                validate_model(&fields).is_err(),
                "expected '{model}' to be invalid"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn collect_markdown_files_handles_directory_cycles() {
        let temp_dir =
            std::env::temp_dir().join(format!("opencode-mom-dir-cycle-{}", uuid::Uuid::new_v4()));
        let sub = temp_dir.join("sub");
        fs::create_dir_all(&sub).unwrap();
        std::os::unix::fs::symlink(&temp_dir, sub.join("loop")).unwrap();
        fs::write(sub.join("test.md"), "---\nmodel: openai/gpt-4o\n---\nbody").unwrap();

        let mut files = Vec::new();
        let mut visited = BTreeSet::new();
        let result = collect_markdown_files(&temp_dir, &mut files, &mut visited, 0);
        let _ = fs::remove_dir_all(&temp_dir);

        assert!(result.is_ok());
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn create_and_read_single_agent_avoids_cascading_failure_from_broken_markdown() {
        let temp_home =
            std::env::temp_dir().join(format!("opencode-mom-single-read-{}", uuid::Uuid::new_v4()));
        let paths = crate::paths::ConfigPaths::for_home(&temp_home);
        fs::create_dir_all(paths.global_agents_dir()).unwrap();
        fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();

        // Write a broken markdown agent in the agents dir
        fs::write(
            paths.global_agents_dir().join("broken.md"),
            "---\n: invalid yaml frontmatter\n---\nbody",
        )
        .unwrap();

        // list should fail due to broken.md
        assert!(
            list(&paths).is_err(),
            "list should fail due to broken markdown"
        );

        // create a new inline agent should succeed and not cascade into broken.md
        let request = AgentCreate {
            id: "good-agent".to_owned(),
            storage: AgentStorage::Inline,
            fields: serde_json::from_value(serde_json::json!({"model": "openai/gpt-4o"})).unwrap(),
            prompt: Some("hello".to_owned()),
        };
        let created = create(&paths, request);
        let _ = fs::remove_dir_all(&temp_home);

        assert!(
            created.is_ok(),
            "create should succeed despite unrelated broken markdown: {:?}",
            created.err()
        );
        assert_eq!(created.unwrap().id, "good-agent");
    }
}

/// Collects every agent name referenced by groups and the native OpenCode config.
pub fn collect_agent_references(
    paths: &crate::paths::ConfigPaths,
) -> Result<AgentReferenceIndex, AppError> {
    let mut references = AgentReferenceIndex::new();
    for definition in list(paths)? {
        if let Some(inline) = definition.inline {
            scan_permission_references(
                &mut references,
                &inline.raw,
                &format!("agents.{}.inline", definition.id),
            );
        }

        for markdown in definition.markdown {
            scan_permission_references(
                &mut references,
                &Value::Object(markdown.frontmatter),
                &format!("{}:{}", markdown.path.display(), definition.id),
            );
        }
    }

    let config: crate::models::AppConfig = crate::models::load_config(&paths.config_file())?;
    for group in config.groups {
        let owner_prefix = format!("group.{}", group.id);
        add_group_agent_references(
            &mut references,
            &group.open_code_agent_overrides,
            &format!("{owner_prefix}.openCodeAgentOverrides"),
        );
        if let Some(bindings) = &group.slim_agent_overrides {
            add_group_agent_references(
                &mut references,
                bindings,
                &format!("{owner_prefix}.slimAgentOverrides"),
            );
        }

        if let Some(bindings) = &group.omo_agent_overrides {
            add_group_agent_references(
                &mut references,
                bindings,
                &format!("{owner_prefix}.omoAgentOverrides"),
            );
        }
    }

    let document = JsoncDoc::read(&paths.opencode_file(), OPENCODE_SCHEMA)?;
    let opencode = document.raw();
    if let Some(agent) = opencode.get("default_agent").and_then(Value::as_str) {
        add_agent_reference(
            &mut references,
            agent,
            AgentReferenceKind::DefaultAgent,
            "default_agent".to_owned(),
        );
    }

    if let Some(commands) = opencode.get("commands").and_then(Value::as_object) {
        for (name, command) in commands {
            if let Some(agent) = command
                .as_object()
                .and_then(|command| command.get("agent"))
                .and_then(Value::as_str)
            {
                add_agent_reference(
                    &mut references,
                    agent,
                    AgentReferenceKind::Command,
                    format!("commands.{name}.agent"),
                );
            }
        }
    }
    scan_permission_references(&mut references, &Value::Object(document.raw().clone()), "");

    Ok(references)
}

fn add_group_agent_references(
    references: &mut AgentReferenceIndex,
    bindings: &[crate::models::AgentModelBinding],
    owner_prefix: &str,
) {
    for binding in bindings {
        add_agent_reference(
            references,
            &binding.agent_name,
            AgentReferenceKind::Group,
            format!("{owner_prefix}.{}.agentName", binding.agent_name),
        );
    }
}

fn add_agent_reference(
    references: &mut AgentReferenceIndex,
    agent_id: &str,
    kind: AgentReferenceKind,
    owner: String,
) {
    if agent_id.is_empty() {
        return;
    }
    references
        .entry(agent_id.to_owned())
        .or_default()
        .push(AgentReference { kind, owner });
}

/// Walks a config subtree for V2 `permissions` arrays. Each `subagent` rule with a
/// concrete (wildcard-free) resource references that agent ID.
fn scan_permission_references(
    references: &mut AgentReferenceIndex,
    value: &Value,
    owner_prefix: &str,
) {
    let Some(object) = value.as_object() else {
        if let Some(values) = value.as_array() {
            for nested in values {
                scan_permission_references(references, nested, owner_prefix);
            }
        }

        return;
    };
    if let Some(rules) = object.get("permissions").and_then(Value::as_array) {
        for (index, rule) in rules.iter().enumerate() {
            let Some(rule) = rule.as_object() else {
                continue;
            };
            if rule.get("action").and_then(Value::as_str) != Some("subagent") {
                continue;
            }

            let Some(agent) = rule.get("resource").and_then(Value::as_str) else {
                continue;
            };
            if agent.is_empty() || agent.contains(['*', '?']) {
                continue;
            }

            let owner = if owner_prefix.is_empty() {
                format!("permissions[{index}]")
            } else {
                format!("{owner_prefix}.permissions[{index}]")
            };
            add_agent_reference(references, agent, AgentReferenceKind::PermissionTask, owner);
        }
    }

    for (key, nested) in object {
        if owner_prefix.is_empty() && key == "agents" {
            continue;
        }

        let nested_prefix = if owner_prefix.is_empty() {
            key.clone()
        } else {
            format!("{owner_prefix}.{key}")
        };
        scan_permission_references(references, nested, &nested_prefix);
    }
}

#[cfg(test)]
mod agent_reference_tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct TestEnv {
        home: PathBuf,
        paths: crate::paths::ConfigPaths,
    }

    impl TestEnv {
        fn new() -> Self {
            let home = std::env::temp_dir()
                .join(format!("opencode-mom-refs-test-{}", uuid::Uuid::new_v4()));
            let paths = crate::paths::ConfigPaths::for_home(&home);
            fs::create_dir_all(paths.config_file().parent().unwrap()).unwrap();
            fs::create_dir_all(paths.opencode_file().parent().unwrap()).unwrap();
            Self { home, paths }
        }
    }

    impl Drop for TestEnv {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    #[test]
    fn inline_agent_with_subagent_permission_produces_single_reference() {
        let env = TestEnv::new();
        fs::write(env.paths.config_file(), r#"{"groups":[]}"#).unwrap();
        let opencode_content = serde_json::json!({
            "agents": {
                "caller": {
                    "permissions": [
                        {
                            "action": "subagent",
                            "resource": "worker"
                        }
                    ]
                }
            }
        });
        fs::write(env.paths.opencode_file(), opencode_content.to_string()).unwrap();

        let references =
            collect_agent_references(&env.paths).expect("collect agent references succeeds");
        let worker_refs = references
            .get("worker")
            .expect("worker should be referenced");

        assert_eq!(
            worker_refs.len(),
            1,
            "worker should only be referenced once: {worker_refs:?}"
        );
        assert_eq!(worker_refs[0].owner, "agents.caller.inline.permissions[0]");
        assert_eq!(worker_refs[0].kind, AgentReferenceKind::PermissionTask);
    }
}
