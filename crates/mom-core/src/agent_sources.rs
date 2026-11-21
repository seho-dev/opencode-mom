use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::agents_md::MarkdownAgentDocument;
use crate::document::JsoncDoc;
use crate::error::AppError;
use crate::providers::ModelRef;
use crate::resource_file::Snapshot;

fn invalid(detail: impl Into<String>) -> AppError {
    AppError::validation(detail)
}

fn agent_changed() -> AppError {
    AppError::configuration("Agent source changed; reload before saving")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentStorage {
    Inline,
    GlobalMarkdown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineAgentSource {
    pub path: PathBuf,
    pub resolved_path: PathBuf,
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownAgentSource {
    pub storage: AgentStorage,
    pub path: PathBuf,
    pub resolved_path: PathBuf,
    pub raw: String,
    pub frontmatter: Map<String, Value>,
    pub prompt: String,
}

pub fn scan_inline(
    paths: &crate::paths::ConfigPaths,
) -> Result<BTreeMap<String, Vec<InlineAgentSource>>, AppError> {
    let mut sources = BTreeMap::<String, Vec<InlineAgentSource>>::new();
    for path in paths.agent_config_files() {
        let Some(snapshot) = Snapshot::read(path)? else {
            continue;
        };
        let document = JsoncDoc::parse(&snapshot.content)?;
        for (id, raw) in inline_agents(document.raw())? {
            sources
                .entry(id.clone())
                .or_default()
                .push(InlineAgentSource {
                    path: path.clone(),
                    resolved_path: snapshot.path.clone(),
                    raw: raw.clone(),
                });
        }
    }

    Ok(sources)
}

pub fn scan_inline_for_id(
    paths: &crate::paths::ConfigPaths,
    id: &str,
) -> Result<Vec<InlineAgentSource>, AppError> {
    let mut sources = Vec::new();
    for path in paths.agent_config_files() {
        let Some(snapshot) = Snapshot::read(path)? else {
            continue;
        };
        let document = JsoncDoc::parse(&snapshot.content)?;
        if let Some(raw) = inline_agents(document.raw())?.get(id) {
            sources.push(InlineAgentSource {
                path: path.clone(),
                resolved_path: snapshot.path.clone(),
                raw: raw.clone(),
            });
        }
    }

    Ok(sources)
}

pub fn scan_markdown_for_id(
    paths: &crate::paths::ConfigPaths,
    id: &str,
) -> Result<Vec<MarkdownAgentSource>, AppError> {
    let mut sources = Vec::new();
    for root in paths.agent_dirs() {
        if !root.exists() {
            continue;
        }

        let path = root.join(id).with_extension("md");
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(AppError::io("read", &path, error)),
            Ok(_) => {}
        }

        let snapshot = Snapshot::read(&path)?.ok_or_else(agent_changed)?;
        let raw = snapshot.content;
        let document = MarkdownAgentDocument::parse(&raw)?;
        sources.push(MarkdownAgentSource {
            storage: AgentStorage::GlobalMarkdown,
            path,
            resolved_path: snapshot.path,
            raw,
            frontmatter: document.frontmatter,
            prompt: document.prompt,
        });
    }

    Ok(sources)
}

/// Scans all agent sources for `model` references used by deletion protection.
pub fn model_references(
    paths: &crate::paths::ConfigPaths,
) -> Result<Vec<crate::refs::ModelReference>, AppError> {
    paths.validate_resource_root()?;
    let inline = scan_inline(paths)?;
    let markdown = scan_markdown(paths)?;
    let mut references = Vec::new();
    for (id, sources) in inline {
        for source in sources {
            if let Some(model) = source
                .raw
                .get("model")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                references.push(crate::refs::ModelReference {
                    source: crate::refs::ReferenceSource::OpenCodeInlineAgent,
                    location: format!("agents.{id}.model"),
                    model_ref: ModelRef::parse(model).map_err(|_| invalid_model_ref(model))?,
                });
            }
        }
    }

    for (id, sources) in markdown {
        for source in sources {
            if let Some(model) = source
                .frontmatter
                .get("model")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                references.push(crate::refs::ModelReference {
                    source: crate::refs::ReferenceSource::MarkdownAgent,
                    location: format!("{}:{id}.model", source.path.display()),
                    model_ref: ModelRef::parse(model).map_err(|_| invalid_model_ref(model))?,
                });
            }
        }
    }
    references.sort();

    Ok(references)
}

pub fn inline_agents(document: &Map<String, Value>) -> Result<&Map<String, Value>, AppError> {
    match document.get("agents") {
        None => Ok(empty_object()),
        Some(Value::Object(agents)) => Ok(agents),
        Some(_) => Err(invalid("top-level 'agents' must be an object")),
    }
}

fn empty_object() -> &'static Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(Map::new)
}

pub fn scan_markdown(
    paths: &crate::paths::ConfigPaths,
) -> Result<BTreeMap<String, Vec<MarkdownAgentSource>>, AppError> {
    let mut results = BTreeMap::<String, Vec<MarkdownAgentSource>>::new();
    for root in paths.agent_dirs() {
        scan_markdown_root(AgentStorage::GlobalMarkdown, root, &mut results)?;
    }

    Ok(results)
}

fn scan_markdown_root(
    storage: AgentStorage,
    root: &Path,
    results: &mut BTreeMap<String, Vec<MarkdownAgentSource>>,
) -> Result<(), AppError> {
    if !root.exists() {
        return Ok(());
    }

    let mut files = Vec::new();
    let mut visited = BTreeSet::new();
    collect_markdown_files(root, &mut files, &mut visited, 0)?;
    files.sort();

    for path in files {
        let relative = path.strip_prefix(root).map_err(|error| {
            AppError::configuration(format!("resolve {}: {error}", path.display()))
        })?;
        let id = markdown_id(relative)?;
        let snapshot = Snapshot::read(&path)?.ok_or_else(agent_changed)?;
        let raw = snapshot.content;
        let document = MarkdownAgentDocument::parse(&raw)?;
        results.entry(id).or_default().push(MarkdownAgentSource {
            storage,
            path,
            resolved_path: snapshot.path,
            raw,
            frontmatter: document.frontmatter,
            prompt: document.prompt,
        });
    }

    Ok(())
}

/// Lists every `.md` file under the given agents roots. Used by model replacement.
pub fn collect_markdown_files_in_roots(
    paths: &crate::paths::ConfigPaths,
) -> Result<Vec<PathBuf>, AppError> {
    let mut files = Vec::new();
    let mut visited = BTreeSet::new();
    paths.validate_resource_root()?;

    for root in paths.agent_dirs() {
        collect_markdown_files(root, &mut files, &mut visited, 0)?;
    }
    files.sort();

    Ok(files)
}

pub fn collect_markdown_files(
    root: &Path,
    files: &mut Vec<PathBuf>,
    visited: &mut BTreeSet<PathBuf>,
    depth: usize,
) -> Result<(), AppError> {
    if depth >= 128 || !root.exists() {
        return Ok(());
    }

    let Ok(canonical) = fs::canonicalize(root) else {
        return Ok(());
    };
    if !visited.insert(canonical) {
        return Ok(());
    }

    for entry in fs::read_dir(root).map_err(|error| AppError::io("read", root, error))? {
        let entry = entry.map_err(|error| AppError::io("read", root, error))?;
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_files(&path, files, visited, depth + 1)?;
        } else if path.extension().is_some_and(|extension| extension == "md") {
            files.push(path);
        }
    }

    Ok(())
}

fn markdown_id(relative: &Path) -> Result<String, AppError> {
    if relative.extension().is_none()
        || relative
            .extension()
            .is_some_and(|extension| extension != "md")
    {
        return Err(invalid(format!(
            "Markdown agent path '{}' does not end with .md",
            relative.display()
        )));
    }

    let without_extension = relative.with_extension("");
    let components = without_extension
        .components()
        .map(|component| match component {
            Component::Normal(value) => value.to_string_lossy().into_owned(),
            _ => String::new(),
        })
        .collect::<Vec<_>>();
    if components.is_empty() || components.iter().any(String::is_empty) {
        return Err(invalid(format!(
            "invalid Markdown agent path '{}'",
            relative.display()
        )));
    }

    Ok(components.join("/"))
}

fn invalid_model_ref(model: &str) -> AppError {
    invalid(format!(
        "agent model must be a complete provider/model reference: {model}"
    ))
}
