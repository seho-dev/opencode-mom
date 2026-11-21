#![forbid(unsafe_code)]

//! Bounded socket-level regression for middleware auth outcomes: rejected
//! mutations are typed `not_dispatched`, while rejected reads (GET or an
//! exempted read-style POST) carry no outcome. Every case leaves the isolated
//! HOME untouched.

use std::fs;
use std::path::{Path, PathBuf};

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, Response, StatusCode};
use serde_json::{json, Value};

async fn start() -> (tempfile::TempDir, Listener, String, Client, String) {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".config/opencode-mom/config.json");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();

    let paths = ConfigPaths::for_home(home.path());
    let listener = Listener::bind(0, paths).await.unwrap();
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
    assert_eq!(pairing.status(), StatusCode::OK);
    let cookie_hdr = pairing.headers()["set-cookie"].to_str().unwrap().to_owned();
    let body: Value = pairing.json().await.unwrap();
    assert!(body["data"]["token"].is_null());
    // Return the `name=value` cookie pair for use in Cookie headers.
    let cookie = cookie_hdr.split(';').next().unwrap().trim().to_owned();
    (home, listener, cookie, client, origin)
}

fn snapshot_tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(&path).unwrap(),
                ));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    out
}

async fn assert_rejection(response: Response, status: StatusCode, code: &str) {
    assert_eq!(response.status(), status);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!(code));
    assert_eq!(
        body["outcome"]["disposition"],
        json!("not_dispatched"),
        "rejected mutation must report not_dispatched: {body}"
    );
}

async fn assert_read_rejection(response: Response, status: StatusCode, code: &str) {
    assert_eq!(response.status(), status);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!(code));
    assert!(
        body.get("outcome").is_none(),
        "rejected read must not report a mutation outcome: {body}"
    );
}

#[tokio::test]
async fn mutation_missing_bearer_is_not_dispatched_and_writes_nothing() {
    let (home, mut listener, _token, client, origin) = start().await;
    let before = snapshot_tree(home.path());

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header("origin", &origin)
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_rejection(response, StatusCode::UNAUTHORIZED, "unauthenticated").await;

    assert_eq!(snapshot_tree(home.path()), before, "must not change files");
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn mutation_wrong_bearer_is_not_dispatched_and_writes_nothing() {
    let (home, mut listener, _token, client, origin) = start().await;
    let before = snapshot_tree(home.path());

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .bearer_auth("not-a-session-token")
        .header("origin", &origin)
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_rejection(response, StatusCode::UNAUTHORIZED, "unauthenticated").await;

    assert_eq!(snapshot_tree(home.path()), before, "must not change files");
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn mutation_foreign_origin_is_not_dispatched_and_writes_nothing() {
    let (home, mut listener, token, client, origin) = start().await;
    let before = snapshot_tree(home.path());

    let response = client
        .post(format!("{origin}/api/v1/groups/use"))
        .header("cookie", &token)
        .header("x-mom-session", "1")
        .header("origin", "https://evil.example")
        .json(&json!({ "id": "11111111-2222-3333-4444-555555555555" }))
        .send()
        .await
        .unwrap();
    assert_rejection(response, StatusCode::FORBIDDEN, "forbidden").await;

    assert_eq!(snapshot_tree(home.path()), before, "must not change files");
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn unauthenticated_read_has_no_outcome_and_writes_nothing() {
    let (home, mut listener, _token, client, origin) = start().await;
    let before = snapshot_tree(home.path());

    let response = client
        .get(format!("{origin}/api/v1/groups"))
        .send()
        .await
        .unwrap();
    assert_read_rejection(response, StatusCode::UNAUTHORIZED, "unauthenticated").await;

    assert_eq!(snapshot_tree(home.path()), before, "must not change files");
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn exempted_post_reads_have_no_outcome_and_write_nothing() {
    let (home, mut listener, _token, client, origin) = start().await;
    let before = snapshot_tree(home.path());

    // Both routes are read-style POSTs exempted from mutation outcome rewriting.
    for route in ["/api/v1/models/editor", "/api/v1/proxy/servers/import"] {
        let response = client
            .post(format!("{origin}{route}"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_read_rejection(response, StatusCode::UNAUTHORIZED, "unauthenticated").await;
    }

    assert_eq!(snapshot_tree(home.path()), before, "must not change files");
    listener.shutdown().await.unwrap();
}
