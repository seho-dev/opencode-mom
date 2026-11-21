#![forbid(unsafe_code)]

//! Focused integration tests for the cookie-based browser auth path.
//!
//! Each test spins up a real listener on a random loopback port and drives it
//! over HTTP with reqwest. No mocking; every assertion is at the wire level.

use std::sync::Arc;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::OwnerHooks;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

/// Build a client that never follows redirects and never uses a system proxy.
fn client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// Spin up a listener and return `(listener, client, origin)`.
async fn spawn() -> (Listener, Client, String) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    // Write minimal config so reads succeed.
    let cfg = home.path().join(".config/opencode-mom/config.json");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(&cfg, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();
    let listener = Listener::bind(0, paths).await.unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    (listener, client(), origin)
}

/// Pair and return `(cookie_pair, cookie_name, listener)`.
/// `cookie_pair` is the `name=value` portion of Set-Cookie.
async fn pair_cookie(listener: &Listener, client: &Client, origin: &str) -> (String, String) {
    let code = listener.owner.sessions.new_pairing().unwrap();
    let resp = client
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", origin)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let hdr = resp.headers()["set-cookie"].to_str().unwrap().to_owned();
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["data"], serde_json::Value::Object(Default::default()), "pairing response must not include a token field");
    let pair = hdr.split(';').next().unwrap().trim().to_owned();
    let name = pair.split('=').next().unwrap().to_owned();
    (pair, name)
}

// ── R-C01: GET without x-mom-session is rejected ─────────────────────────────

#[tokio::test]
async fn get_without_x_mom_session_header_is_rejected() {
    let (mut listener, client, origin) = spawn().await;
    let (cookie, _) = pair_cookie(&listener, &client, &origin).await;

    // Cookie present, Origin correct, but no x-mom-session header → 401.
    let resp = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("cookie", &cookie)
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    listener.shutdown().await.unwrap();
}

// ── R-C02: GET with wrong x-mom-session value is rejected ────────────────────

#[tokio::test]
async fn get_with_wrong_x_mom_session_value_is_rejected() {
    let (mut listener, client, origin) = spawn().await;
    let (cookie, _) = pair_cookie(&listener, &client, &origin).await;

    let resp = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("cookie", &cookie)
        .header("x-mom-session", "true") // wrong value
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    listener.shutdown().await.unwrap();
}

// ── R-C03: wrong origin rejected with cookie ──────────────────────────────────

#[tokio::test]
async fn wrong_origin_rejected_with_valid_cookie() {
    let (mut listener, client, origin) = spawn().await;
    let (cookie, _) = pair_cookie(&listener, &client, &origin).await;

    let resp = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    listener.shutdown().await.unwrap();
}

// ── R-C04: CORS not emitted on the pairing response ──────────────────────────

#[tokio::test]
async fn pairing_response_carries_no_cors_header() {
    let (mut listener, client, origin) = spawn().await;
    let code = listener.owner.sessions.new_pairing().unwrap();

    let resp = client
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", &origin)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(
        resp.headers()
            .get("access-control-allow-origin")
            .is_none(),
        "pairing response must not carry CORS header when Set-Cookie is present"
    );

    listener.shutdown().await.unwrap();
}

// ── R-C05: cookie name is port-scoped ────────────────────────────────────────

#[tokio::test]
async fn cookie_name_includes_listener_port() {
    let (mut listener, client, origin) = spawn().await;
    let port = listener.address.port();
    let (_, name) = pair_cookie(&listener, &client, &origin).await;
    assert_eq!(name, format!("mom-session-{port}"));
    listener.shutdown().await.unwrap();
}

// ── R-C06: two instances on different ports do not share cookies ─────────────

#[tokio::test]
async fn two_instances_have_distinct_cookie_names() {
    let (mut l1, client, origin1) = spawn().await;
    let (mut l2, _, origin2) = spawn().await;
    let (_, name1) = pair_cookie(&l1, &client, &origin1).await;
    let (_, name2) = pair_cookie(&l2, &client, &origin2).await;
    assert_ne!(name1, name2, "different ports must produce different cookie names");
    // Cookie from instance 1 must not authenticate against instance 2.
    let (cookie1, _) = pair_cookie(&l1, &client, &origin1).await;
    let resp = client
        .get(format!("{origin2}/api/v1/capabilities"))
        .header("cookie", &cookie1)
        .header("x-mom-session", "1")
        .header("origin", &origin2)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    l1.shutdown().await.unwrap();
    l2.shutdown().await.unwrap();
}

// ── R-C07: cookie expiry sent on logout ──────────────────────────────────────

#[tokio::test]
async fn logout_sends_expired_cookie_and_revokes_session() {
    let (mut listener, client, origin) = spawn().await;
    let (cookie, _) = pair_cookie(&listener, &client, &origin).await;

    let logout = client
        .post(format!("{origin}/api/v1/session"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::OK);
    let expired = logout.headers()["set-cookie"].to_str().unwrap();
    assert!(expired.contains("Max-Age=0"), "logout must expire the cookie: {expired}");

    // Session is now revoked.
    let resp = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    listener.shutdown().await.unwrap();
}

// ── R-C08: x-mom-session required on mutations too ───────────────────────────

#[tokio::test]
async fn mutation_without_x_mom_session_is_rejected_as_unauthenticated() {
    let (mut listener, client, origin) = spawn().await;
    let (cookie, _) = pair_cookie(&listener, &client, &origin).await;

    // POST mutation with cookie but no x-mom-session → not authenticated.
    let resp = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header("cookie", &cookie)
        .header("origin", &origin)
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let body: Value = resp.json().await.unwrap();
    // Unauthenticated mutation must report not_dispatched.
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));

    listener.shutdown().await.unwrap();
}

// ── R-C09: valid cookie auth works for GET ────────────────────────────────────

#[tokio::test]
async fn valid_cookie_auth_authenticates_get() {
    let (mut listener, client, origin) = spawn().await;
    let (cookie, _) = pair_cookie(&listener, &client, &origin).await;

    let resp = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));

    listener.shutdown().await.unwrap();
}

// ── R-C10: Native auth mode blocks browser pairing ────────────────────────────

#[tokio::test]
async fn native_auth_mode_blocks_browser_pairing() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let cfg = home.path().join(".config/opencode-mom/config.json");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(&cfg, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();

    let hooks = OwnerHooks::for_native();
    let mut listener = Listener::bind_with_hooks(
        0,
        paths,
        None,
        Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        hooks,
    )
    .await
    .unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let code = listener.owner.sessions.new_pairing().unwrap();

    let resp = client()
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", &origin)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("forbidden"));

    listener.shutdown().await.unwrap();
}

// ── R-C11: auth mode is independent of the desktop_operation hook ─────────────
// A Native listener with a desktop hook present must still block pairing.
// Auth policy must not be inferred from runtime hook presence.

#[tokio::test]
async fn native_auth_blocks_pairing_even_when_desktop_hook_present() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let cfg = home.path().join(".config/opencode-mom/config.json");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(&cfg, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();

    let desktop_op: mom_http::server::DesktopOperation = Arc::new(|_op, _payload| {
        Box::pin(async { Ok(serde_json::json!({})) })
    });
    let hooks = OwnerHooks {
        auth_mode: mom_http::server::AuthMode::Native,
        desktop_operation: Some(desktop_op),
        ..Default::default()
    };
    let mut listener = Listener::bind_with_hooks(
        0,
        paths,
        None,
        Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        hooks,
    )
    .await
    .unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let code = listener.owner.sessions.new_pairing().unwrap();

    let resp = client()
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", &origin)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("forbidden"));

    listener.shutdown().await.unwrap();
}
