//! Wire-contract coverage for reusable Slim presets on the management HTTP API.
//!
//! Contract under test:
//!   GET    /api/v1/slim-presets        -> { ok: true, data: [{ name, config }, ...] }
//!   PUT    /api/v1/slim-presets        <- { name, config } (single upsert)
//!   DELETE /api/v1/slim-presets/{name}
//!
//! Presets live in the real Slim document (`~/.config/opencode/oh-my-opencode-slim.json`).
//! CRUD must touch only `presets.*`; top-level settings and top-level `agents` are root
//! state owned by the user and must survive untouched. Two group presets extend a shared
//! base through the native Slim `extends` field: each keeps its own model binding while
//! MCP/permission stay defined once on the base.

use std::fs;
use std::sync::Arc;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::{AuthMode, OwnerHooks};
use reqwest::{Client, Method, Response};
use serde_json::{json, Value};

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    cookie: String,
    client: Client,
    origin: String,
}

impl Harness {
    fn url(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.origin)
    }

    fn req(&self, method: Method, suffix: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, self.url(suffix))
            .header("origin", &self.origin)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
    }

    async fn get(&self, suffix: &str) -> Response {
        self.req(Method::GET, suffix).send().await.unwrap()
    }

    async fn put(&self, suffix: &str, body: Value) -> Response {
        self.req(Method::PUT, suffix)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn delete(&self, suffix: &str) -> Response {
        self.req(Method::DELETE, suffix)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
    }

    fn slim_path(&self) -> std::path::PathBuf {
        ConfigPaths::for_home(self._home.path()).slim_file()
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
    }
}

async fn start() -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let hooks = OwnerHooks {
        auth_mode: AuthMode::Browser,
        ..Default::default()
    };
    let listener = Listener::bind_with_hooks(
        0,
        paths,
        None,
        Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        hooks,
    )
    .await
    .unwrap();
    let code = listener.owner.sessions.new_pairing().unwrap();
    let client = Client::builder()
        .no_proxy()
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
    let cookie = cookie_hdr.split(';').next().unwrap().trim().to_owned();
    Harness {
        _home: home,
        listener,
        cookie,
        client,
        origin,
    }
}

fn seed_slim(harness: &Harness, presets: Value) {
    let path = harness.slim_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "$schema": "https://unpkg.com/oh-my-opencode-slim@latest/oh-my-opencode-slim.schema.json",
            "preset": "shared-base",
            "compactSidebar": false,
            "disabled_mcps": ["unrelated-mcp"],
            "agents": { "reviewer": { "mcps": ["codegraph"], "permission": { "read": "allow" } } },
            "presets": presets
        }))
        .unwrap(),
    )
    .unwrap();
}

fn slim_root(harness: &Harness) -> Value {
    serde_json::from_slice(&fs::read(harness.slim_path()).unwrap()).unwrap()
}

fn seed_group_config(harness: &Harness, groups: Value) {
    let path = ConfigPaths::for_home(harness._home.path()).config_file();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        serde_json::to_vec_pretty(&json!({ "groups": groups })).unwrap(),
    )
    .unwrap();
}

fn slim_group(name: &str, _preset: Option<&str>) -> Value {
    json!({
        "id": "11111111-1111-1111-1111-111111111111",
        "name": name,
        "description": "",
        "type": "slim",
        "openCodeAgentOverrides": [],
        "slimAgentOverrides": null,
        "omoAgentOverrides": null,
        "omoCategoryMappings": null,
        "isEnabled": true,
        "updatedAt": "2026-01-01T00:00:00Z"
    })
}

fn base_preset() -> Value {
    json!({
        "name": "shared-base",
        "config": {
            "agents": {
                "reviewer": {
                    "mcps": ["codegraph"],
                    "permission": { "bash": { "*": "allow" } }
                }
            }
        }
    })
}

fn child_preset(name: &str, model: &str) -> Value {
    json!({
        "name": name,
        "config": {
            "extends": "shared-base",
            "agents": { "reviewer": { "model": model } }
        }
    })
}

async fn read_presets(harness: &Harness) -> Vec<Value> {
    let response = harness.get("/api/v1/slim-presets").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    body["data"].as_array().expect("preset array").clone()
}

#[tokio::test]
async fn slim_presets_crud_preserves_root_and_native_extends() {
    let harness = start().await;
    seed_slim(&harness, json!({}));

    // PUT upserts one preset per call. Shared base carries MCP/permission once;
    // both group presets extend it and own only their model binding.
    for preset in [
        base_preset(),
        child_preset("group-a", "acme/a"),
        child_preset("group-b", "acme/b"),
    ] {
        let response = harness.put("/api/v1/slim-presets", preset).await;
        assert_eq!(response.status(), 200);
    }

    let listed = read_presets(&harness).await;
    assert_eq!(listed.len(), 3, "three presets were upserted");

    // Root settings and top-level agents are not part of the preset array and survive.
    let root = slim_root(&harness);
    assert_eq!(root["preset"], json!("shared-base"));
    assert_eq!(root["compactSidebar"], json!(false));
    assert_eq!(root["disabled_mcps"], json!(["unrelated-mcp"]));
    assert_eq!(root["agents"]["reviewer"]["mcps"], json!(["codegraph"]));
    assert_eq!(
        root["agents"]["reviewer"]["permission"]["read"],
        json!("allow")
    );

    // Two group presets keep independent model bindings through the shared base.
    let by_name: std::collections::HashMap<&str, &Value> = listed
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p))
        .collect();
    let a = &by_name["group-a"]["config"];
    let b = &by_name["group-b"]["config"];
    assert_eq!(a["extends"], json!("shared-base"));
    assert_eq!(b["extends"], json!("shared-base"));
    assert_eq!(a["agents"]["reviewer"]["model"], json!("acme/a"));
    assert_eq!(b["agents"]["reviewer"]["model"], json!("acme/b"));
    assert!(
        a["agents"]["reviewer"].get("mcps").is_none(),
        "MCP lives on the base, not duplicated"
    );
    assert!(
        b["agents"]["reviewer"].get("mcps").is_none(),
        "MCP lives on the base, not duplicated"
    );
    let base = &by_name["shared-base"]["config"];
    assert_eq!(base["agents"]["reviewer"]["mcps"], json!(["codegraph"]));
    assert_eq!(
        base["agents"]["reviewer"]["permission"]["bash"]["*"],
        json!("allow")
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn slim_presets_unlink_does_not_leak_and_delete_is_scoped() {
    let harness = start().await;
    seed_slim(
        &harness,
        json!({
            "shared-base": { "agents": { "reviewer": { "mcps": ["codegraph"] } } },
            "group-a": { "extends": "shared-base", "agents": { "reviewer": { "model": "acme/a" } } },
            "group-b": { "extends": "shared-base", "agents": { "reviewer": { "model": "acme/b" } } }
        }),
    );

    // Re-PUT group-a without `extends`: unlink it. No MCP/permission leaks from
    // the base into group-a, and group-b keeps its own link.
    let response = harness
        .put(
            "/api/v1/slim-presets",
            json!({
                "name": "group-a",
                "config": { "agents": { "reviewer": { "model": "acme/a" } } }
            }),
        )
        .await;
    assert_eq!(response.status(), 200);

    let root = slim_root(&harness);
    assert!(root["presets"]["group-a"].get("extends").is_none());
    assert_eq!(
        root["presets"]["group-a"]["agents"]["reviewer"]["model"],
        json!("acme/a")
    );
    assert_eq!(root["presets"]["group-b"]["extends"], json!("shared-base"));
    assert_eq!(
        root["presets"]["shared-base"]["agents"]["reviewer"]["mcps"],
        json!(["codegraph"])
    );
    // Root state is still intact.
    assert_eq!(root["disabled_mcps"], json!(["unrelated-mcp"]));

    // DELETE only removes the named preset.
    let response = harness.delete("/api/v1/slim-presets/group-b").await;
    assert_eq!(response.status(), 200);
    let root = slim_root(&harness);
    assert!(root["presets"].get("group-b").is_none());
    assert!(root["presets"].get("group-a").is_some());
    assert!(root["presets"].get("shared-base").is_some());
    assert_eq!(root["compactSidebar"], json!(false));

    harness.shutdown().await;
}

#[tokio::test]
async fn slim_presets_reject_malformed_upsert_and_unknown_delete_without_writing() {
    let harness = start().await;
    seed_slim(&harness, json!({ "keep": { "agents": {} } }));
    let before = fs::read(harness.slim_path()).unwrap();

    // Malformed body (array instead of a single {name, config}) must not be dispatched.
    let response = harness
        .put(
            "/api/v1/slim-presets",
            json!([
                { "name": "dup", "config": { "agents": {} } },
                { "name": "dup", "config": { "agents": {} } }
            ]),
        )
        .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(
        fs::read(harness.slim_path()).unwrap(),
        before,
        "no write on malformed body"
    );

    // Unknown delete is a not_found and leaves the document untouched.
    let response = harness.delete("/api/v1/slim-presets/missing").await;
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("not_found"));
    assert_eq!(
        fs::read(harness.slim_path()).unwrap(),
        before,
        "no write on unknown delete"
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn slim_presets_guard_group_owned_names() {
    let harness = start().await;
    // Two Slim groups: one named like a preset (group-owned name), one without a linked preset.
    seed_group_config(
        &harness,
        json!([
            slim_group("group-owned", None),
            slim_group("worker", None)
        ]),
    );
    seed_slim(
        &harness,
        json!({
            "shared": { "agents": { "reviewer": { "mcps": ["codegraph"] } } },
            "group-owned": { "agents": { "reviewer": { "model": "acme/x" } } }
        }),
    );

    // Upserting a preset with a group-owned name is rejected: reserved.
    let response = harness
        .put(
            "/api/v1/slim-presets",
            json!({ "name": "group-owned", "config": { "agents": {} } }),
        )
        .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));

    // Group-owned presets are excluded from the native CRUD list.
    let listed = read_presets(&harness).await;
    assert_eq!(listed.len(), 1, "group-owned preset is not user-managed");
    assert_eq!(listed[0]["name"], json!("shared"));

    // Native preset can be deleted freely when no group references it via slimPresetName.
    let response = harness.delete("/api/v1/slim-presets/shared").await;
    assert_eq!(response.status(), 200);
    let root = slim_root(&harness);
    assert!(root["presets"].get("shared").is_none());
    assert!(
        root["presets"].get("group-owned").is_some(),
        "group-owned preset untouched"
    );
    assert_eq!(
        root["disabled_mcps"],
        json!(["unrelated-mcp"]),
        "root state preserved"
    );

    harness.shutdown().await;
}

