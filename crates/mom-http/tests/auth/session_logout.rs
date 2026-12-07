//! Socket-level logout isolation: two independently paired management tokens
//! share one listener; revoking one leaves the other intact. Every case uses
//! only a seeded temporary HOME and snapshots the whole tree to prove no MCP
//! key or config file is touched by logout.

use std::fs;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

/// Pairs and returns the `name=value` portion of the Set-Cookie header.
async fn pair(client: &Client, origin: &str, listener: &Listener) -> String {
    let code = listener.new_pairing().unwrap();
    let response = client
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", origin)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie_hdr = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .to_owned();
    let body: Value = response.json().await.unwrap();
    assert!(
        body["data"]["token"].is_null(),
        "pairing must not expose token in body"
    );
    // Extract `name=value` from the Set-Cookie header value.
    cookie_hdr.split(';').next().unwrap().trim().to_owned()
}

fn snapshot(root: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().display().to_string(),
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

#[tokio::test]
async fn logout_revokes_only_its_own_token_and_writes_no_config() {
    let home = tempfile::tempdir().unwrap();
    let config_file = home.path().join(".config/opencode-mom/config.json");
    let opencode_file = home.path().join(".config/opencode/opencode.json");
    fs::create_dir_all(config_file.parent().unwrap()).unwrap();
    fs::create_dir_all(opencode_file.parent().unwrap()).unwrap();
    // Synthetic sentinel MCP key only — never any real credential or user data.
    fs::write(&config_file, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();
    fs::write(&opencode_file, r#"{"mcp":{"sentinel":{"type":"remote","url":"https://example.invalid","headers":{"Authorization":"SENTINEL_MCP_KEY"}}}}"#).unwrap();

    let paths = ConfigPaths::for_home(home.path());
    let mut listener = Listener::bind(0, paths).await.unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let cookie_a = pair(&client, &origin, &listener).await;
    let cookie_b = pair(&client, &origin, &listener).await;
    assert_ne!(
        cookie_a, cookie_b,
        "pairings must yield independent cookies"
    );
    let before = snapshot(home.path());

    let logout = client
        .post(format!("{origin}/api/v1/session"))
        .header("cookie", &cookie_a)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::OK);
    let logout_cookie = logout.headers()["set-cookie"].to_str().unwrap().to_owned();
    let body: Value = logout.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    // Logout must expire the cookie.
    assert!(
        logout_cookie.contains("Max-Age=0"),
        "logout must send expired cookie"
    );

    let revoked = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("cookie", &cookie_a)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::UNAUTHORIZED);
    let body: Value = revoked.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("unauthenticated"));

    let survivor = client
        .get(format!("{origin}/api/v1/capabilities"))
        .header("cookie", &cookie_b)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(survivor.status(), StatusCode::OK);
    let body: Value = survivor.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));

    assert_eq!(
        snapshot(home.path()),
        before,
        "logout must not change any MCP key or config file"
    );

    listener.shutdown().await.unwrap();
}
