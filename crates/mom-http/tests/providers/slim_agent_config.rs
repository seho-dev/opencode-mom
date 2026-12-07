//! HTTP-level regression for Slim `slimAgentConfig` (per-agent extra JSON objects).
//!
//! Wire contract under test:
//!   POST /api/v1/groups/save  <- { group: { ..., slimAgentConfig?: { <agent>: { <key>: <json> } } } }
//!   POST /api/v1/groups/use   <- { id }
//!
//! A Slim group's extras map merges into its own preset using flat layout:
//! `presets.<name>.<agent>.<key>`. Extras-only agents (no model binding) are supported,
//! shared base presets and root settings survive, and keys removed from the map are cleaned
//! up on the next save.

use std::fs;
use std::sync::Arc;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::{AuthMode, OwnerHooks};
use reqwest::{Client, Method, Response};
use serde_json::{json, Value};

const GROUP_ID: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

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

    fn post(&self, suffix: &str, body: Value) -> reqwest::RequestBuilder {
        self.client
            .request(Method::POST, self.url(suffix))
            .header("origin", &self.origin)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .json(&body)
    }

    async fn get(&self, suffix: &str) -> Response {
        self.client
            .request(Method::GET, self.url(suffix))
            .header("origin", &self.origin)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .send()
            .await
            .unwrap()
    }

    async fn save(&self, group: Value) -> Response {
        self.post("/api/v1/groups/save", json!({ "group": group }))
            .send()
            .await
            .unwrap()
    }

    async fn switch(&self, id: &str) -> Response {
        self.post("/api/v1/groups/use", json!({ "id": id }))
            .send()
            .await
            .unwrap()
    }

    fn slim_file(&self) -> std::path::PathBuf {
        ConfigPaths::for_home(self._home.path()).slim_file()
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
    }
}

async fn start() -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());

    // Registry for model validation (acme/fast, acme/new).
    let opencode = paths.opencode_file();
    fs::create_dir_all(opencode.parent().unwrap()).unwrap();
    fs::write(
        &opencode,
        json!({
            "$schema": "https://opencode.ai/config.json",
            "providers": { "acme": { "models": { "fast": {}, "new": {} } } }
        })
        .to_string(),
    )
    .unwrap();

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
    let code = listener.new_pairing().unwrap();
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

fn seed_slim(h: &Harness, presets: Value) {
    let path = h.slim_file();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({
            "$schema": "https://unpkg.com/oh-my-opencode-slim@latest/oh-my-opencode-slim.schema.json",
            "preset": "other-preset",
            "compactSidebar": false,
            "disabled_mcps": ["unrelated-mcp"],
            "agents": { "reviewer": { "mcps": ["codegraph"], "permission": { "read": "allow" } } },
            "presets": presets
        })
        .to_string(),
    )
    .unwrap();
}

fn slim_root(h: &Harness) -> Value {
    serde_json::from_slice(&fs::read(h.slim_file()).unwrap()).unwrap()
}

fn slim_group(name: &str, _preset: Option<&str>, extras: Option<Value>) -> Value {
    let mut group = json!({
        "id": GROUP_ID,
        "name": name,
        "description": "",
        "type": "slim",
        "openCodeAgentOverrides": [],
        "slimAgentOverrides": [
            { "agentName": "reviewer", "modelRef": "acme/fast" }
        ],
        "omoAgentOverrides": null,
        "omoCategoryMappings": null,
        "isEnabled": true,
        "updatedAt": "2026-01-01T00:00:00Z"
    });
    if let Some(extras) = extras {
        group["slimAgentConfig"] = extras;
    }
    group
}

#[tokio::test]
async fn state_read_hydrates_exact_name_preset_resources_and_preserves_stored_extras() {
    let h = start().await;
    let config_path = ConfigPaths::for_home(h._home.path()).config_file();
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();

    // "worker" has an exact-name preset in the Slim file; "ghost" has none.
    let mut ghost = slim_group(
        "ghost",
        None,
        Some(json!({ "reviewer": { "temperature": 0.4 } })),
    );
    ghost["id"] = json!("dddddddd-dddd-4ddd-8ddd-dddddddddddd");
    fs::write(
        &config_path,
        json!({
            "groups": [
                slim_group(
                    "worker",
                    None,
                    Some(json!({
                        "reviewer": {
                            "skills": ["stale-skill"],
                            "mcps": ["stale-mcp"],
                            "disabled_mcps": ["stale-disabled"],
                            "temperature": 0.7
                        },
                        "writer": { "skills": ["find-skills"] }
                    })),
                ),
                ghost
            ]
        })
        .to_string(),
    )
    .unwrap();

    seed_slim(
        &h,
        json!({
            "worker": {
                "reviewer": {
                    "skills": ["deepwork"],
                    "mcps": [],
                    "disabled_mcps": []
                }
            }
        }),
    );
    let before = fs::read(h.slim_file()).unwrap();

    let response = h.get("/api/v1/state").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    let groups = body["data"]["groups"].as_array().expect("group array");

    let worker = groups
        .iter()
        .find(|g| g["name"] == json!("worker"))
        .expect("worker must be listed");
    let extras = &worker["slimAgentConfig"];

    // Exact-name preset resources override stale values; explicit empty arrays survive.
    assert_eq!(extras["reviewer"]["skills"], json!(["deepwork"]));
    assert_eq!(
        extras["reviewer"]["mcps"],
        json!([]),
        "explicit empty mcps preserved"
    );
    assert_eq!(
        extras["reviewer"]["disabled_mcps"],
        json!([]),
        "explicit empty disabled_mcps preserved"
    );
    // Keys outside the preset resource set and agents without a preset entry survive.
    assert_eq!(extras["reviewer"]["temperature"], json!(0.7));
    assert_eq!(extras["writer"]["skills"], json!(["find-skills"]));

    // Group with no exact-name preset falls back to its stored config (no fabricated/cleared value).
    let ghost = groups
        .iter()
        .find(|g| g["name"] == json!("ghost"))
        .expect("missing-preset group must still be listed");
    assert_eq!(
        ghost["slimAgentConfig"]["reviewer"]["temperature"],
        json!(0.4)
    );
    assert!(ghost["slimAgentConfig"]["reviewer"].get("skills").is_none());

    // Read-only contract: the Slim document is byte-for-byte unchanged.
    assert_eq!(fs::read(h.slim_file()).unwrap(), before);

    h.shutdown().await;
}

#[tokio::test]
async fn slim_agent_config_merges_flat_on_save_and_switch_and_preserves_root() {
    let h = start().await;
    seed_slim(
        &h,
        json!({
            "lane": { "reviewer": { "mcps": ["codegraph"] } },
            "keep": { "agents": { "oracle": { "mcps": ["context7"] } } }
        }),
    );

    let group = slim_group(
        "lane",
        None,
        Some(json!({ "reviewer": { "temperature": 0.7, "maxSteps": 5 } })),
    );
    let response = h.save(group).await;
    assert_eq!(
        response.status(),
        200,
        "save body: {:?}",
        response.text().await
    );
    let response = h.switch(GROUP_ID).await;
    assert_eq!(
        response.status(),
        200,
        "switch body: {:?}",
        response.text().await
    );

    let root = slim_root(&h);
    // No preset link -> flat legacy agent entry, extras merged beside the model binding.
    let reviewer = &root["presets"]["lane"]["reviewer"];
    assert_eq!(reviewer["model"], json!("acme/fast"));
    assert_eq!(reviewer["temperature"], json!(0.7));
    assert_eq!(reviewer["maxSteps"], json!(5));
    assert_eq!(
        reviewer["mcps"],
        json!(["codegraph"]),
        "root preset field survives"
    );
    // Activation and all state outside this preset are untouched.
    assert_eq!(root["preset"], json!("lane"));
    assert_eq!(root["compactSidebar"], json!(false));
    assert_eq!(root["disabled_mcps"], json!(["unrelated-mcp"]));
    assert_eq!(
        root["agents"]["reviewer"]["permission"]["read"],
        json!("allow")
    );
    assert_eq!(
        root["presets"]["keep"]["agents"]["oracle"]["mcps"],
        json!(["context7"]),
        "other preset untouched"
    );

    h.shutdown().await;
}

#[tokio::test]
async fn slim_agent_config_flat_layout_with_extras_only_agent() {
    let h = start().await;
    seed_slim(
        &h,
        json!({
            "shared": {
                "agents": {
                    "reviewer": { "mcps": ["codegraph"], "permission": { "bash": { "*": "allow" } } }
                }
            }
        }),
    );

    let group = slim_group(
        "worker",
        None,
        Some(json!({
            "reviewer": { "temperature": 0.3 },
            "oracle": { "maxSteps": 9 }
        })),
    );
    let response = h.save(group).await;
    assert_eq!(
        response.status(),
        200,
        "save body: {:?}",
        response.text().await
    );
    let response = h.switch(GROUP_ID).await;
    assert_eq!(
        response.status(),
        200,
        "switch body: {:?}",
        response.text().await
    );

    let root = slim_root(&h);
    let own = &root["presets"]["worker"];
    // Flat layout: agent entries directly under the preset key; no extends, no agents sub-object.
    assert!(own.get("extends").is_none(), "no extends in flat layout");
    assert!(
        own.get("agents").is_none(),
        "no agents sub-object in flat layout"
    );
    assert_eq!(own["reviewer"]["model"], json!("acme/fast"));
    assert_eq!(own["reviewer"]["temperature"], json!(0.3));
    assert_eq!(own["oracle"]["maxSteps"], json!(9));
    assert!(
        own["oracle"].get("model").is_none(),
        "extras-only agent must not invent a model"
    );
    // Shared base and root state never receive the group's extras.
    assert_eq!(
        root["presets"]["shared"]["agents"]["reviewer"]["permission"]["bash"]["*"],
        json!("allow")
    );
    assert!(root["presets"]["shared"]["agents"]["reviewer"]
        .get("temperature")
        .is_none());
    assert_eq!(root["preset"], json!("worker"));
    assert_eq!(root["disabled_mcps"], json!(["unrelated-mcp"]));

    h.shutdown().await;
}

#[tokio::test]
async fn slim_agent_config_stale_keys_removed_on_resave() {
    let h = start().await;
    seed_slim(&h, json!({}));

    let first = slim_group(
        "lane",
        None,
        Some(json!({ "reviewer": { "temperature": 0.7, "maxSteps": 5 } })),
    );
    assert_eq!(h.save(first).await.status(), 200);
    assert_eq!(
        slim_root(&h)["presets"]["lane"]["reviewer"]["maxSteps"],
        json!(5)
    );

    // Second save drops maxSteps; the previous extras map drives stale-key removal.
    let second = slim_group(
        "lane",
        None,
        Some(json!({ "reviewer": { "temperature": 0.9 } })),
    );
    assert_eq!(h.save(second).await.status(), 200);

    let reviewer = &slim_root(&h)["presets"]["lane"]["reviewer"];
    assert_eq!(reviewer["temperature"], json!(0.9));
    assert!(
        reviewer.get("maxSteps").is_none(),
        "removed extras key must not linger: {reviewer}"
    );
    assert_eq!(
        reviewer["model"],
        json!("acme/fast"),
        "binding survives resave"
    );

    h.shutdown().await;
}

#[tokio::test]
async fn slim_agent_config_model_and_variant_take_precedence_over_binding() {
    // extras win: preset < binding < extras
    let h = start().await;
    seed_slim(&h, json!({ "lane": {} }));

    // binding sets acme/fast; extras overrides model to acme/new and adds a variant
    let group = slim_group(
        "lane",
        None,
        Some(
            json!({ "reviewer": { "model": "acme/new", "variant": "turbo", "temperature": 0.5 } }),
        ),
    );
    let response = h.save(group).await;
    assert_eq!(
        response.status(),
        200,
        "extras with model/variant must be accepted: {:?}",
        response.text().await
    );
    let response = h.switch(GROUP_ID).await;
    assert_eq!(response.status(), 200, "switch failed");

    let root = slim_root(&h);
    let reviewer = &root["presets"]["lane"]["reviewer"];
    // extras model/variant win over the binding's acme/fast / no variant
    assert_eq!(
        reviewer["model"],
        json!("acme/new"),
        "extras model must win"
    );
    assert_eq!(
        reviewer["variant"],
        json!("turbo"),
        "extras variant must win"
    );
    assert_eq!(reviewer["temperature"], json!(0.5));

    h.shutdown().await;
}
