//! Focused socket-level coverage for the owner-injected `LoggingService` on the
//! management HTTP surface. The same `Arc<LoggingService>` is injected through
//! `OwnerHooks.logging`; no global install or native code is involved.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use mom_core::logging::{LogType, LoggingService};
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::OwnerHooks;
use reqwest::{Client, Response};
use serde_json::{json, Value};

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    service: Option<Arc<LoggingService>>,
    cookie: String,
    client: Client,
    origin: String,
}

impl Harness {
    async fn shutdown(mut self) {
        // Listener first, then the owned logging worker: join guarantees no
        // detached `mom-local-logs` thread outlives the harness.
        self.listener.shutdown().await.unwrap();
        if let Some(service) = &self.service {
            service.shutdown(Duration::from_secs(2)).unwrap();
            service.join_shutdown().unwrap();
        }
    }

    fn url(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.origin)
    }

    async fn get(&self, suffix: &str) -> Response {
        self.client
            .get(self.url(suffix))
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .header("origin", &self.origin)
            .send()
            .await
            .unwrap()
    }

    async fn put(&self, suffix: &str, body: Value) -> Response {
        self.client
            .put(self.url(suffix))
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .header("origin", &self.origin)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn post(&self, suffix: &str, body: Value) -> Response {
        self.client
            .post(self.url(suffix))
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .header("origin", &self.origin)
            .json(&body)
            .send()
            .await
            .unwrap()
    }
}

async fn start(with_logging: bool) -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let service = with_logging.then(|| LoggingService::new(&paths));
    let hooks = OwnerHooks {
        logging: service.clone(),
        auth_mode: mom_http::server::AuthMode::Browser,
        ..Default::default()
    };
    let listener = Listener::bind_with_hooks(
        0,
        paths.clone(),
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
    let body: Value = pairing.json().await.unwrap();
    assert!(
        body["data"]["token"].is_null(),
        "token must not appear in body"
    );
    let cookie = cookie_hdr.split(';').next().unwrap().trim().to_owned();
    Harness {
        _home: home,
        listener,
        service,
        cookie,
        client,
        origin,
    }
}

#[tokio::test]
async fn unauthenticated_logging_get_is_rejected() {
    let harness = start(true).await;
    let response = harness
        .client
        .get(harness.url("/api/v1/logging"))
        .header("origin", &harness.origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    harness.shutdown().await;
}

#[tokio::test]
async fn get_logging_state_matches_owner_handle() {
    let harness = start(true).await;
    let service = harness.service.as_ref().unwrap();

    let response = harness.get("/api/v1/logging").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    let data = &body["data"];
    let expected = service.state();
    assert_eq!(data["enabled"], json!(expected.enabled));
    assert_eq!(data["recording"], json!(expected.recording));
    assert_eq!(data["directory"], json!(expected.directory));
    assert_eq!(data["droppedRecords"], json!(expected.dropped_records));
    assert_eq!(data["error"], json!(expected.error));
    assert_eq!(data["enabled"], json!(false), "fresh config defaults off");
    harness.shutdown().await;
}

#[tokio::test]
async fn put_enabled_persists_and_same_handle_observes_it() {
    let harness = start(true).await;
    let service = harness.service.as_ref().unwrap();
    let config_file = ConfigPaths::for_home(harness._home.path()).config_file();

    let response = harness
        .put("/api/v1/logging", json!({ "enabled": true }))
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["enabled"], json!(true));

    assert!(service.state().enabled, "injected handle sees the mutation");
    assert!(service.state().recording);
    let persisted: Value = serde_json::from_slice(&fs::read(&config_file).unwrap()).unwrap();
    assert_eq!(persisted["state"]["loggingEnabled"], json!(true));

    let reread = harness.get("/api/v1/logging").await;
    assert_eq!(reread.status(), 200);
    let reread: Value = reread.json().await.unwrap();
    assert_eq!(reread["data"]["enabled"], json!(true));
    harness.shutdown().await;
}

#[tokio::test]
async fn post_query_returns_safe_bounded_dto() {
    let harness = start(true).await;
    let service = harness.service.as_ref().unwrap();
    service.set_enabled(true).unwrap();
    service
        .operation(LogType::Logging, "logging_enabled")
        .finish(&Ok::<(), mom_core::error::AppError>(()));

    let response = harness
        .post("/api/v1/logging/query", json!({ "limit": 10 }))
        .await;
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["ok"], json!(true));
    let data = &body["data"];
    let mut keys: Vec<&str> = data
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["invalidLines", "nextCursor", "records"]);
    let records = data["records"].as_array().unwrap();
    assert!(records.len() <= 10, "limit is honored");
    assert!(!records.is_empty(), "seeded record is queryable");
    let record = &records[0];
    assert_eq!(record["event"], json!("logging_enabled"));
    assert_eq!(record["status"], json!("success"));
    assert_eq!(record["type"], json!("logging"));
    assert_eq!(record["message"], json!("Operation completed"));
    assert_eq!(record["errorCode"], Value::Null);
    let mut record_keys: Vec<&str> = record
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    record_keys.sort_unstable();
    assert_eq!(
        record_keys,
        [
            "context",
            "durationMs",
            "errorCode",
            "event",
            "message",
            "operationId",
            "schemaVersion",
            "sequence",
            "sessionId",
            "status",
            "timestamp",
            "type",
        ],
        "no untrusted or unknown fields leak through the DTO"
    );
    assert!(!text.contains("canary"));
    harness.shutdown().await;
}

#[tokio::test]
async fn post_clear_removes_records() {
    let harness = start(true).await;
    let service = harness.service.as_ref().unwrap();
    service.set_enabled(true).unwrap();
    service
        .operation(LogType::Logging, "logging_enabled")
        .finish(&Ok::<(), mom_core::error::AppError>(()));

    let before = harness
        .post("/api/v1/logging/query", json!({ "limit": 10 }))
        .await;
    let before: Value = before.json().await.unwrap();
    assert!(!before["data"]["records"].as_array().unwrap().is_empty());

    let response = harness.post("/api/v1/logging/clear", json!({})).await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));

    let after = harness
        .post("/api/v1/logging/query", json!({ "limit": 10 }))
        .await;
    let after: Value = after.json().await.unwrap();
    assert!(after["data"]["records"].as_array().unwrap().is_empty());
    harness.shutdown().await;
}

#[tokio::test]
async fn malformed_put_is_rejected_before_writes() {
    let harness = start(true).await;
    let service = harness.service.as_ref().unwrap();
    let config_file = ConfigPaths::for_home(harness._home.path()).config_file();
    let before = fs::read(&config_file).ok();

    let response = harness
        .put(
            "/api/v1/logging",
            json!({ "enabled": true, "unexpected": 1 }),
        )
        .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));

    assert!(!service.state().enabled, "no state change");
    assert_eq!(fs::read(&config_file).ok(), before, "no config write");
    harness.shutdown().await;
}

#[tokio::test]
async fn missing_logging_returns_explicit_unsupported() {
    let harness = start(false).await;

    let get = harness.get("/api/v1/logging").await;
    assert_eq!(get.status(), 503);
    let get: Value = get.json().await.unwrap();
    assert_eq!(get["error"]["code"], json!("unsupported_capability"));

    let put = harness
        .put("/api/v1/logging", json!({ "enabled": true }))
        .await;
    assert_eq!(put.status(), 503);
    let put: Value = put.json().await.unwrap();
    assert_eq!(put["error"]["code"], json!("unsupported_capability"));
    assert_eq!(put["outcome"]["disposition"], json!("not_dispatched"));

    let query = harness
        .post("/api/v1/logging/query", json!({ "limit": 10 }))
        .await;
    assert_eq!(query.status(), 503);
    let query: Value = query.json().await.unwrap();
    assert_eq!(query["error"]["code"], json!("unsupported_capability"));

    let clear = harness.post("/api/v1/logging/clear", json!({})).await;
    assert_eq!(clear.status(), 503);
    let clear: Value = clear.json().await.unwrap();
    assert_eq!(clear["error"]["code"], json!("unsupported_capability"));
    assert_eq!(clear["outcome"]["disposition"], json!("not_dispatched"));
    harness.shutdown().await;
}
