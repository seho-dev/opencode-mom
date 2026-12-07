//! Focused socket-level checks for the projects routes: add records an exact
//! canonical root, invalid/missing select leaves bytes untouched, and remove
//! forgets metadata without deleting the directory.

use std::fs;
use std::path::Path;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, Response};
use serde_json::{json, Value};

async fn start() -> (tempfile::TempDir, Listener, String, Client) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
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
    (home, listener, cookie, client)
}

async fn post(
    listener: &Listener,
    client: &Client,
    cookie: &str,
    suffix: &str,
    body: Value,
) -> Response {
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    client
        .post(format!(
            "http://127.0.0.1:{}{suffix}",
            listener.address.port()
        ))
        .header("cookie", cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&body)
        .send()
        .await
        .unwrap()
}

fn config_path(home: &Path) -> std::path::PathBuf {
    ConfigPaths::for_home(home).config_file()
}

fn valid_root(home: &Path) -> std::path::PathBuf {
    let root = home.join("workspace").join("app");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("opencode.json"), "{}").unwrap();
    fs::canonicalize(&root).unwrap()
}

#[tokio::test]
async fn add_project_validates_exact_canonical_root() {
    let (home, mut listener, cookie, client) = start().await;
    let root = valid_root(home.path());
    let path = root.to_str().unwrap().to_owned();

    let response = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/projects",
        json!({ "path": path }),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let id = body["data"]["id"].as_str().unwrap();
    assert_eq!(body["data"]["path"], json!(path));

    let persisted: Value =
        serde_json::from_slice(&fs::read(config_path(home.path())).unwrap()).unwrap();
    assert_eq!(persisted["projects"].as_array().unwrap().len(), 1);
    assert_eq!(persisted["projects"][0]["id"], json!(id));
    assert_eq!(persisted["projects"][0]["path"], json!(path));
    assert_eq!(
        persisted["state"]["selectedProjectId"],
        json!(id),
        "add selects the new project"
    );

    // A relative or non-directory path fails validation without changing bytes.
    let before = fs::read(config_path(home.path())).unwrap();
    let bad = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/projects",
        json!({ "path": "relative/path" }),
    )
    .await;
    assert_eq!(bad.status(), 400);
    assert_eq!(fs::read(config_path(home.path())).unwrap(), before);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn select_project_invalid_or_missing_leaves_bytes_unchanged() {
    let (home, mut listener, cookie, client) = start().await;
    let root = valid_root(home.path());
    let path = root.to_str().unwrap().to_owned();
    let added = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/projects",
        json!({ "path": path }),
    )
    .await;
    assert_eq!(added.status(), 200);
    let before = fs::read(config_path(home.path())).unwrap();

    let bad = json!("not-a-uuid");
    for id in [bad.clone(), json!("00000000-0000-0000-0000-000000000000")] {
        let response = post(
            &listener,
            &client,
            &cookie,
            "/api/v1/projects/select",
            json!({ "id": id }),
        )
        .await;
        assert!(
            !response.status().is_success(),
            "id {id}: unexpected success"
        );
        assert_eq!(fs::read(config_path(home.path())).unwrap(), before);
    }

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn remove_project_forgets_metadata_but_keeps_directory() {
    let (home, mut listener, cookie, client) = start().await;
    let root = valid_root(home.path());
    let path = root.to_str().unwrap().to_owned();
    let added = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/projects",
        json!({ "path": path }),
    )
    .await;
    assert_eq!(added.status(), 200);
    let body: Value = added.json().await.unwrap();
    let id = body["data"]["id"].as_str().unwrap();

    let response = post(
        &listener,
        &client,
        &cookie,
        "/api/v1/projects/remove",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));

    let persisted: Value =
        serde_json::from_slice(&fs::read(config_path(home.path())).unwrap()).unwrap();
    assert_eq!(persisted["projects"].as_array().unwrap().len(), 0);
    assert_eq!(
        persisted["state"]["selectedProjectId"],
        Value::Null,
        "remove clears selection"
    );
    assert!(
        root.is_dir(),
        "remove must not delete the project directory"
    );
    assert!(root.join("opencode.json").exists());

    listener.shutdown().await.unwrap();
}
