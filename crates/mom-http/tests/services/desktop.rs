//! Socket-level regression for the desktop capability router.
//!
//! Two boundaries are covered: the portable owner (no desktop hook) must
//! report the capability as false and answer every request with a typed
//! unsupported result, and an injected fake hook proves the exact operation
//! string and raw JSON payload (generation, answer, unknown fields) are
//! forwarded verbatim with the correct mutation outcome and admission
//! semantics. No real desktop/native code runs here.

use std::sync::{Arc, Mutex};

use mom_core::accepted_work::AcceptedWork;
use mom_core::error::{AppError, ErrorCode, MutationDisposition};
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::{DesktopOperation, OwnerHooks};
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

const MUTATIONS: &[&str] = &[
    "notifications/set-settings",
    "notifications/request-permission",
    "island/enable",
    "island/view",
    "island/send",
    "island/reply-permission",
    "island/reply-question",
    "island/cancel-question",
    "island/interrupt",
];

const READS: &[&str] = &[
    "notifications/settings",
    "notifications/permission",
    "island/state",
    "island/refresh",
    "island/messages",
];

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    token: String,
    client: Client,
    origin: String,
    work: Arc<AcceptedWork>,
}

async fn start(desktop: Option<DesktopOperation>) -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let work = Arc::new(AcceptedWork::default());
    let hooks = OwnerHooks {
        desktop_operation: desktop,
        ..Default::default()
    };
    let listener = Listener::bind_with_hooks(0, paths, None, work.clone(), hooks)
        .await
        .unwrap();
    // Desktop-style owners keep the secure default (browser pairing disabled),
    // so obtain a session token through the internal owner API instead.
    let token = listener.issue_token().unwrap();
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    Harness {
        _home: home,
        listener,
        token,
        client,
        origin,
        work,
    }
}

impl Harness {
    fn post(&self, operation: &str, body: Value) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}/api/v1/{}", self.origin, operation))
            .bearer_auth(&self.token)
            .header("origin", &self.origin)
            .json(&body)
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
    }
}

type SeenCalls = Arc<Mutex<Vec<(String, Value)>>>;

#[derive(Clone)]
enum Reply {
    Ok(Value),
    Err(AppError),
}

fn hook(reply: Reply) -> (DesktopOperation, SeenCalls) {
    let seen: SeenCalls = Arc::new(Mutex::new(Vec::new()));
    let recorder = seen.clone();
    let operation: DesktopOperation = Arc::new(move |op, body| {
        let recorder = recorder.clone();
        let reply = reply.clone();
        Box::pin(async move {
            recorder.lock().unwrap().push((op, body));
            match reply {
                Reply::Ok(value) => Ok(value),
                Reply::Err(error) => Err(error),
            }
        })
    });
    (operation, seen)
}

async fn assert_typed(body: Value, code: &str, disposition: Option<&str>, route: &str) {
    assert_eq!(body["ok"], json!(false), "{route}: {body}");
    assert_eq!(body["error"]["code"], json!(code), "{route}: {body}");
    match disposition {
        Some(want) => assert_eq!(
            body["outcome"]["disposition"],
            json!(want),
            "{route}: {body}"
        ),
        None => assert!(
            body.get("outcome").is_none(),
            "{route} must not report an outcome: {body}"
        ),
    }
}

#[tokio::test]
async fn portable_owner_reports_desktop_capabilities_false() {
    let harness = start(None).await;
    let response = harness
        .client
        .get(format!("{}/api/v1/capabilities", harness.origin))
        .bearer_auth(&harness.token)
        .header("origin", &harness.origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["notifications"], json!(false));
    assert_eq!(body["data"]["island"], json!(false));
    harness.shutdown().await;
}

#[tokio::test]
async fn portable_owner_mutations_are_typed_unsupported_not_dispatched() {
    let harness = start(None).await;
    for route in MUTATIONS {
        let response = harness.post(route, json!({})).send().await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{route}"
        );
        let body: Value = response.json().await.unwrap();
        assert_typed(
            body,
            "unsupported_capability",
            Some("not_dispatched"),
            route,
        )
        .await;
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn portable_owner_reads_are_unsupported_without_an_outcome() {
    let harness = start(None).await;
    for route in READS {
        let response = harness.post(route, json!({})).send().await.unwrap();
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{route}"
        );
        let body: Value = response.json().await.unwrap();
        assert_typed(body, "unsupported_capability", None, route).await;
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn desktop_owner_has_no_pairing_route() {
    let (operation, _seen) = hook(Reply::Ok(json!({"accepted": true})));
    let harness = start(Some(operation)).await;

    let response = harness
        .client
        .post(format!("{}/api/v1/pairing", harness.origin))
        .bearer_auth(&harness.token)
        .header("origin", &harness.origin)
        .json(&json!({ "code": "0".repeat(32) }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("not_found"));
    harness.shutdown().await;
}

#[tokio::test]
async fn desktop_owner_ignores_the_browser_local_marker() {
    let (operation, seen) = hook(Reply::Ok(json!({"accepted": true})));
    let harness = start(Some(operation)).await;

    let response = harness
        .client
        .post(format!("{}/api/v1/island/send", harness.origin))
        .header("x-mom-local", "1")
        .header("origin", &harness.origin)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_typed(
        response.json().await.unwrap(),
        "unauthenticated",
        Some("not_dispatched"),
        "local marker instead of a bearer token",
    )
    .await;
    assert!(
        seen.lock().unwrap().is_empty(),
        "the browser marker must never reach the desktop hook"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn desktop_mutations_rejected_by_auth_or_origin_are_not_dispatched() {
    let (operation, seen) = hook(Reply::Ok(json!({"accepted": true})));
    let harness = start(Some(operation)).await;

    let missing = harness
        .client
        .post(format!("{}/api/v1/island/send", harness.origin))
        .header("origin", &harness.origin)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
    assert_typed(
        missing.json().await.unwrap(),
        "unauthenticated",
        Some("not_dispatched"),
        "missing bearer",
    )
    .await;

    let wrong = harness
        .client
        .post(format!("{}/api/v1/island/send", harness.origin))
        .bearer_auth("not-a-session-token")
        .header("origin", &harness.origin)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    assert_typed(
        wrong.json().await.unwrap(),
        "unauthenticated",
        Some("not_dispatched"),
        "wrong bearer",
    )
    .await;

    let foreign = harness
        .client
        .post(format!("{}/api/v1/island/send", harness.origin))
        .bearer_auth(&harness.token)
        .header("origin", "https://evil.example")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);
    assert_typed(
        foreign.json().await.unwrap(),
        "forbidden",
        Some("not_dispatched"),
        "foreign origin",
    )
    .await;

    assert!(
        seen.lock().unwrap().is_empty(),
        "rejected requests must never reach the desktop hook"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn desktop_read_rejected_by_auth_has_no_outcome() {
    let (operation, seen) = hook(Reply::Ok(json!({"state": "ok"})));
    let harness = start(Some(operation)).await;

    let response = harness
        .client
        .post(format!("{}/api/v1/notifications/settings", harness.origin))
        .header("origin", &harness.origin)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_typed(
        response.json().await.unwrap(),
        "unauthenticated",
        None,
        "read missing bearer",
    )
    .await;
    assert!(seen.lock().unwrap().is_empty());
    harness.shutdown().await;
}

#[tokio::test]
async fn hook_receives_exact_operation_and_raw_generation_answer_payload() {
    let (operation, seen) = hook(Reply::Ok(json!({"accepted": true})));
    let harness = start(Some(operation)).await;

    let read = harness
        .post("island/state", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), StatusCode::OK);
    let read_body: Value = read.json().await.unwrap();
    assert_eq!(read_body["data"], json!({"accepted": true}));
    assert!(
        read_body.get("outcome").is_none(),
        "successful read has no outcome"
    );

    let payload = json!({
        "sessionId": "sess-9",
        "formId": "form-3",
        "answer": { "choice": "yes", "raw": 7 },
        "expectedConnectionGeneration": 42,
        "futureField": "pass-through-canary"
    });
    let response = harness
        .post("island/reply-question", payload.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"], json!({"accepted": true}));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));

    {
        let calls = seen.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "island/state");
        assert_eq!(calls[0].1, json!({}));
        assert_eq!(calls[1].0, "island/reply-question");
        assert_eq!(
            calls[1].1, payload,
            "generation, answer and unknown fields must reach the desktop owner verbatim"
        );
    }
    assert_eq!(
        harness.work.dispositions()[2],
        1,
        "one applied mutation recorded"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn hook_rejection_propagates_typed_error_without_automatic_retry() {
    let error = AppError::new(ErrorCode::ValidationFailed, "private-validation-canary")
        .with_outcome(MutationDisposition::NotDispatched);
    let (operation, seen) = hook(Reply::Err(error));
    let harness = start(Some(operation)).await;

    let response = harness
        .post(
            "island/send",
            json!({
                "sessionId": "s",
                "text": "private-payload-canary",
                "messageId": "m",
                "expectedConnectionGeneration": 1
            }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let text = response.text().await.unwrap();
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_typed(
        body,
        "validation_failed",
        Some("not_dispatched"),
        "hook rejection",
    )
    .await;
    assert!(
        !text.contains("private-payload-canary") && !text.contains("private-validation-canary"),
        "response leaked private data: {text}"
    );
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "a failed hook must not be retried"
    );
    assert_eq!(
        harness.work.dispositions()[0],
        1,
        "one not_dispatched mutation recorded"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn shutdown_closes_admission_before_the_desktop_hook_runs() {
    let (operation, seen) = hook(Reply::Ok(json!({"accepted": true})));
    let harness = start(Some(operation)).await;
    harness.work.close();

    let mutation = harness.post("island/send", json!({})).send().await.unwrap();
    assert_eq!(mutation.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_typed(
        mutation.json().await.unwrap(),
        "service_unavailable",
        Some("not_dispatched"),
        "mutation after shutdown",
    )
    .await;

    let read = harness
        .post("island/state", json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_typed(
        read.json().await.unwrap(),
        "service_unavailable",
        Some("not_dispatched"),
        "read after shutdown",
    )
    .await;

    assert!(
        seen.lock().unwrap().is_empty(),
        "closed admission must reject before reaching the desktop hook"
    );
    harness.shutdown().await;
}
