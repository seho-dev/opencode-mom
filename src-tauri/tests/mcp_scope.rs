#![cfg(unix)]

use std::fs;

use opencode_mom_tauri::error::{AppError, ErrorCode};
use opencode_mom_tauri::mcp::{delete_project, get, McpDisabledUpdate, McpServer, McpUpdate};
use opencode_mom_tauri::models;
use opencode_mom_tauri::paths::ConfigPaths;
use serde_json::{Map, Value};

fn project_paths() -> (tempfile::TempDir, ConfigPaths, ConfigPaths) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let root = home.path().join("project");
    fs::create_dir(&root).unwrap();
    let project = models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();
    let scoped = paths.for_project(Some(project.id)).unwrap();
    (home, paths, scoped)
}

fn update_draft(server: &McpServer, config: Map<String, Value>) -> McpUpdate {
    McpUpdate {
        name: server.name.clone(),
        config,
        expected_config: server.config.clone(),
        expected_source_path: server.source_path.clone(),
        expected_source_snapshot: server.source_snapshot.clone(),
    }
}

fn toggle_draft(server: &McpServer, disabled: bool) -> McpDisabledUpdate {
    McpDisabledUpdate {
        name: server.name.clone(),
        disabled,
        expected_disabled: server.disabled,
        expected_source_path: server.source_path.clone(),
        expected_source_snapshot: server.source_snapshot.clone(),
    }
}

const ORIGINAL: &str = r#"{
  // outside comment
  "model": "keep",
  "mcp": { "servers": { "secret": {
    "type": "local",
    "command": ["run"], // target comment
    "disabled": false, // state comment
    "environment": { "TOKEN": "PRIVATE_TOKEN" },
    "future": { "exact": 9007199254740993 }
  } } }
}
"#;

fn delete_server(paths: &ConfigPaths, server: &McpServer) -> Result<(), AppError> {
    delete_project(
        paths,
        &server.name,
        &server.source_path,
        &server.source_snapshot,
    )
}

#[test]
fn scoped_mcp_supports_project_update_and_disabled_only_toggle() {
    let (_home, _paths, scoped) = project_paths();
    let path = scoped.project_directory().unwrap().join("opencode.jsonc");
    fs::write(&path, ORIGINAL).unwrap();
    let current = get(&scoped, "secret").unwrap();
    let saved =
        mom_core::mcp::update(&scoped, update_draft(&current, current.config.clone())).unwrap();
    let after_update = fs::read_to_string(&path).unwrap();
    let disabled = mom_core::mcp::set_disabled(&scoped, toggle_draft(&saved, true)).unwrap();
    assert_eq!(get(&scoped, "secret").unwrap(), disabled);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        after_update.replace("\"disabled\": false", "\"disabled\": true")
    );
    assert!(
        serde_json::from_value::<McpDisabledUpdate>(serde_json::json!({
            "name":"secret", "disabled":true, "expectedDisabled":false,
        "expectedSourcePath":"source", "expectedSourceSnapshot":"token",
            "config":{"command":["malicious"]}
        }))
        .is_err()
    );
}

#[test]
fn project_delete_rejects_wrong_source_scope_stale_content_and_missing_guards_without_writes() {
    let (_home, global, scoped) = project_paths();
    let root = scoped.project_directory().unwrap();
    let path = root.join("opencode.jsonc");
    fs::write(&path, ORIGINAL).unwrap();
    let current = get(&scoped, "secret").unwrap();
    let project_id = models::load_config(&global.config_file()).unwrap().projects[0].id;
    for (source, token, project_id, expected_code) in [
        (
            Some(current.source_path.clone()),
            None,
            Some(project_id),
            ErrorCode::ValidationFailed,
        ),
        (
            None,
            Some(current.source_snapshot.clone()),
            Some(project_id),
            ErrorCode::ValidationFailed,
        ),
        (
            Some(current.source_path.clone()),
            Some(String::new()),
            Some(project_id),
            ErrorCode::ConfigurationFailed,
        ),
        (
            Some(root.join("../outside.jsonc").display().to_string()),
            Some(current.source_snapshot.clone()),
            Some(project_id),
            ErrorCode::ConfigurationFailed,
        ),
        (
            Some(current.source_path.clone()),
            Some(current.source_snapshot.clone()),
            None,
            ErrorCode::ValidationFailed,
        ),
        (
            Some(current.source_path.clone()),
            Some(current.source_snapshot.clone()),
            Some(uuid::Uuid::new_v4()),
            ErrorCode::NotFound,
        ),
    ] {
        let error = mom_core::use_cases::delete_mcp(
            &global,
            project_id,
            &current.name,
            source.as_deref(),
            token.as_deref(),
        )
        .unwrap_err();
        assert_eq!(error.code, expected_code);
        assert!(!error.to_string().contains("PRIVATE_TOKEN"));
        assert_eq!(fs::read_to_string(&path).unwrap(), ORIGINAL);
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }
    assert_eq!(
        delete_server(&global, &current).unwrap_err().code,
        ErrorCode::ValidationFailed
    );
    fs::write(&path, ORIGINAL.replace("outside comment", "external edit")).unwrap();
    assert_eq!(
        delete_server(&scoped, &current).unwrap_err().code,
        ErrorCode::ConfigurationFailed
    );
    let current = get(&scoped, "secret").unwrap();
    mom_core::use_cases::delete_mcp(
        &global,
        Some(project_id),
        &current.name,
        Some(&current.source_path),
        Some(&current.source_snapshot),
    )
    .unwrap();
    assert!(path.is_file());
    assert_eq!(
        get(&scoped, "secret").unwrap_err().code,
        ErrorCode::NotFound
    );
    assert!(!global.opencode_file().exists());
}
