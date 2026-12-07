//! Focused socket-level coverage for the read-only `/api/v1/app/*` routes.
//! The version must come from the parent application manifest (the one the
//! release is cut from), not the `mom-http` crate version. No release API call
//! is made here: the update route is checked only at the auth boundary.

use std::sync::Arc;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::OwnerHooks;
use reqwest::{Client, Response};
use serde_json::{json, Value};

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    cookie: String,
    client: Client,
    origin: String,
}

impl Harness {
    fn get(&self, suffix: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}{suffix}", self.origin))
            .header("origin", &self.origin)
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
    }
}

async fn start() -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let listener = Listener::bind_with_hooks(
        0,
        paths,
        None,
        Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        OwnerHooks {
            auth_mode: mom_http::server::AuthMode::Browser,
            ..OwnerHooks::default()
        },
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
    let body: Value = pairing.json().await.unwrap();
    assert!(
        body["data"]["token"].is_null(),
        "token must not appear in body"
    );
    let cookie = cookie_hdr.split(';').next().unwrap().trim().to_owned();
    Harness {
        _home: home,
        listener,
        cookie,
        client,
        origin,
    }
}

/// Same source the build script reads, so a version bump cannot silently
/// desynchronize the assertion from the compiled-in value.
fn parent_version() -> String {
    let manifest =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/Cargo.toml");
    let text = std::fs::read_to_string(manifest).unwrap();
    text.lines()
        .find_map(|line| line.trim().strip_prefix("version = "))
        .expect("parent application version")
        .trim_matches('"')
        .to_owned()
}

#[tokio::test]
async fn authenticated_app_info_returns_parent_version_and_stable_platform() {
    let harness = start().await;

    let response: Response = harness
        .get("/api/v1/app/info")
        .header("cookie", &harness.cookie)
        .header("x-mom-session", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));

    let data = &body["data"];
    let version = parent_version();
    assert_eq!(data["version"], json!(version));
    assert_ne!(
        data["version"],
        json!("0.1.0"),
        "must not use the crate version"
    );

    let expected = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        "linux" => "linux",
        _ => "other",
    };
    assert_eq!(data["platform"], json!(expected));

    let mut keys: Vec<&str> = data
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["platform", "version"], "stable AppInfo DTO");
    harness.shutdown().await;
}

#[tokio::test]
async fn unauthenticated_app_info_is_rejected() {
    let harness = start().await;

    let response = harness.get("/api/v1/app/info").send().await.unwrap();
    assert_eq!(response.status(), 401);
    harness.shutdown().await;
}

#[tokio::test]
async fn unauthenticated_app_update_is_rejected_before_network() {
    let harness = start().await;

    // The 401 is returned by the auth layer before the handler runs (no
    // update DTO in the body), so no GitHub release request is attempted.
    let response = harness.get("/api/v1/app/update").send().await.unwrap();
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("unauthenticated"));
    assert!(body.get("data").is_none(), "handler must not run");
    harness.shutdown().await;
}
