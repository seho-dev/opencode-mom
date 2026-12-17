//! Native-mode boundary contract for the desktop management listener.
//!
//! A Native-mode request is authorized by a per-window Bearer token. The
//! existing literal CORS preflight stays: an `OPTIONS` request with the exact
//! `Origin`, one literal `Access-Control-Request-Method` and only the
//! allowlisted request headers is answered with 204.

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

use crate::common::{client, origin_of, seed_config};

async fn start() -> (tempfile::TempDir, Listener, Client, String, String) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_config(home.path());
    let listener = Listener::bind_with_owner(
        0,
        paths,
        None,
        std::sync::Arc::new(mom_core::accepted_work::AcceptedWork::default()),
    )
    .await
    .unwrap();
    let token = listener.issue_token().unwrap();
    let origin = origin_of(&listener);
    (home, listener, client(), origin, token)
}

#[tokio::test]
async fn native_read_accepts_a_bearer_token() {
    let (_home, mut listener, client, origin, token) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .bearer_auth(&token)
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn native_read_without_a_bearer_token_is_rejected() {
    let (_home, mut listener, client, origin, _token) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("unauthenticated"), "{body}");
    assert!(
        body.get("outcome").is_none(),
        "a rejected read must not report a mutation outcome: {body}"
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn native_mutation_without_a_bearer_token_is_not_dispatched() {
    let (_home, mut listener, client, origin, _token) = start().await;

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header("origin", &origin)
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("unauthenticated"), "{body}");
    assert_eq!(
        body["outcome"]["disposition"],
        json!("not_dispatched"),
        "{body}"
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn native_mutation_with_a_wrong_bearer_token_is_not_dispatched() {
    let (_home, mut listener, client, origin, _token) = start().await;

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .bearer_auth("not-a-session-token")
        .header("origin", &origin)
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["outcome"]["disposition"],
        json!("not_dispatched"),
        "{body}"
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn native_preflight_still_answers_the_literal_preflight() {
    let (_home, mut listener, client, origin, _token) = start().await;

    let response = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{origin}/api/v1/capabilities"),
        )
        .header("origin", &origin)
        .header("access-control-request-method", "GET")
        .header("access-control-request-headers", "authorization")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(response.headers()["access-control-allow-origin"], origin);
    assert_eq!(
        response.headers()["access-control-allow-methods"],
        "GET, HEAD, POST, PUT, PATCH, DELETE"
    );
    assert_eq!(
        response.headers()["access-control-allow-headers"],
        "Authorization, Content-Type"
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn native_preflight_rejects_a_foreign_origin() {
    let (_home, mut listener, client, origin, _token) = start().await;

    let response = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{origin}/api/v1/capabilities"),
        )
        .header("origin", "https://evil.example")
        .header("access-control-request-method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn native_preflight_rejects_a_non_literal_method() {
    let (_home, mut listener, client, origin, _token) = start().await;

    let response = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{origin}/api/v1/capabilities"),
        )
        .header("origin", &origin)
        .header("access-control-request-method", "TRACE")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_native_window_token_is_durable_until_the_window_bootstraps_again() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_config(home.path());
    let mut listener = Listener::bind_with_owner(
        0,
        paths,
        None,
        std::sync::Arc::new(mom_core::accepted_work::AcceptedWork::default()),
    )
    .await
    .unwrap();
    let origin = origin_of(&listener);
    let client = client();

    // A window token lives as long as the process: it has no idle expiry.
    let first = listener.bootstrap_token("main").unwrap();
    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .bearer_auth(&first)
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Bootstrapping the same window again replaces the token.
    let second = listener.bootstrap_token("main").unwrap();
    assert_ne!(first, second);
    let replaced = client
        .get(format!("{origin}/api/v1/capabilities"))
        .bearer_auth(&first)
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(replaced.status(), StatusCode::UNAUTHORIZED);
    let current = client
        .get(format!("{origin}/api/v1/capabilities"))
        .bearer_auth(&second)
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(current.status(), StatusCode::OK);

    listener.shutdown().await.unwrap();
}
