use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::AppError;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(rename = "baseURL", skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDef {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<ProviderSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub models: BTreeMap<String, ModelDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelDef {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModelCapabilities>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<ModelCost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<ModelLimit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<BTreeMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variants: Option<Vec<ModelVariant>>,
}

/// V2 model capabilities: tool support plus accepted input/output media types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelCapabilities {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Vec<String>>,
}

/// V2 cost per million tokens; cache pricing nests under `cache.read` / `cache.write`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelCost {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache: Option<ModelCacheCost>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelCacheCost {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelLimit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<u64>,
}

/// One V2 variant entry: `{ "id", "settings"?, "headers"?, "body"? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ModelVariant {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<BTreeMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelBinding {
    pub agent_name: String,
    pub model_ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmoCategoryMapping {
    pub category_name: String,
    pub model_ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupType {
    // Variant names use the canonical native/slim/omo vocabulary. The serde
    // strings are frozen persisted values required for config compatibility.
    #[serde(rename = "opencode")]
    Native,
    #[serde(rename = "slim")]
    Slim,
    #[serde(rename = "oh-my-openagent")]
    Omo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelGroup {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub group_type: GroupType,
    #[serde(default)]
    pub open_code_agent_overrides: Vec<AgentModelBinding>,
    #[serde(default)]
    pub slim_agent_overrides: Option<Vec<AgentModelBinding>>,
    #[serde(default)]
    pub omo_agent_overrides: Option<Vec<AgentModelBinding>>,
    #[serde(default)]
    pub omo_category_mappings: Option<Vec<OmoCategoryMapping>>,
    /// Per-agent extra JSON fields merged into this group's preset entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slim_agent_config: Option<serde_json::Map<String, Value>>,
    pub is_enabled: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

pub fn group_model_references(
    group: &ModelGroup,
) -> impl Iterator<Item = (&'static str, &str, &str)> {
    [
        (
            "openCodeAgentOverrides",
            group.open_code_agent_overrides.as_slice(),
        ),
        (
            "slimAgentOverrides",
            group.slim_agent_overrides.as_deref().unwrap_or_default(),
        ),
        (
            "omoAgentOverrides",
            group.omo_agent_overrides.as_deref().unwrap_or_default(),
        ),
    ]
    .into_iter()
    .flat_map(|(field, bindings)| {
        bindings.iter().map(move |binding| {
            (
                field,
                binding.agent_name.as_str(),
                binding.model_ref.as_str(),
            )
        })
    })
    .chain(group.omo_category_mappings.iter().flatten().map(|mapping| {
        (
            "omoCategoryMappings",
            mapping.category_name.as_str(),
            mapping.model_ref.as_str(),
        )
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ThemePreference {
    Light,
    #[default]
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LocalePreference {
    #[default]
    En,
    Zh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DefaultPlugin {
    #[default]
    Native,
    Slim,
    Omo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppPreferences {
    pub theme: ThemePreference,
    pub locale: LocalePreference,
    #[serde(default)]
    pub default_plugin: DefaultPlugin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_spellcheck: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub agent_completed: bool,
    pub approval_required: bool,
    pub agent_error: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            agent_completed: true,
            approval_required: true,
            agent_error: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppSelectionState {
    #[serde(rename = "selectedGroupID")]
    pub selected_group_id: Option<Uuid>,
    pub selected_group_name: Option<String>,
    #[serde(default)]
    pub selected_project_id: Option<Uuid>,
    #[serde(default)]
    pub preferences: AppPreferences,
    #[serde(default)]
    pub island_enabled: bool,
    #[serde(default)]
    pub logging_enabled: bool,
    #[serde(default)]
    pub notifications: NotificationSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFolder {
    pub id: Uuid,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default)]
    pub groups: Vec<ModelGroup>,
    #[serde(default)]
    pub projects: Vec<ProjectFolder>,
    #[serde(default)]
    pub state: AppSelectionState,
}

impl AppConfig {
    /// Lightweight structural validation. Type checking is already done by serde; this only
    /// rejects values serde cannot see.
    pub fn validate(&self) -> Result<(), AppError> {
        for group in &self.groups {
            if group.name.trim().is_empty() {
                return Err(AppError::validation(format!(
                    "group '{}' has an empty name",
                    group.id
                )));
            }
        }

        Ok(())
    }
}

/// Reads the application config file. A missing file is an empty default configuration.
pub fn load_config(path: &Path) -> Result<AppConfig, AppError> {
    let content = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AppConfig::default())
        }

        Err(error) => return Err(AppError::io("read", path, error)),
    };
    let mut config: AppConfig = serde_json::from_slice(&content).map_err(|error| {
        AppError::validation(format!("application config: invalid JSON: {error}"))
    })?;
    config.state.selected_project_id = config
        .state
        .selected_project_id
        .filter(|id| config.projects.iter().any(|project| project.id == *id));

    Ok(config)
}

pub fn add_project(config_file: &Path, path: &str) -> Result<ProjectFolder, AppError> {
    let _write = config_write_lock();
    let canonical = crate::resource_file::canonical_project_directory(Path::new(path))?;
    let path = canonical
        .to_str()
        .ok_or_else(|| AppError::validation("project path must be valid UTF-8"))?
        .to_owned();
    let mut config = load_config(config_file)?;
    let project = match config.projects.iter().find(|project| project.path == path) {
        Some(project) => project.clone(),
        None => {
            let project = ProjectFolder {
                id: Uuid::new_v4(),
                path,
            };
            config.projects.push(project.clone());
            project
        }
    };
    config.state.selected_project_id = Some(project.id);
    save_config(config_file, &config)?;

    Ok(project)
}

pub fn remove_project(config_file: &Path, id: Uuid) -> Result<(), AppError> {
    let _write = config_write_lock();
    let mut config = load_config(config_file)?;
    let index = config
        .projects
        .iter()
        .position(|project| project.id == id)
        .ok_or_else(|| AppError::not_found("project not found"))?;
    config.projects.remove(index);
    if config.state.selected_project_id == Some(id) {
        config.state.selected_project_id = None;
    }
    save_config(config_file, &config)
}

pub fn select_project(config_file: &Path, id: Option<Uuid>) -> Result<(), AppError> {
    let _write = config_write_lock();
    let mut config = load_config(config_file)?;
    if id.is_some_and(|id| !config.projects.iter().any(|project| project.id == id)) {
        return Err(AppError::not_found("project not found"));
    }

    config.state.selected_project_id = id;
    save_config(config_file, &config)
}

// ponytail: one app-config writer; split by path only if write contention matters.
static CONFIG_WRITE: Mutex<()> = Mutex::new(());

pub fn config_write_lock() -> MutexGuard<'static, ()> {
    CONFIG_WRITE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// Serializes `AppConfig` to the canonical JSON string used by both `save_config` and
/// callers that need a `(Snapshot, String)` pair for `replace_checked` batching.
pub fn serialize_config(config: &AppConfig) -> Result<String, AppError> {
    let bytes = serde_json::to_vec_pretty(config)
        .map_err(|error| AppError::validation(format!("application config: {error}")))?;
    String::from_utf8(bytes)
        .map_err(|error| AppError::validation(format!("application config: {error}")))
}

/// Publishes the application config atomically without recovery backups.
pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), AppError> {
    let serialized = serialize_config(config)?;
    let data = serialized.into_bytes();
    let target = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            crate::resource_file::absent(path)?;
            path.to_owned()
        }

        Err(error) => return Err(AppError::io("resolve application config", path, error)),
    };
    let directory = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(directory).map_err(|error| AppError::io("create", directory, error))?;
    let permissions = match fs::metadata(&target) {
        Ok(metadata) if metadata.is_file() && !metadata.permissions().readonly() => {
            Some(metadata.permissions())
        }
        Ok(_) => {
            return Err(AppError::configuration(format!(
                "application config is not a writable regular file: {}",
                path.display()
            )))
        }

        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(AppError::io("inspect application config", path, error)),
    };
    #[cfg(unix)]
    let directory_handle =
        fs::File::open(directory).map_err(|error| AppError::io("open", directory, error))?;
    let temporary = directory.join(format!(".config-{}.pending", Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options
        .open(&temporary)
        .map_err(|error| AppError::io("create", &temporary, error))?;
    let result = (|| {
        file.write_all(&data)
            .map_err(|error| AppError::io("write", &temporary, error))?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)
                .map_err(|error| AppError::io("set permissions", &temporary, error))?;
        }
        file.sync_all()
            .map_err(|error| AppError::io("sync", &temporary, error))?;
        drop(file);
        #[cfg(feature = "publication-test")]
        publication_test_barrier("pre");
        fs::rename(&temporary, &target)
            .map_err(|error| AppError::io("publish application config", path, error))?;
        #[cfg(feature = "publication-test")]
        publication_test_barrier("post");
        #[cfg(unix)]
        if directory_handle.sync_all().is_err() {
            // Publication committed; callers must not roll back a successful save.
            eprintln!("Application config saved, but directory sync failed");
        }

        Ok(())
    })();
    let _ = fs::remove_file(&temporary);
    result
}

#[cfg(feature = "publication-test")]
fn publication_test_barrier(stage: &str) {
    use std::io::{BufRead, Write};
    if std::env::var("MOM_PUBLICATION_TEST_STAGE").as_deref() != Ok(stage) {
        return;
    }
    println!("MOM_PUBLICATION_TEST_{stage}");
    std::io::stdout().flush().expect("flush test barrier");
    let mut input = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut input)
        .expect("release test barrier");
    assert_eq!(input.trim(), "release");
}

#[cfg(test)]
#[path = "models/tests.rs"]
mod tests;
