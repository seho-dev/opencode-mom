//! Socket-level coverage for the owner-injected target setter hook on
//! `PUT /api/v1/opencode/target`. The hook boundary is the only thing under
//! test here: no real service target or native code is involved.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mom_core::error::{AppError, ErrorCode, MutationDisposition};
use mom_core::models::AppPreferences;
use mom_core::opencode::target::OpenCodeServiceStatus;
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::{OwnerHooks, PreferencesSaver, TargetSetter};
use reqwest::{Client, Response};
use serde_json::{json, Value};

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    /// `name=value` cookie pair extracted from the pairing Set-Cookie header.
    cookie: String,
    client: Client,
    origin: String,
}

async fn start(mut hooks: OwnerHooks) -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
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
    let body: Value = pairing.json().await.unwrap();
    assert!(body["data"]["token"].is_null());
    let cookie = cookie_hdr.split(';').next().unwrap().trim().to_owned();
    Harness {
        _home: home,
        listener,
        cookie,
        client,
        origin,
    }
}

impl Harness {
    fn put(&self, body: Value) -> reqwest::RequestBuilder {
        self.client
            .put(format!("{}/api/v1/opencode/target", self.origin))
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .header("origin", &self.origin)
            .json(&body)
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
    }
}

fn status(url: &str, has_password: bool) -> OpenCodeServiceStatus {
    OpenCodeServiceStatus {
        target: mom_core::opencode::target::OpenCodeServiceTarget {
            mode: "explicit".to_owned(),
            url: Some(url.to_owned()),
            has_password,
        },
        connected: false,
        url: Some(url.to_owned()),
        pid: None,
        version: None,
        error: None,
    }
}

type SeenCalls = Arc<Mutex<Vec<(Option<String>, Option<String>)>>>;
type HookFactory = (Arc<AtomicUsize>, SeenCalls, TargetSetter);

fn hook_factory() -> HookFactory {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let counter = calls.clone();
    let recorded = seen.clone();
    let setter: TargetSetter = Arc::new(move |url, password| {
        counter.fetch_add(1, Ordering::SeqCst);
        recorded
            .lock()
            .unwrap()
            .push((url.clone(), password.clone()));
        Ok(status(
            url.as_deref().unwrap_or("http://127.0.0.1:1"),
            password.is_some(),
        ))
    });
    (calls, seen, setter)
}

fn hooks_with(setter: TargetSetter) -> OwnerHooks {
    OwnerHooks {
        target_setter: Some(setter),
        ..Default::default()
    }
}

#[tokio::test]
async fn unauthenticated_target_put_never_calls_hook() {
    let (calls, seen, setter) = hook_factory();
    let harness = start(hooks_with(setter)).await;

    let response: Response = harness
        .client
        .put(format!("{}/api/v1/opencode/target", harness.origin))
        .header("origin", &harness.origin)
        .json(&json!({ "url": "http://127.0.0.1:9", "password": null }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 401);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(seen.lock().unwrap().is_empty());
    harness.shutdown().await;
}

#[tokio::test]
async fn malformed_json_target_put_never_calls_hook() {
    let (calls, seen, setter) = hook_factory();
    let harness = start(hooks_with(setter)).await;

    let response = harness
        .client
        .put(format!("{}/api/v1/opencode/target", harness.origin))
        .header("cookie", &harness.cookie)
        .header("x-mom-session", "1")
        .header("origin", &harness.origin)
        .header("content-type", "application/json")
        .body("{not-json-canary")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert!(!body.to_string().contains("not-json-canary"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(seen.lock().unwrap().is_empty());
    harness.shutdown().await;
}

#[tokio::test]
async fn authenticated_target_put_injects_exact_url_and_password() {
    let (calls, seen, setter) = hook_factory();
    let harness = start(hooks_with(setter)).await;

    let response = harness
        .put(json!({
            "url": "http://127.0.0.1:4321",
            "password": "private-password-canary"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["target"]["mode"], json!("explicit"));
    assert_eq!(
        body["data"]["target"]["url"],
        json!("http://127.0.0.1:4321")
    );
    assert_eq!(body["data"]["target"]["hasPassword"], json!(true));
    assert!(!body.to_string().contains("private-password-canary"));

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![(
            Some("http://127.0.0.1:4321".to_owned()),
            Some("private-password-canary".to_owned())
        )]
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn missing_target_setter_returns_typed_unsupported_capability_without_publication() {
    let harness = start(OwnerHooks::default()).await;

    let response = harness
        .put(json!({ "url": "http://127.0.0.1:4321", "password": null }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 503);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("unsupported_capability"));
    assert_eq!(
        body["outcome"]["disposition"],
        json!("not_dispatched"),
        "no hook means no publication was attempted: {body}"
    );
    assert_eq!(
        body["error"]["message"],
        json!("Target changes unavailable")
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn authenticated_preferences_put_injects_exact_preferences() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let counter = calls.clone();
    let recorded = seen.clone();
    let saver: PreferencesSaver = Arc::new(move |preferences| {
        counter.fetch_add(1, Ordering::SeqCst);
        recorded.lock().unwrap().push(preferences);
        Ok(())
    });
    let harness = start(OwnerHooks {
        preferences_saver: Some(saver),
        ..Default::default()
    })
    .await;

    let response = harness
        .client
        .put(format!("{}/api/v1/preferences", harness.origin))
        .header("cookie", &harness.cookie)
        .header("x-mom-session", "1")
        .header("origin", &harness.origin)
        .json(&json!({
            "theme": "light",
            "locale": "zh",
            "defaultPlugin": "omo"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let expected = serde_json::from_value::<AppPreferences>(json!({
            "theme": "light",
            "locale": "zh",
            "defaultPlugin": "omo"
        }))
        .unwrap();
        assert_eq!(seen[0], expected);
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn target_setter_busy_precommit_is_typed_not_dispatched_and_redacts_password() {
    let setter: TargetSetter = Arc::new(|_url, _password| {
        let mut error = AppError::new(ErrorCode::Busy, "private-busy-detail-canary");
        error = error.with_outcome(MutationDisposition::NotDispatched);
        Err(error)
    });
    let harness = start(hooks_with(setter)).await;

    let response = harness
        .put(json!({
            "url": "http://127.0.0.1:4321",
            "password": "private-password-canary"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 409);
    let text = response.text().await.unwrap();
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("busy"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert!(
        !text.contains("private-password-canary") && !text.contains("private-busy-detail-canary"),
        "response leaked private data: {text}"
    );
    harness.shutdown().await;
}
