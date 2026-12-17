//! Browser-mode boundary contract for the local CLI management listener.
//!
//! A Browser-mode request is authorized by the single `x-mom-local: 1` marker
//! plus same-origin browser metadata: an exact `Origin`, or — for a read that
//! carries no `Origin` — exactly one `Sec-Fetch-Site: same-origin`. A write
//! additionally requires the exact `Origin` and the JSON content type.
//!
//! Every violation is a rejected boundary: HTTP 403, and a rejected mutation
//! additionally reports `not_dispatched`. There is no pairing route, no
//! session cookie, and no preflight: a same-origin page never needs one.

use std::fs;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, Response, StatusCode};
use serde_json::{json, Value};

use crate::common::{client, local, origin_of, seed_config, LOCAL_HEADER, LOCAL_VALUE};

/// A Browser-mode listener on a random loopback port with a seeded HOME.
async fn start() -> (tempfile::TempDir, Listener, Client, String) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_config(home.path());
    let listener = Listener::bind(0, paths).await.unwrap();
    let origin = origin_of(&listener);
    (home, listener, client(), origin)
}

/// A rejected browser boundary: 403 and, for a mutation, `not_dispatched`.
async fn assert_rejected(response: Response, mutation: bool) {
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["ok"], json!(false), "{body}");
    assert_eq!(body["error"]["code"], json!("forbidden"), "{body}");
    if mutation {
        assert_eq!(
            body["outcome"]["disposition"],
            json!("not_dispatched"),
            "a rejected mutation must report not_dispatched: {body}"
        );
    } else {
        assert!(
            body.get("outcome").is_none(),
            "a rejected read must not report a mutation outcome: {body}"
        );
    }
}

#[tokio::test]
async fn browser_read_accepts_the_exact_origin_with_the_local_marker() {
    let (_home, mut listener, client, origin) = start().await;

    let response = local(client.get(format!("{origin}/api/v1/capabilities")), &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_accepts_sec_fetch_site_same_origin_without_an_origin() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .header("sec-fetch-site", "same-origin")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_without_the_local_marker_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_rejected(response, false).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_with_a_duplicate_local_marker_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let request = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .header("origin", &origin);
    // Two markers: the request must not be treated as a single local request.
    let response = request
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .send()
        .await
        .unwrap();
    assert_rejected(response, false).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_with_a_wrong_local_marker_value_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header(LOCAL_HEADER, "true")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_rejected(response, false).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_with_a_foreign_origin_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_rejected(response, false).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_without_origin_or_fetch_metadata_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .send()
        .await
        .unwrap();
    assert_rejected(response, false).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_with_cross_site_fetch_metadata_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .header("sec-fetch-site", "cross-site")
        .send()
        .await
        .unwrap();
    assert_rejected(response, false).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_with_a_foreign_host_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = local(client.get(format!("{origin}/api/v1/capabilities")), &origin)
        .header("host", "evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"), "{body}");

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_read_with_forwarded_headers_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    for forwarded in ["x-forwarded-host", "x-forwarded-for", "forwarded"] {
        let response = local(client.get(format!("{origin}/api/v1/capabilities")), &origin)
            .header(forwarded, "127.0.0.1")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], json!("validation_failed"), "{body}");
    }

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_write_requires_the_exact_origin() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_rejected(response, true).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_write_with_a_foreign_origin_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .header("origin", "https://evil.example")
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_rejected(response, true).await;

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_write_requires_the_json_content_type() {
    let (_home, mut listener, client, origin) = start().await;

    let response = local(client.post(format!("{origin}/api/v1/groups/use")), &origin)
        .header("content-type", "text/plain")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"), "{body}");
    assert_eq!(
        body["outcome"]["disposition"],
        json!("not_dispatched"),
        "{body}"
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_preflight_is_rejected() {
    let (_home, mut listener, client, origin) = start().await;

    let response = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{origin}/api/v1/capabilities"),
        )
        .header("origin", &origin)
        .header("access-control-request-method", "GET")
        .header("access-control-request-headers", "x-mom-local")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("forbidden"), "{body}");

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn browser_never_sets_a_session_cookie() {
    let (_home, mut listener, client, origin) = start().await;

    let read = local(client.get(format!("{origin}/api/v1/capabilities")), &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), StatusCode::OK);
    assert!(
        read.headers().get("set-cookie").is_none(),
        "the local browser session must not rely on a cookie"
    );

    let write = local(client.post(format!("{origin}/api/v1/groups/use")), &origin)
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert!(
        write.headers().get("set-cookie").is_none(),
        "no response may set a session cookie"
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_pairing_route_no_longer_exists() {
    let (_home, mut listener, client, origin) = start().await;

    let response = local(client.post(format!("{origin}/api/v1/pairing")), &origin)
        .json(&json!({ "code": "0".repeat(32) }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("not_found"), "{body}");

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_logout_route_no_longer_exists() {
    let (_home, mut listener, client, origin) = start().await;

    let response = local(client.post(format!("{origin}/api/v1/session")), &origin)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("not_found"), "{body}");

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_browser_request_cannot_reach_a_native_listener() {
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

    let response = local(
        client().get(format!("{origin}/api/v1/capabilities")),
        &origin,
    )
    .send()
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("unauthenticated"), "{body}");

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_isolated_home_is_never_written_by_a_rejected_request() {
    let (home, mut listener, client, origin) = start().await;
    let before = fs::read(home.path().join(".config/opencode-mom/config.json")).unwrap();

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .header("origin", "https://evil.example")
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_rejected(response, true).await;
    assert_eq!(
        fs::read(home.path().join(".config/opencode-mom/config.json")).unwrap(),
        before,
        "a rejected mutation must not touch the configuration"
    );

    listener.shutdown().await.unwrap();
}
