use super::config::{ProxyProtocol, ProxyServiceConfig, ServiceTimeouts};
use crate::error::AppError;
use crate::paths::ConfigPaths;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpProxyServerSummaryDto {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub protocol: String,
    pub active_sessions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpProxyStateDto {
    pub actual: bool,
    pub desired: bool,
    pub actual_state: String,
    pub desired_state: bool,
    pub bound_addr: Option<String>,
    pub port: u16,
    pub allow_lan: bool,
    pub total_services: usize,
    pub enabled_services: usize,
    pub active_sessions: usize,
    pub active_units: usize,
    pub available_units: usize,
    pub max_units: usize,
    pub security_errors: Vec<String>,
    pub services: Vec<McpProxyServerSummaryDto>,
    pub revision: u64,
    pub generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpProxySettingsDto {
    pub enabled: bool,
    #[serde(alias = "idleTimeoutSecs")]
    pub idle_timeout: u64,
    pub max_units: usize,
    #[serde(default)]
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpProxyServerDto {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub command: Vec<String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(alias = "environment", default)]
    pub env: HashMap<String, String>,
    pub protocol: String,
    #[serde(alias = "startupTimeoutSecs", default = "default_startup_secs")]
    pub startup_timeout: u64,
    #[serde(alias = "executionTimeoutSecs", default = "default_execution_secs")]
    pub execution_timeout: u64,
}

fn default_startup_secs() -> u64 {
    30
}

fn default_execution_secs() -> u64 {
    300
}

/// Boundary conversion: wire DTO to domain config. Kept as a plain function
/// (not a `TryFrom` impl) so the DTO layer does not own a domain trait impl.
pub fn server_config_from_dto(dto: McpProxyServerDto) -> Result<ProxyServiceConfig, AppError> {
    let protocol = parse_protocol(&dto.protocol)?;
    let cwd = if dto.cwd.is_empty() {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .to_string_lossy()
            .to_string()
    } else {
        dto.cwd
    };

    Ok(ProxyServiceConfig {
        id: dto.id,
        name: dto.name,
        enabled: dto.enabled,
        command: dto.command,
        cwd,
        environment: dto.env,
        protocol,
        timeouts: ServiceTimeouts {
            startup_secs: dto.startup_timeout,
            execution_secs: dto.execution_timeout,
        },
    })
}

/// Boundary conversion: domain config to wire DTO.
pub fn server_dto_from_config(cfg: &ProxyServiceConfig) -> McpProxyServerDto {
    McpProxyServerDto {
        id: cfg.id.clone(),
        name: cfg.name.clone(),
        enabled: cfg.enabled,
        command: cfg.command.clone(),
        cwd: cfg.cwd.clone(),
        env: cfg.environment.clone(),
        protocol: protocol_label(&cfg.protocol),
        startup_timeout: cfg.timeouts.startup_secs,
        execution_timeout: cfg.timeouts.execution_secs,
    }
}

fn parse_protocol(value: &str) -> Result<ProxyProtocol, AppError> {
    match value.to_ascii_lowercase().as_str() {
        "legacy" => Ok(ProxyProtocol::Legacy),
        "modern" => Ok(ProxyProtocol::Modern),
        "auto" => Ok(ProxyProtocol::Auto),
        other => Err(AppError::validation(format!(
            "unsupported proxy protocol '{other}': expected 'legacy', 'modern', or 'auto'"
        ))),
    }
}

/// Wire label for a protocol. Single source for the string mapping used in
/// `McpProxyServerDto` and `McpProxyServerSummaryDto`.
fn protocol_label(protocol: &ProxyProtocol) -> String {
    match protocol {
        ProxyProtocol::Legacy => "legacy".to_string(),
        ProxyProtocol::Modern => "modern".to_string(),
        ProxyProtocol::Auto => "auto".to_string(),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportMcpProxyServerRequest {
    pub source_scope: String,
    pub project_id: Option<Uuid>,
    pub server_name: String,
    pub expected_source_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseMcpProxyUnitRequest {
    pub unit_id: String,
    pub expected_generation: u64,
}

/// HTTP-side facts `proxy_state` needs, so the DTO layer does not depend on
/// the concrete `HttpServer` type. The caller fills this from its listener.
#[derive(Debug, Clone, Copy)]
pub struct ProxyHttpSnapshot {
    pub bound_addr: Option<SocketAddr>,
    pub port: u16,
    pub allow_lan: bool,
    pub auth_ready: bool,
}

pub async fn proxy_state(
    proxy: &super::ProxyService,
    http: ProxyHttpSnapshot,
) -> Result<McpProxyStateDto, AppError> {
    let config = proxy.config().await;
    let bound = http.bound_addr;
    let is_running =
        proxy.source_available() && bound.is_some() && config.gateway.enabled && http.auth_ready;
    let actual_state = if !proxy.source_available() {
        "configuration_failed".to_string()
    } else if proxy.cleanup_failed() {
        "cleanup_failed".to_string()
    } else if is_running {
        "running".to_string()
    } else {
        "stopped".to_string()
    };

    let mut security_errors = Vec::new();
    if !proxy.source_available() {
        security_errors
            .push("MCP Proxy configuration unavailable; repair the source and restart".to_string());
    }
    if proxy.cleanup_failed() {
        security_errors
            .push("MCP runtime cleanup failed; process outcome may be uncertain".to_string());
    }

    if !http.auth_ready {
        security_errors.push("MOM HTTP authentication is not configured".to_string());
    }

    if http.allow_lan {
        security_errors.push("LAN access is enabled (0.0.0.0)".to_string());
    }

    let metrics = proxy.runtime_metrics().await;
    let services = config
        .services
        .iter()
        .map(|s| McpProxyServerSummaryDto {
            id: s.id.clone(),
            name: s.name.clone(),
            enabled: s.enabled,
            protocol: protocol_label(&s.protocol),
            active_sessions: metrics
                .session_counts_by_service
                .get(&s.id)
                .copied()
                .unwrap_or(0),
        })
        .collect();

    Ok(McpProxyStateDto {
        actual: is_running,
        desired: config.gateway.enabled,
        actual_state,
        desired_state: config.gateway.enabled,
        bound_addr: bound.map(|addr| addr.to_string()),
        port: http.port,
        allow_lan: http.allow_lan,
        total_services: config.services.len(),
        enabled_services: config.services.iter().filter(|s| s.enabled).count(),
        active_sessions: metrics.active_sessions,
        active_units: metrics.active_units,
        available_units: metrics.available_units,
        max_units: metrics.max_units,
        security_errors,
        services,
        revision: config.revision,
        generation: proxy.generation(),
    })
}

fn extract_command(
    config: &serde_json::Map<String, serde_json::Value>,
) -> Result<Vec<String>, AppError> {
    if let Some(cmd_val) = config.get("command") {
        if let Some(arr) = cmd_val.as_array() {
            let cmd: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            if !cmd.is_empty() {
                return Ok(cmd);
            }
        } else if let Some(cmd_str) = cmd_val.as_str() {
            let mut cmd = vec![cmd_str.to_string()];
            if let Some(args_arr) = config.get("args").and_then(serde_json::Value::as_array) {
                for arg in args_arr {
                    if let Some(arg_str) = arg.as_str() {
                        cmd.push(arg_str.to_string());
                    }
                }
            }

            return Ok(cmd);
        }
    }

    Err(AppError::validation(
        "MCP server configuration missing valid command",
    ))
}

fn extract_cwd(
    config: &serde_json::Map<String, serde_json::Value>,
    target_paths: &ConfigPaths,
) -> String {
    if let Some(cwd_str) = config.get("cwd").and_then(serde_json::Value::as_str) {
        if !cwd_str.is_empty() && Path::new(cwd_str).is_absolute() {
            return cwd_str.to_string();
        }
    }
    std::env::current_dir()
        .unwrap_or_else(|_| target_paths.app_config_dir())
        .to_string_lossy()
        .to_string()
}

fn extract_env(config: &serde_json::Map<String, serde_json::Value>) -> HashMap<String, String> {
    let mut env = HashMap::new();
    let env_val = config.get("environment").or_else(|| config.get("env"));
    if let Some(obj) = env_val.and_then(serde_json::Value::as_object) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                env.insert(k.clone(), s.to_string());
            }
        }
    }
    env
}

fn slugify_id(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            slug.push(c.to_ascii_lowercase());
        } else if (c == ' ' || c == '.' || c == '/') && !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }

    let slug = slug.trim_matches('-').trim_matches('_');
    if slug.is_empty() || slug.len() > 64 {
        format!("srv-{}", Uuid::new_v4().simple())
    } else {
        slug.to_string()
    }
}

pub fn import_server(
    paths: &ConfigPaths,
    request: ImportMcpProxyServerRequest,
) -> Result<McpProxyServerDto, AppError> {
    let target_paths = paths.for_project(request.project_id)?;
    let mcp_list = crate::mcp::list(&target_paths)?;
    let server = mcp_list
        .data
        .into_iter()
        .find(|s| s.name == request.server_name)
        .ok_or_else(|| {
            AppError::not_found(format!("MCP server '{}' not found", request.server_name))
        })?;

    if let Some(ref expected_path) = request.expected_source_path {
        if !expected_path.is_empty() && server.source_path != *expected_path {
            return Err(AppError::validation(format!(
                "source path mismatch for '{}': expected '{}', found '{}'",
                request.server_name, expected_path, server.source_path
            )));
        }
    }

    let command = extract_command(&server.config)?;
    let cwd = extract_cwd(&server.config, &target_paths);
    let env = extract_env(&server.config);
    let id = slugify_id(&request.server_name);

    Ok(McpProxyServerDto {
        id,
        name: request.server_name,
        enabled: !server.disabled,
        command,
        cwd,
        env,
        protocol: "auto".to_string(),
        startup_timeout: 30,
        execution_timeout: 300,
    })
}

#[cfg(test)]
mod tests;
