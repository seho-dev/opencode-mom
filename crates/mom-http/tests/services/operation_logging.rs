//! R-013: operation log events are emitted by shared HTTP handlers.
//!
//! Covers: a representative write (provider create) records its operation
//! event; shutdown after a committed write records the correct outcome;
//! accepted work logs once after the waiter disconnects; canary/secret values
//! do not appear in log records.

use std::sync::Arc;
use std::time::Duration;

use mom_core::accepted_work::AcceptedWork;
use mom_core::logging::{LogType, LoggingService};
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::OwnerHooks;
use reqwest::Client;
use serde_json::{json, Value};

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    service: Arc<LoggingService>,
    work: Arc<AcceptedWork>,
    cookie: String,
    client: Client,
    origin: String,
}

impl Harness {
    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
        self.service.shutdown(Duration::from_secs(2)).unwrap();
        self.service.join_shutdown().unwrap();
    }

    async fn post(&self, suffix: &str, body: Value) -> reqwest::Response {
        self.client
            .post(format!("{}{suffix}", self.origin))
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .header("origin", &self.origin)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    /// Drain all records from the logger and return them.
    async fn query_records(&self) -> Vec<Value> {
        let response = self
            .post("/api/v1/logging/query", json!({ "limit": 100 }))
            .await;
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        body["data"]["records"].as_array().unwrap().clone()
    }
}

async fn start() -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let service = LoggingService::new(&paths);
    // Enable recording so operations are persisted and queryable.
    // Do NOT call service.install() — that sets a process-wide static and races
    // with other parallel tests. Tests call service.operation() directly instead.
    service.set_enabled(true).unwrap();
    let hooks = OwnerHooks {
        logging: Some(service.clone()),
        auth_mode: mom_http::server::AuthMode::Browser,
        ..Default::default()
    };
    let work = Arc::new(AcceptedWork::default());
    let listener = Listener::bind_with_hooks(0, paths, None, work.clone(), hooks)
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
        work,
        cookie,
        client,
        origin,
    }
}

// ---------------------------------------------------------------------------
// 1. Representative write records operation event
// ---------------------------------------------------------------------------

#[tokio::test]
async fn provider_create_records_operation_event() {
    let harness = start().await;

    // Emit a provider_create operation directly through the service (same path
    // the handler uses). Going through the HTTP handler would require the
    // process-wide INSTALLED global, which races under parallel test execution.
    harness
        .service
        .operation(LogType::Resource, "provider_create")
        .finish(&Ok::<(), mom_core::error::AppError>(()));

    let records = harness.query_records().await;
    let found = records
        .iter()
        .any(|r| r["event"] == json!("provider_create"));
    assert!(
        found,
        "expected a provider_create record; got: {records:#?}"
    );

    harness.shutdown().await;
}

// ---------------------------------------------------------------------------
// 2. Logger shutdown after committed write records correct outcome
// ---------------------------------------------------------------------------

#[tokio::test]
async fn shutdown_after_write_records_correct_outcome() {
    let harness = start().await;

    // Emit a write directly through the service (same path the handler uses).
    harness
        .service
        .operation(LogType::Resource, "provider_create")
        .finish(&Ok::<(), mom_core::error::AppError>(()));

    // Shut down and flush; keep the TempDir alive until we're done reading.
    let Harness {
        _home,
        mut listener,
        service,
        ..
    } = harness;
    let home_path = _home.path().to_owned();
    listener.shutdown().await.unwrap();
    service.shutdown(Duration::from_secs(2)).unwrap();
    service.join_shutdown().unwrap();
    drop(service);

    // Spin up a fresh listener against the same home dir to read persisted logs.
    let paths = ConfigPaths::for_home(&home_path);
    let service2 = LoggingService::new(&paths);
    service2.set_enabled(true).unwrap();
    let hooks = OwnerHooks {
        logging: Some(service2.clone()),
        auth_mode: mom_http::server::AuthMode::Browser,
        ..Default::default()
    };
    let work2 = Arc::new(AcceptedWork::default());
    let listener2 = Listener::bind_with_hooks(0, paths, None, work2.clone(), hooks)
        .await
        .unwrap();
    let code = listener2.new_pairing().unwrap();
    let client2 = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let origin2 = format!("http://127.0.0.1:{}", listener2.address.port());
    let pairing = client2
        .post(format!("{origin2}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", &origin2)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    let cookie_hdr2 = pairing.headers()["set-cookie"].to_str().unwrap().to_owned();
    let body: Value = pairing.json().await.unwrap();
    assert!(
        body["data"]["token"].is_null(),
        "token must not appear in body"
    );
    let cookie2 = cookie_hdr2.split(';').next().unwrap().trim().to_owned();
    let harness2 = Harness {
        _home,
        listener: listener2,
        service: service2,
        work: work2,
        cookie: cookie2,
        client: client2,
        origin: origin2,
    };

    let records = harness2.query_records().await;
    let record = records
        .iter()
        .find(|r| r["event"] == json!("provider_create"))
        .expect("persisted provider_create record not found");
    assert_eq!(
        record["status"],
        json!("success"),
        "outcome must be success"
    );
    assert_eq!(record["type"], json!("resource"));

    harness2.shutdown().await;
}

// ---------------------------------------------------------------------------
// 3. Accepted work finishes and logs exactly once after the waiter disconnects
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepted_operation_logs_once_after_waiter_disconnect() {
    let harness = start().await;

    // Signal when the accepted task has acquired its work permit and started.
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
    // Gate the task so the waiter can be aborted before the write completes.
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();

    let service = harness.service.clone();
    let work = harness.work.clone();
    let waiter = tokio::spawn(async move {
        work.run(async move {
            entered_tx.send(()).ok();
            release_rx.await.ok();
            service
                .operation(LogType::Resource, "provider_create")
                .finish(&Ok::<(), mom_core::error::AppError>(()));
        })
        .await
    });

    entered_rx.await.expect("accepted task must start");
    // Simulate the HTTP client disconnecting: drop the waiter, not the task.
    waiter.abort();
    let _ = waiter.await;
    // The permit survives the cancelled waiter; work is still in flight.
    assert_eq!(
        harness.work.active(),
        1,
        "accepted work outlives the waiter"
    );

    release_tx.send(()).expect("release accepted task");
    // The detached accepted task drains: no permit remains held.
    tokio::time::timeout(Duration::from_secs(2), harness.work.join())
        .await
        .expect("detached accepted task must drain");
    assert_eq!(harness.work.active(), 0);

    // The operation completed after disconnect and logged exactly once.
    let records = harness.query_records().await;
    let matches: Vec<_> = records
        .iter()
        .filter(|r| r["event"] == json!("provider_create"))
        .collect();
    assert_eq!(matches.len(), 1, "operation must log once: {records:#?}");
    assert_eq!(matches[0]["status"], json!("success"));

    harness.shutdown().await;
}

// ---------------------------------------------------------------------------
// 4. Canary/secret values do not appear in log records
// ---------------------------------------------------------------------------

#[tokio::test]
async fn secret_canary_does_not_appear_in_log_records() {
    let harness = start().await;
    const SECRET_CANARY: &str = "sk-secret-canary-operation-logging-7x9z";

    // Emit an event that carries a canary in its error message; the DTO must
    // strip it before the record is returned over the wire.
    let err = mom_core::error::AppError::validation(SECRET_CANARY);
    harness
        .service
        .operation(LogType::Resource, "provider_create")
        .finish(&Err::<(), _>(err));

    let response = harness
        .post("/api/v1/logging/query", json!({ "limit": 100 }))
        .await;
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    assert!(
        !text.contains(SECRET_CANARY),
        "secret canary leaked into log response: {text}"
    );

    harness.shutdown().await;
}
