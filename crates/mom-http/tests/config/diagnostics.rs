//! Focused HTTP coverage for the diagnostic routes.
//!
//! R-015: shared resolver across all three routes; explicit persisted/live distinction.
//!
//! All three routes (check, doctor, status) construct a fresh TargetRuntime from
//! persisted disk state using the same registration_path() rule.  check stops
//! there (snapshot only, no network).  doctor and status go further and probe
//! the live OpenCode connection via service_status().
//!
//! registration_path() logic (absolute XDG_STATE_HOME / relative-fallback / absent-fallback)
//! is covered by the unit test in mom-core::opencode::target::tests.  These
//! HTTP tests cover route shape, the persisted-only vs probe distinction, and
//! auth rejection; they do not mutate process env.

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::Client;
use serde_json::{json, Value};

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    cookie: String,
    client: Client,
    origin: String,
}

impl Harness {
    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}{path}", self.origin))
            .header("origin", &self.origin)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
    }

    fn get_no_auth(&self, path: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}{path}", self.origin))
            .header("origin", &self.origin)
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
    }
}

async fn start() -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    // Seed a minimal valid config so all diagnostic routes pass validation.
    let config = paths.config_file();
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();

    let listener = Listener::bind(0, paths).await.unwrap();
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

// ── check: persisted selection only, no live network probe ───────────────────

#[tokio::test]
async fn check_returns_valid_and_no_opencode_field() {
    // check stops at snapshot(); the response must not carry a live opencode probe.
    let harness = start().await;
    let body: Value = harness
        .get("/api/v1/config/check")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true, "{body}");
    assert!(body["data"]["valid"].as_bool().unwrap_or(false), "{body}");
    assert!(
        body["data"].get("opencode").is_none(),
        "check must not include a live opencode probe: {body}"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn check_shape_contains_expected_summary_fields() {
    let harness = start().await;
    let body: Value = harness
        .get("/api/v1/config/check")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true, "{body}");
    let data = &body["data"];
    // All six summary keys must be present.
    for key in [
        "valid",
        "groups",
        "projects",
        "missingOptionalSources",
        "unverifiedExternalModels",
        "unverifiedAgentTargets",
    ] {
        assert!(data.get(key).is_some(), "check missing field {key}: {body}");
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn check_requires_auth() {
    let harness = start().await;
    let response = harness
        .get_no_auth("/api/v1/config/check")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    harness.shutdown().await;
}

// ── doctor: persisted selection + live network probe ─────────────────────────

#[tokio::test]
async fn doctor_returns_ok_and_carries_opencode_field() {
    // doctor calls service_status(); the response must include an opencode object
    // (connected:false when no service is running, which is expected here).
    let harness = start().await;
    let body: Value = harness
        .get("/api/v1/doctor")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true, "{body}");
    let data = &body["data"];
    assert!(
        data.get("opencode").is_some(),
        "doctor must include the opencode probe result: {body}"
    );
    // No service running: must report connected:false, not error out entirely.
    assert_eq!(data["opencode"]["connected"], false, "{body}");
    // Target mode must be reported.
    assert!(
        data["opencode"]["target"]["mode"].as_str().is_some(),
        "{body}"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn doctor_requires_auth() {
    let harness = start().await;
    let response = harness.get_no_auth("/api/v1/doctor").send().await.unwrap();
    assert_eq!(response.status(), 401);
    harness.shutdown().await;
}

// ── status: persisted selection + live network probe ─────────────────────────

#[tokio::test]
async fn status_returns_ok_and_carries_opencode_field() {
    let harness = start().await;
    let body: Value = harness
        .get("/api/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["ok"], true, "{body}");
    let data = &body["data"];
    assert!(
        data.get("opencode").is_some(),
        "status must include the opencode probe result: {body}"
    );
    assert_eq!(data["opencode"]["connected"], false, "{body}");
    harness.shutdown().await;
}

#[tokio::test]
async fn status_requires_auth() {
    let harness = start().await;
    let response = harness.get_no_auth("/api/v1/status").send().await.unwrap();
    assert_eq!(response.status(), 401);
    harness.shutdown().await;
}
