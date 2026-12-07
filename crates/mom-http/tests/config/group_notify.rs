//! Loopback coverage for the owner-injected group-switch notification hook.
//! Only the hook boundary is under test: no real Tauri emitter is involved.

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::OwnerHooks;
use reqwest::Client;
use serde_json::{json, Value};

const ALPHA: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const BETA: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

type Notifications = Arc<Mutex<Vec<Option<String>>>>;

fn seed_document() -> Value {
    json!({
        "$schema": "https://opencode.ai/config.json",
        "providers": {
            "acme": {
                "package": "@pkg/notify-canary",
                "settings": { "apiKey": "sk-notify-canary", "baseURL": "https://notify.example.test" },
                "models": { "fast": { "name": "Fast" } }
            }
        },
        "agents": { "reviewer": { "model": "acme/old" } }
    })
}

fn seed_opencode(paths: &ConfigPaths) {
    let path = paths.opencode_file();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        serde_json::to_string_pretty(&seed_document()).unwrap(),
    )
    .unwrap();
}

fn group(id: &str, name: &str, enabled: bool) -> Value {
    json!({
        "id": id,
        "name": name,
        "description": "integration fixture",
        "type": "opencode",
        "openCodeAgentOverrides": [
            { "agentName": "reviewer", "modelRef": "acme/fast" }
        ],
        "slimAgentOverrides": null,
        "omoAgentOverrides": null,
        "omoCategoryMappings": null,
        "isEnabled": enabled,
        "updatedAt": "2026-11-17T00:00:00Z"
    })
}

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn pair(listener: &Listener, client: &Client) -> String {
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let code = listener.new_pairing().unwrap();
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
    cookie_hdr.split(';').next().unwrap().trim().to_owned()
}

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    cookie: String,
    client: Client,
    origin: String,
}

async fn start(hooks_for: impl FnOnce(&ConfigPaths) -> OwnerHooks) -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_opencode(&paths);
    let mut hooks = hooks_for(&paths);
    hooks.auth_mode = mom_http::server::AuthMode::Browser;
    let listener = Listener::bind_with_hooks(
        0,
        paths,
        None,
        Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        hooks,
    )
    .await
    .unwrap();
    let client = client();
    let cookie = pair(&listener, &client).await;
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    Harness {
        _home: home,
        listener,
        cookie,
        client,
        origin,
    }
}

impl Harness {
    fn post(&self, suffix: &str, body: Value) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}{suffix}", self.origin))
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .header("origin", &self.origin)
            .json(&body)
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
    }
}

async fn save(h: &Harness, id: &str, name: &str, enabled: bool) {
    let response = h
        .post(
            "/api/v1/groups/save",
            json!({ "group": group(id, name, enabled) }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "save {id}");
}

fn notifying_hooks(
    paths: &ConfigPaths,
    calls: Arc<AtomicUsize>,
    seen: Notifications,
) -> OwnerHooks {
    let paths = paths.clone();
    let counter = calls.clone();
    let recorded = seen.clone();
    let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        // Read the committed config, not the response: the hook must observe the
        // selected group already on disk.
        let config: Value =
            serde_json::from_slice(&fs::read(paths.config_file()).unwrap()).unwrap();
        recorded.lock().unwrap().push(
            config["state"]["selectedGroupID"]
                .as_str()
                .map(str::to_owned),
        );
    });
    OwnerHooks {
        group_switched: Some(hook),
        ..Default::default()
    }
}

#[tokio::test]
async fn successful_use_notifies_once_with_committed_selection() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen: Notifications = Arc::new(Mutex::new(Vec::new()));
    let (c, s) = (calls.clone(), seen.clone());
    let harness = start(|paths| notifying_hooks(paths, c, s)).await;
    save(&harness, ALPHA, "alpha", true).await;
    save(&harness, BETA, "beta", true).await;

    let response = harness
        .post("/api/v1/groups/use", json!({ "id": ALPHA }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(*seen.lock().unwrap(), vec![Some(ALPHA.to_owned())]);

    harness.shutdown().await;
}

#[tokio::test]
async fn invalid_rejected_and_unauthenticated_use_never_notifies() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen: Notifications = Arc::new(Mutex::new(Vec::new()));
    let (c, s) = (calls.clone(), seen.clone());
    let harness = start(|paths| notifying_hooks(paths, c, s)).await;
    save(&harness, ALPHA, "alpha", true).await;

    let response = harness
        .post("/api/v1/groups/use", json!({ "id": "not-a-uuid" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);

    save(&harness, BETA, "beta", true).await;
    save(&harness, BETA, "beta", false).await;
    let response = harness
        .post("/api/v1/groups/use", json!({ "id": BETA }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);

    let response = harness
        .client
        .post(format!("{}/api/v1/groups/use", harness.origin))
        .json(&json!({ "id": ALPHA }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(seen.lock().unwrap().is_empty());

    harness.shutdown().await;
}

#[tokio::test]
async fn portable_owner_without_notification_hook_still_switches() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_opencode(&paths);
    let mut listener = Listener::bind_with_owner(
        0,
        paths,
        None,
        Arc::new(mom_core::accepted_work::AcceptedWork::default()),
    )
    .await
    .unwrap();
    let client = client();
    let cookie = pair(&listener, &client).await;
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let post = |suffix: &str, body: Value| {
        client
            .post(format!("{origin}{suffix}"))
            .header("cookie", &cookie)
            .header("x-mom-session", "1")
            .header("origin", &origin)
            .json(&body)
    };

    let response = post(
        "/api/v1/groups/save",
        json!({ "group": group(ALPHA, "alpha", true) }),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(response.status(), 200);

    let response = post("/api/v1/groups/use", json!({ "id": ALPHA }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn panicking_notification_hook_keeps_applied_response_and_committed_config() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        panic!("injected notification failure");
    });
    let harness = start(move |_paths| OwnerHooks {
        group_switched: Some(hook),
        ..Default::default()
    })
    .await;
    save(&harness, ALPHA, "alpha", true).await;

    let response = harness
        .post("/api/v1/groups/use", json!({ "id": ALPHA }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let config: Value = serde_json::from_slice(
        &fs::read(ConfigPaths::for_home(harness._home.path()).config_file()).unwrap(),
    )
    .unwrap();
    assert_eq!(config["state"]["selectedGroupID"], json!(ALPHA));

    harness.shutdown().await;
}
