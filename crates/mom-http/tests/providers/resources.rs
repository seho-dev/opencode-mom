//! Socket-level regression tests for the management HTTP resource routes.
//!
//! Covers the four GET surfaces (MCP, skills, commands, behavior), project
//! scoping via `projectId`, unauthorized/foreign-origin rejection, and the
//! group-switch identity priority (UUID exact > unique name > ambiguous name).

use std::fs;
use std::path::{Path, PathBuf};

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, Response};
use serde_json::{json, Value};

const GLOBAL_MCP: &str = "sk-global-mcp-canary";
const PROJECT_MCP: &str = "sk-project-mcp-canary";
const GLOBAL_SKILL: &str = "GlobalSkill";
const PROJECT_SKILL: &str = "ProjectSkill";
const GLOBAL_BEHAVIOR: &str = "global behavior canary";
const STATE_API_KEY_CANARY: &str = "sk-state-provider-apikey-canary";
const STATE_HEADER_CANARY: &str = "state-header-value-canary";
const STATE_MODEL_SETTING_CANARY: &str = "state-model-setting-canary";
const STATE_AGENT_PROMPT_CANARY: &str = "state-agent-internal-prompt-canary";
const ALPHA: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const BETA: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn config_path(home: &Path) -> PathBuf {
    ConfigPaths::for_home(home).config_file()
}

/// Seed a single global group so group-switch identity resolution has data.
fn seed_group(home: &Path, id: &str, name: &str) {
    let path = config_path(home);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    write(
        &path,
        &serde_json::to_string_pretty(&json!({
            "groups": [group(id, name, "acme/fast")],
            "state": { "selectedGroupID": null, "selectedGroupName": null }
        }))
        .unwrap(),
    );
}

fn group(id: &str, name: &str, model_ref: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "description": "integration fixture",
        "type": "opencode",
        "openCodeAgentOverrides": [
            { "agentName": "reviewer", "modelRef": model_ref, "variant": null }
        ],
        "slimAgentOverrides": null,
        "omoAgentOverrides": null,
        "omoCategoryMappings": null,
        "isEnabled": true,
        "updatedAt": "2026-11-17T00:00:00Z"
    })
}

async fn start() -> (tempfile::TempDir, Listener, String, Client) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let listener = Listener::bind(0, paths).await.unwrap();
    let code = listener.new_pairing().unwrap();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let pairing = client
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", &origin)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(pairing.status(), 200);
    let cookie_hdr = pairing.headers()["set-cookie"].to_str().unwrap().to_owned();
    let body: Value = pairing.json().await.unwrap();
    assert!(
        body["data"]["token"].is_null(),
        "token must not appear in body"
    );
    let cookie = cookie_hdr.split(';').next().unwrap().trim().to_owned();
    (home, listener, cookie, client)
}

async fn get(listener: &Listener, client: &Client, cookie: &str, suffix: &str) -> Response {
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    client
        .get(format!(
            "http://127.0.0.1:{}{suffix}",
            listener.address.port()
        ))
        .header("cookie", cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap()
}

/// Resource list endpoints wrap the core `{data, diagnostics}` inside `{ok, data}`.
fn list_entries(body: &Value) -> &Vec<Value> {
    body["data"]["data"].as_array().unwrap()
}

async fn post(
    listener: &Listener,
    client: &Client,
    cookie: &str,
    suffix: &str,
    body: Value,
) -> Response {
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    client
        .post(format!(
            "http://127.0.0.1:{}{suffix}",
            listener.address.port()
        ))
        .header("cookie", cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&body)
        .send()
        .await
        .unwrap()
}

fn names(body: &Value) -> Vec<String> {
    list_entries(body)
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect()
}

fn assert_ok(body: &Value) {
    assert_eq!(body["ok"], json!(true), "unexpected response: {body}");
}

/// Seed global resources plus a separate project with its own resources.
fn seed_global_and_project(home: &Path) -> (String, PathBuf) {
    let paths = ConfigPaths::for_home(home);

    // Global MCP + skill + behavior.
    write(
        &paths.opencode_file(),
        &json!({
            "mcp": { "servers": { "global": { "type": "local", "command": [GLOBAL_MCP] } } }
        })
        .to_string(),
    );
    write(
        &paths.global_skill_dirs()[0].join(format!("{GLOBAL_SKILL}.md")),
        "---\ndescription: global\n---\nglobal body",
    );
    write(&paths.global_instructions_file(), GLOBAL_BEHAVIOR);

    // Project root must be outside global resource roots and non-empty.
    let root = home.join("workspace").join("project");
    fs::create_dir_all(&root).unwrap();
    write(&root.join("opencode.json"), "{}");
    let project =
        mom_core::models::add_project(&paths.config_file(), root.to_str().unwrap()).unwrap();

    // Project-scoped MCP + skill.
    write(
        &root.join("opencode.json"),
        &json!({
            "mcp": { "servers": { "project": { "type": "local", "command": [PROJECT_MCP] } } }
        })
        .to_string(),
    );
    write(
        &root
            .join(".opencode/skills")
            .join(format!("{PROJECT_SKILL}.md")),
        "---\ndescription: project\n---\nproject body",
    );

    (project.id.to_string(), root)
}

#[tokio::test]
async fn resource_get_endpoints_require_authentication() {
    let (_home, mut listener, _cookie, client) = start().await;
    let base = format!("http://127.0.0.1:{}", listener.address.port());
    for suffix in [
        "/api/v1/mcp",
        "/api/v1/skills",
        "/api/v1/commands",
        "/api/v1/behavior",
        "/api/v1/state",
    ] {
        let response = client.get(format!("{base}{suffix}")).send().await.unwrap();
        assert_eq!(
            response.status(),
            401,
            "{suffix} allowed unauthenticated GET"
        );
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], json!("unauthenticated"));
    }
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn resource_get_endpoints_reject_foreign_origin_and_host() {
    let (_home, mut listener, cookie, client) = start().await;
    let base = format!("http://127.0.0.1:{}", listener.address.port());
    for suffix in [
        "/api/v1/mcp",
        "/api/v1/skills",
        "/api/v1/commands",
        "/api/v1/behavior",
        "/api/v1/state",
    ] {
        let foreign = client
            .get(format!("{base}{suffix}"))
            .header("cookie", &cookie)
            .header("x-mom-session", "1")
            .header("origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(foreign.status(), 403, "{suffix} allowed foreign origin");

        let bad_host = client
            .get(format!("{base}{suffix}"))
            .header("cookie", &cookie)
            .header("x-mom-session", "1")
            .header("host", "evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_host.status(), 400, "{suffix} allowed foreign host");
    }
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn resource_gets_read_global_scope_and_never_leak_credentials() {
    let (home, mut listener, cookie, client) = start().await;
    seed_global_and_project(home.path());

    let mcp = get(&listener, &client, &cookie, "/api/v1/mcp").await;
    assert_eq!(mcp.status(), 200);
    let mcp: Value = mcp.json().await.unwrap();
    assert_ok(&mcp);
    let targets = list_entries(&mcp)
        .iter()
        .map(|server| server["target"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert!(targets.iter().any(|target| target.contains(GLOBAL_MCP)));
    assert!(targets.iter().all(|target| !target.contains(PROJECT_MCP)));

    let skills = get(&listener, &client, &cookie, "/api/v1/skills").await;
    assert_eq!(skills.status(), 200);
    let skills: Value = skills.json().await.unwrap();
    assert_ok(&skills);
    assert!(names(&skills).contains(&GLOBAL_SKILL.to_owned()));
    assert!(!names(&skills).contains(&PROJECT_SKILL.to_owned()));
    assert!(!skills.to_string().contains(PROJECT_MCP));

    let commands = get(&listener, &client, &cookie, "/api/v1/commands").await;
    assert_eq!(commands.status(), 200);
    let commands: Value = commands.json().await.unwrap();
    assert_ok(&commands);
    assert!(commands["data"]["data"].is_array());

    let behavior = get(&listener, &client, &cookie, "/api/v1/behavior").await;
    assert_eq!(behavior.status(), 200);
    let behavior: Value = behavior.json().await.unwrap();
    assert_ok(&behavior);
    assert_eq!(behavior["data"]["content"], json!(GLOBAL_BEHAVIOR));
    assert_eq!(behavior["data"]["exists"], json!(true));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn resource_gets_read_project_scope_and_reject_bad_scope_id() {
    let (home, mut listener, cookie, client) = start().await;
    let (project_id, _root) = seed_global_and_project(home.path());
    let scope = format!("?projectId={project_id}");

    let mcp = get(&listener, &client, &cookie, &format!("/api/v1/mcp{scope}")).await;
    assert_eq!(mcp.status(), 200);
    let mcp: Value = mcp.json().await.unwrap();
    assert_ok(&mcp);
    let targets = list_entries(&mcp)
        .iter()
        .map(|server| server["target"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert!(targets.iter().any(|target| target.contains(PROJECT_MCP)));
    assert!(targets.iter().all(|target| !target.contains(GLOBAL_MCP)));

    let skills = get(
        &listener,
        &client,
        &cookie,
        &format!("/api/v1/skills{scope}"),
    )
    .await;
    assert_eq!(skills.status(), 200);
    let skills: Value = skills.json().await.unwrap();
    assert_ok(&skills);
    assert!(names(&skills).contains(&PROJECT_SKILL.to_owned()));
    assert!(!names(&skills).contains(&GLOBAL_SKILL.to_owned()));

    let commands = get(
        &listener,
        &client,
        &cookie,
        &format!("/api/v1/commands{scope}"),
    )
    .await;
    assert_eq!(commands.status(), 200);
    let commands: Value = commands.json().await.unwrap();
    assert_ok(&commands);

    // Behavior is global-only and ignores the project scope.
    let behavior = get(&listener, &client, &cookie, "/api/v1/behavior").await;
    assert_eq!(behavior.status(), 200);
    let behavior: Value = behavior.json().await.unwrap();
    assert_eq!(behavior["data"]["content"], json!(GLOBAL_BEHAVIOR));

    // Malformed and unknown project ids are rejected without falling back to global.
    for bad in ["not-a-uuid", "cccccccc-cccc-4ccc-8ccc-cccccccccccc"] {
        let response = get(
            &listener,
            &client,
            &cookie,
            &format!("/api/v1/mcp?projectId={bad}"),
        )
        .await;
        let status = response.status();
        let text = response.text().await.unwrap();
        assert!(
            status == 400 || status == 404,
            "bad scope {bad}: {status} {text}"
        );
    }

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn group_switch_prefers_uuid_then_unique_name_then_rejects_ambiguous_name() {
    let (home, mut listener, cookie, client) = start().await;

    // Two groups with the exact same name; ALPHA is also the UUID of one.
    seed_group(home.path(), ALPHA, "same");
    {
        let path = config_path(home.path());
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["groups"]
            .as_array_mut()
            .unwrap()
            .push(group(BETA, "same", "acme/fast"));
        fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    }
    // Distinct unique name for the name-resolution case.
    {
        let path = config_path(home.path());
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["groups"].as_array_mut().unwrap().push(group(
            "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            "unique",
            "acme/fast",
        ));
        fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    }

    // UUID wins even when its group name is ambiguous.
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&json!({ "id": ALPHA }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "UUID selection must succeed");
    let body: Value = response.json().await.unwrap();
    assert_ok(&body);
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let config: Value =
        serde_json::from_slice(&fs::read(config_path(home.path())).unwrap()).unwrap();
    assert_eq!(config["state"]["selectedGroupID"], json!(ALPHA));

    // Unique name resolves to its UUID.
    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&json!({ "id": "unique" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let config: Value =
        serde_json::from_slice(&fs::read(config_path(home.path())).unwrap()).unwrap();
    assert_eq!(
        config["state"]["selectedGroupID"],
        json!("dddddddd-dddd-4ddd-8ddd-dddddddddddd")
    );

    // Ambiguous name is rejected without changing state.
    let before = fs::read(config_path(home.path())).unwrap();
    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&json!({ "id": "same" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(fs::read(config_path(home.path())).unwrap(), before);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn state_returns_appstate_wire_shape_without_secret_canaries() {
    let (home, mut listener, cookie, client) = start().await;
    let paths = ConfigPaths::for_home(home.path());

    // Provider with secret-bearing fields that summaries must never echo.
    write(
        &paths.opencode_file(),
        &json!({
            "providers": {
                "acme": {
                    "package": "@pkg/acme",
                    "settings": { "apiKey": STATE_API_KEY_CANARY, "baseURL": "https://base.example.test" },
                    "headers": { "x-secret": STATE_HEADER_CANARY },
                    "models": {
                        "fast": {
                            "name": "Fast",
                            "settings": { "token": STATE_MODEL_SETTING_CANARY },
                            "headers": { "authorization": STATE_HEADER_CANARY }
                        }
                    }
                }
            },
            "agents": {
                "reviewer": {
                    "model": "acme/fast",
                    "mode": "primary",
                    "description": "Reviews code",
                    "color": "#ff0000",
                    "disabled": false,
                    "hidden": false,
                    "internalPrompt": STATE_AGENT_PROMPT_CANARY
                }
            }
        })
        .to_string(),
    );

    // Seed a selected group + project so the aggregate reflects config selection.
    seed_group(home.path(), ALPHA, "alpha");
    {
        let path = config_path(home.path());
        let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["state"]["selectedGroupID"] = json!(ALPHA);
        config["state"]["selectedGroupName"] = json!("alpha");
        fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    }

    let response = get(&listener, &client, &cookie, "/api/v1/state").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_ok(&body);

    // Wire shape matches the frontend AppState contract (data is the AppState object).
    let state = &body["data"];
    assert!(state["providers"].is_array());
    assert!(state["agents"].is_array());
    assert!(state["groups"].is_array());
    assert_eq!(state["selectedGroupId"], json!(ALPHA));
    assert!(state["projects"].is_array());
    assert!(state["preferences"].is_object());
    for required in ["providers", "agents", "groups", "preferences"] {
        assert!(
            !state[required].is_null(),
            "state.{required} missing: {state}"
        );
    }

    // Agent allowlist: id/source/modelRef/mode/description/color/disabled/hidden.
    let agents = state["agents"].as_array().unwrap();
    let reviewer = agents
        .iter()
        .find(|agent| agent["id"] == json!("reviewer"))
        .expect("reviewer agent must be present");
    assert_eq!(reviewer["modelRef"], json!("acme/fast"));
    assert_eq!(reviewer["mode"], json!("primary"));
    assert_eq!(reviewer["description"], json!("Reviews code"));
    assert_eq!(reviewer["color"], json!("#ff0000"));
    assert_eq!(reviewer["disabled"], json!(false));
    assert_eq!(reviewer["hidden"], json!(false));
    assert!(reviewer["source"].is_string());
    assert!(reviewer["sources"].is_array());
    assert!(reviewer["overrides"].is_array());

    // Provider summaries expose presence flags, never raw secret values.
    let provider = &state["providers"][0];
    assert_eq!(provider["name"], json!("acme"));
    assert_eq!(provider["hasApiKey"], json!(true));
    assert_eq!(provider["hasHeaders"], json!(true));

    // No secret canaries anywhere in the aggregate response.
    let text = body.to_string();
    for canary in [
        STATE_API_KEY_CANARY,
        STATE_HEADER_CANARY,
        STATE_MODEL_SETTING_CANARY,
        STATE_AGENT_PROMPT_CANARY,
    ] {
        assert!(!text.contains(canary), "state leaked {canary}: {text}");
    }

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn resource_writes_enforce_explicit_project_scope_guard() {
    let (home, mut listener, cookie, client) = start().await;
    let (project_id, root) = seed_global_and_project(home.path());
    let paths = ConfigPaths::for_home(home.path());

    let global_before = std::fs::read(paths.opencode_file()).unwrap();
    let project_before = std::fs::read(root.join("opencode.json")).unwrap();
    // Global-only MCP create rejects an explicit project scope without writing.
    let response = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/mcp/create",
        json!({
            "projectId": project_id,
            "draft": { "name": "should-not-exist", "config": { "type": "local", "command": ["sk-should-not-exist"] } }
        }),
    )
    .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));

    // Global-only skill create rejects an explicit project scope without writing.
    let response = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/skills/create",
        json!({
            "projectId": project_id,
            "draft": { "id": "ShouldNotExist", "content": "---\ndescription: no\n---\nno" }
        }),
    )
    .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));

    // The rejected writes left both scopes untouched.
    assert_eq!(std::fs::read(paths.opencode_file()).unwrap(), global_before);
    assert_eq!(
        std::fs::read(root.join("opencode.json")).unwrap(),
        project_before
    );
    assert!(!root.join(".opencode/skills/ShouldNotExist.md").exists());

    // Project scope is allowed for commands: the same projectId routes into the project root.
    let response = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/commands/create",
        json!({
            "projectId": project_id,
            "draft": { "name": "guard", "content": "---\ndescription: guard\n---\nbody" }
        }),
    )
    .await;
    let status = response.status();
    let text = response.text().await.unwrap();
    assert_eq!(
        status, 200,
        "project-scoped command create: {status} {text}"
    );
    let created: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(created["outcome"]["disposition"], json!("applied"));
    assert!(root.join(".opencode/commands/guard.md").exists());

    // Rejected global-only writes never reached either config source.
    let global_text = std::fs::read_to_string(paths.opencode_file()).unwrap();
    let project_text = std::fs::read_to_string(root.join("opencode.json")).unwrap();
    assert!(!global_text.contains("should-not-exist"));
    assert!(!project_text.contains("should-not-exist"));

    listener.shutdown().await.unwrap();
}
