//! Loopback integration coverage for the provider/model management HTTP surface.
//! Seeded canaries must appear only on the explicit section reads; summaries and
//! mutation responses, malformed/oversized input, and guarded deletes must behave
//! as the implemented envelopes define.

use std::fs;
use std::path::{Path, PathBuf};

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::Client;
use serde_json::{json, Value};

const SK_CANARY: &str = "sk-canary-provider-9f8e7d";
const URL_CANARY: &str = "https://canary-base.example.test";
const STATIC_CANARY: &str = "canary-static-value-77";
const VENDOR_CANARY: &str = "canary-vendor-extra";
const MODEL_HEADER_CANARY: &str = "canary-model-header";
const PACKAGE_CANARY: &str = "@pkg/canary-package";
const PROBE: &str = "sk-canary-probe-secret";
const MODEL_SETTINGS_CANARY: &str = "sk-model-settings-canary-4c7e";
const VARIANT_SETTINGS_CANARY: &str = "sk-variant-settings-canary-9d2b";
const VARIANT_BODY_CANARY: &str = "sk-variant-body-canary-5e1f";
const SUBMITTED_SETTINGS_CANARY: &str = "sk-submitted-settings-canary-b31a";

fn seed_document() -> serde_json::Value {
    json!({
        "providers": {
            "acme": {
                "package": PACKAGE_CANARY,
                "settings": {
                    "apiKey": SK_CANARY,
                    "baseURL": URL_CANARY,
                    "vendorExtra": { "customOption": VENDOR_CANARY }
                },
                "headers": { "X-Static": STATIC_CANARY },
                "models": {
                    "nested/model": {
                        "name": "Nested Model",
                        "family": "nested",
                        "disabled": false,
                        "cost": { "input": 1.5, "output": 2.5 },
                        "settings": { "temperature": 0, "apiKey": MODEL_SETTINGS_CANARY },
                        "headers": { "X-Model": MODEL_HEADER_CANARY },
                        "variants": [
                            {
                                "id": "fast",
                                "settings": { "reasoning": false, "apiKey": VARIANT_SETTINGS_CANARY },
                                "body": { "n": 0, "token": VARIANT_BODY_CANARY }
                            }
                        ]
                    }
                }
            }
        }
    })
}

fn opencode_path(home: &Path) -> PathBuf {
    ConfigPaths::for_home(home).opencode_file()
}

fn slim_path(home: &Path) -> PathBuf {
    ConfigPaths::for_home(home).slim_file()
}

fn seeded(home: &Path) {
    // Resolve after existence is established so the file lands where
    // ConfigPaths::opencode_file() will look for it on recomputation.
    let path = opencode_path(home);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        serde_json::to_string_pretty(&seed_document()).unwrap(),
    )
    .unwrap();
}

fn file_bytes(home: &Path) -> Vec<u8> {
    fs::read(opencode_path(home)).unwrap()
}

async fn start() -> (tempfile::TempDir, Listener, String, Client) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let listener = Listener::bind(0, paths).await.unwrap();
    let code = listener.new_pairing().unwrap();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let origin = origin_of(&listener);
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

async fn start_with(document: Value) -> (tempfile::TempDir, Listener, String, Client) {
    let (home, listener, cookie, client) = start().await;
    let path = opencode_path(home.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, serde_json::to_string_pretty(&document).unwrap()).unwrap();
    (home, listener, cookie, client)
}

fn origin_of(listener: &Listener) -> String {
    format!("http://127.0.0.1:{}", listener.address.port())
}

fn url(listener: &Listener, suffix: &str) -> String {
    format!("{}{suffix}", origin_of(listener))
}

async fn authed(
    method: reqwest::Method,
    listener: &Listener,
    client: &Client,
    cookie: &str,
    suffix: &str,
    body: Option<Value>,
) -> reqwest::Response {
    let origin = origin_of(listener);
    let mut request = client
        .request(method, url(listener, suffix))
        .header("cookie", cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.unwrap()
}

async fn editor_revision(listener: &Listener, client: &Client, cookie: &str) -> String {
    let response = authed(
        reqwest::Method::GET,
        listener,
        client,
        cookie,
        "/api/v1/providers/acme/editor",
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    body["data"]["revision"].as_str().unwrap().to_owned()
}

async fn model_revision(listener: &Listener, client: &Client, cookie: &str) -> String {
    let response = authed(
        reqwest::Method::POST,
        listener,
        client,
        cookie,
        "/api/v1/models/editor",
        Some(json!({ "providerId": "acme", "modelId": "nested/model" })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    body["data"]["revision"].as_str().unwrap().to_owned()
}

fn assert_no_canary(body: &Value) {
    let encoded = body.to_string();
    for canary in [
        SK_CANARY,
        URL_CANARY,
        STATIC_CANARY,
        VENDOR_CANARY,
        MODEL_HEADER_CANARY,
        PACKAGE_CANARY,
        MODEL_SETTINGS_CANARY,
        VARIANT_SETTINGS_CANARY,
        VARIANT_BODY_CANARY,
    ] {
        assert!(
            !encoded.contains(canary),
            "response leaked {canary}: {encoded}"
        );
    }
}

#[tokio::test]
async fn read_only_endpoints_never_create_config_and_never_leak_canaries() {
    let (home, mut listener, cookie, client) = start().await;

    // Missing config: reads stay non-writing and non-creating.
    let response = authed(
        reqwest::Method::GET,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers",
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"], json!([]));
    assert!(!opencode_path(home.path()).exists());

    // Seeded config: reads report flags only, never raw values.
    seeded(home.path());
    let before = file_bytes(home.path());

    let response = authed(
        reqwest::Method::GET,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers",
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"][0]["name"], json!("acme"));
    assert_eq!(body["data"][0]["hasApiKey"], json!(true));
    assert_eq!(body["data"][0]["hasBaseUrl"], json!(true));
    assert_eq!(body["data"][0]["hasHeaders"], json!(true));
    assert!(body["data"][0]["package"].is_null());
    assert_no_canary(&body);

    let response = authed(
        reqwest::Method::GET,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme/editor",
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["revision"].as_str().unwrap().len(), 64);
    assert!(body["data"]["revision"]
        .as_str()
        .unwrap()
        .chars()
        .all(|c| c.is_ascii_hexdigit()));
    assert_eq!(
        body["data"]["summary"]["models"]["nested/model"]["has_settings"],
        json!(true)
    );
    assert_no_canary(&body);

    // Model editor read with the slash-containing model id travels in the body.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models/editor",
        Some(json!({ "providerId": "acme", "modelId": "nested/model" })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["summary"]["id"], json!("nested/model"));
    assert_eq!(body["data"]["summary"]["has_settings"], json!(true));
    assert_eq!(body["data"]["summary"]["has_headers"], json!(true));
    assert_no_canary(&body);

    // Reads never mutate the source document.
    assert_eq!(file_bytes(home.path()), before);

    // Unknown provider is a read-level 404 without touching the file.
    let response = authed(
        reqwest::Method::GET,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/missing/editor",
        None,
    )
    .await;
    assert_eq!(response.status(), 404);
    assert_eq!(file_bytes(home.path()), before);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn section_reads_require_current_revision_and_are_the_only_raw_surface() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());
    let revision = editor_revision(&listener, &client, &cookie).await;

    for (suffix, body, expected) in [
        (
            "/api/v1/providers/acme/section",
            json!({ "expectedRevision": revision, "section": "api_key" }),
            json!(SK_CANARY),
        ),
        (
            "/api/v1/providers/acme/section",
            json!({ "expectedRevision": revision, "section": "base_url" }),
            json!(URL_CANARY),
        ),
        (
            "/api/v1/providers/acme/section",
            json!({ "expectedRevision": revision, "section": "headers" }),
            json!({ "X-Static": STATIC_CANARY }),
        ),
    ] {
        let response = authed(
            reqwest::Method::POST,
            &listener,
            &client,
            &cookie,
            suffix,
            Some(body),
        )
        .await;
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["data"], expected);
    }

    let model_revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models/section",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": model_revision,
            "section": "settings"
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["data"],
        json!({ "temperature": 0, "apiKey": MODEL_SETTINGS_CANARY })
    );

    let before = file_bytes(home.path());
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme/section",
        Some(json!({ "expectedRevision": "stale", "section": "api_key" })),
    )
    .await;
    assert_ne!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    // Read-path failure: no mutation outcome is attached.
    assert!(body.get("outcome").is_none());
    assert_eq!(file_bytes(home.path()), before);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn every_route_requires_valid_authentication_and_same_origin() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());

    // No bearer: every route family answers 401.
    for (method, suffix, body) in [
        (reqwest::Method::GET, "/api/v1/providers", None),
        (reqwest::Method::GET, "/api/v1/providers/acme/editor", None),
        (
            reqwest::Method::POST,
            "/api/v1/providers/acme/section",
            Some(json!({ "expectedRevision": "x", "section": "api_key" })),
        ),
        (
            reqwest::Method::POST,
            "/api/v1/providers",
            Some(json!({ "id": "acme2", "fields": {} })),
        ),
        (
            reqwest::Method::PUT,
            "/api/v1/providers/acme",
            Some(json!({ "expectedRevision": "x", "fields": {} })),
        ),
        (
            reqwest::Method::POST,
            "/api/v1/models/editor",
            Some(json!({ "providerId": "acme", "modelId": "nested/model" })),
        ),
    ] {
        let mut request = client.request(method, url(&listener, suffix));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        assert_eq!(
            response.status(),
            401,
            "{suffix} must require a bearer token"
        );
    }

    // Foreign origin is rejected even with a valid cookie.
    let response = client
        .get(url(&listener, "/api/v1/providers"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 403);

    // Malformed bearer is rejected.
    let response = client
        .get(url(&listener, "/api/v1/providers"))
        .bearer_auth("not-a-session-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);

    assert!(opencode_path(home.path()).exists());
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn create_produces_opaque_applied_responses_without_canaries() {
    let (home, mut listener, cookie, client) = start().await;
    // Deliberately no config yet: create is the one sanctioned bootstrap path.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers",
        Some(json!({
            "id": "newprov",
            "fields": {
                "package": { "op": "replace", "value": "@pkg/created" },
                "headers": { "op": "replace", "value": { "Authorization": "Bearer canary-create-secret" } }
            }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["summary"]["name"], json!("newprov"));
    assert_eq!(body["data"]["summary"]["hasPackage"], json!(true));
    assert_eq!(body["data"]["revision"].as_str().unwrap().len(), 64);
    let encoded = body.to_string();
    assert!(
        !encoded.contains("canary-create-secret"),
        "mutation response leaked the create secret"
    );
    assert!(
        !encoded.contains("@pkg/created"),
        "mutation response leaked the package value"
    );
    assert!(
        opencode_path(home.path()).exists(),
        "create bootstraps a missing config"
    );

    // Duplicate create is rejected without writing.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers",
        Some(json!({
            "id": "newprov",
            "fields": { "package": { "op": "replace", "value": "@pkg/dup" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn update_revision_gated_field_ops_roundtrip_over_http() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());
    let revision = editor_revision(&listener, &client, &cookie).await;

    // Preserve keeps the secret byte-for-byte; replace rewrites only the target.
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme",
        Some(json!({
            "expectedRevision": revision,
            "fields": {
                "package": { "op": "replace", "value": "@pkg/replaced" },
                "apiKey": { "op": "preserve" },
                "baseUrl": { "op": "clear" }
            }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let encoded = body.to_string();
    for canary in [
        SK_CANARY,
        URL_CANARY,
        STATIC_CANARY,
        VENDOR_CANARY,
        PACKAGE_CANARY,
    ] {
        assert!(
            !encoded.contains(canary),
            "mutation response leaked {canary}"
        );
    }

    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    let provider = &source["providers"]["acme"];
    assert_eq!(provider["package"], json!("@pkg/replaced"));
    assert_eq!(provider["settings"]["apiKey"], json!(SK_CANARY));
    assert!(provider["settings"].get("baseURL").is_none());
    assert_eq!(
        provider["settings"]["vendorExtra"]["customOption"],
        json!(VENDOR_CANARY)
    );
    assert_eq!(provider["headers"]["X-Static"], json!(STATIC_CANARY));

    // Empty object replacement is not Clear: the key stays, now empty.
    let revision = editor_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme",
        Some(json!({
            "expectedRevision": revision,
            "fields": { "headers": { "op": "replace", "value": {} } }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert_eq!(source["providers"]["acme"]["headers"], json!({}));

    // Clear deletes exactly the named field.
    let revision = editor_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme",
        Some(json!({
            "expectedRevision": revision,
            "fields": { "headers": { "op": "clear" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert!(source["providers"]["acme"].get("headers").is_none());

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn model_update_preserves_nested_zero_false_null_and_slashes() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());
    let revision = model_revision(&listener, &client, &cookie).await;

    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "fields": {
                "family": { "op": "replace", "value": "replaced-family" },
                "disabled": { "op": "replace", "value": true },
                "settings": { "op": "preserve" }
            }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_no_canary(&body);

    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    let model = &source["providers"]["acme"]["models"]["nested/model"];
    assert_eq!(model["family"], json!("replaced-family"));
    assert_eq!(model["disabled"], json!(true));
    assert_eq!(model["settings"]["temperature"], json!(0));
    assert_eq!(model["headers"]["X-Model"], json!(MODEL_HEADER_CANARY));

    // Replace with an explicit JSON null keeps the field present as null.
    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "fields": { "settings": { "op": "replace", "value": { "nullable": null } } }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    let model = &source["providers"]["acme"]["models"]["nested/model"];
    assert_eq!(model["settings"], json!({ "nullable": null }));

    // Masked placeholder at any depth is rejected without writing.
    let before = file_bytes(home.path());
    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "fields": { "settings": { "op": "replace", "value": { "deeper": { "token": "********" } } } }
        })),
    )
    .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert!(!body.to_string().contains("********"));
    assert_eq!(file_bytes(home.path()), before);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn stale_revision_updates_are_rejected_and_leave_bytes_untouched() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());
    let before = file_bytes(home.path());

    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme",
        Some(json!({
            "expectedRevision": "stale-revision",
            "fields": { "package": { "op": "clear" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 500);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("configuration_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(file_bytes(home.path()), before);

    // Slash-containing model id with a stale revision is rejected too.
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": "stale-revision",
            "fields": { "family": { "op": "clear" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 500);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("configuration_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(file_bytes(home.path()), before);

    // A revision captured before a concurrent write is unusable afterwards.
    let captured = editor_revision(&listener, &client, &cookie).await;
    let mut replaced = seed_document();
    replaced["providers"]["acme"]["package"] = json!("@pkg/concurrent");
    let raced = serde_json::to_string_pretty(&replaced).unwrap();
    fs::write(opencode_path(home.path()), &raced).unwrap();
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme",
        Some(json!({
            "expectedRevision": captured,
            "fields": { "package": { "op": "replace", "value": "@pkg/lost" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 500);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(
        fs::read_to_string(opencode_path(home.path())).unwrap(),
        raced
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn slash_containing_provider_ids_do_not_route_and_model_ids_do() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());

    // Percent-encoded slash inside the single-segment provider path is not a
    // legal provider id: rejected by validation, never routed into a write.
    let before = file_bytes(home.path());
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/bad%2Fid",
        Some(json!({
            "expectedRevision": "x",
            "fields": { "package": { "op": "clear" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(file_bytes(home.path()), before);

    // A bare slash in the path never matches a single-segment route.
    let response = client
        .put(url(&listener, "/api/v1/providers/bad/id"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin_of(&listener))
        .json(&json!({ "expectedRevision": "x", "fields": {} }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"]["code"],
        json!("not_found")
    );
    assert_eq!(file_bytes(home.path()), before);

    // Model ids may carry slashes: the identity travels in the body.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models/section",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": model_revision(&listener, &client, &cookie).await,
            "section": "headers"
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"], json!({ "X-Model": MODEL_HEADER_CANARY }));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn malformed_and_oversized_json_are_rejected_without_echo_or_writes() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());
    let before = file_bytes(home.path());

    // Malformed JSON embedding a secret: the rejection must not echo it back.
    let response = client
        .post(url(&listener, "/api/v1/providers"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin_of(&listener))
        .header("content-type", "application/json")
        .body(format!(
            r#"{{"id":"broken","fields":{{"package":{{"op":"replace","value":"{PROBE}"""#
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body = response.text().await.unwrap();
    assert!(
        !body.contains(PROBE),
        "rejection echoed the request body: {body}"
    );
    assert!(
        !body.contains("broken"),
        "rejection echoed the request body: {body}"
    );
    assert_eq!(file_bytes(home.path()), before);

    // Oversized JSON on the providers route: 413 with the fixed envelope.
    let padding = "a".repeat(80 * 1024);
    let big = json!({
        "id": "anthropic",
        "fields": {
            "package": { "op": "replace", "value": "@pkg/big" },
            "headers": { "op": "replace", "value": { "X-Pad": padding } }
        }
    })
    .to_string();
    let response = client
        .post(url(&listener, "/api/v1/providers"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin_of(&listener))
        .header("content-type", "application/json")
        .body(big)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    let body = response.text().await.unwrap();
    assert!(
        !body.contains(&"a".repeat(4096)),
        "rejection echoed the request body"
    );
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["error"]["code"], json!("payload_too_large"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(file_bytes(home.path()), before);

    // Oversized on the models route is likewise bounded.
    let big = json!({
        "providerId": "acme",
        "modelId": "nested/model",
        "fields": { "settings": { "op": "replace", "value": { "pad": "a".repeat(80 * 1024) } } }
    })
    .to_string();
    let response = client
        .put(url(&listener, "/api/v1/models"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin_of(&listener))
        .header("content-type", "application/json")
        .body(big)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    assert_eq!(file_bytes(home.path()), before);

    // Between the outer 4 KiB default and the route's 64 KiB bound, JSON is still admitted.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers",
        Some(json!({
            "id": "midsize",
            "fields": {
                "package": { "op": "replace", "value": "@pkg/midsize" },
                "headers": { "op": "replace", "value": { "X-Pad": "a".repeat(8192) } }
            }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert!(fs::read_to_string(opencode_path(home.path()))
        .unwrap()
        .contains("@pkg/midsize"));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn guarded_deletion_blocks_references_and_allows_clean_deletes() {
    let (home, mut listener, cookie, client) = start().await;

    // Agent reference blocks both the model and the owning provider.
    seeded(home.path());
    let mut opencode: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    opencode["agents"] = json!({ "reviewer": { "model": "acme/nested/model" } });
    fs::write(
        opencode_path(home.path()),
        serde_json::to_string_pretty(&opencode).unwrap(),
    )
    .unwrap();
    let before = file_bytes(home.path());

    for (method, suffix, body) in [
        (
            reqwest::Method::DELETE,
            "/api/v1/models",
            Some(json!({ "providerId": "acme", "modelId": "nested/model" })),
        ),
        (
            reqwest::Method::DELETE,
            "/api/v1/providers/acme",
            Some(json!({})),
        ),
    ] {
        let response = authed(method, &listener, &client, &cookie, suffix, body).await;
        let status = response.status();
        let debug_body = response.text().await.unwrap();
        let parsed: Value = serde_json::from_str(&debug_body).unwrap();
        assert_eq!(status, 409, "{suffix}: {debug_body}");
        assert_eq!(
            parsed["error"]["code"],
            json!("references_blocked"),
            "{suffix}"
        );
        assert_eq!(
            parsed["outcome"]["disposition"],
            json!("not_dispatched"),
            "{suffix}"
        );
    }
    assert_eq!(file_bytes(home.path()), before);

    // Slim preset reference blocks deletion too (cross-file reference).
    seeded(home.path());
    let slim = slim_path(home.path());
    fs::write(
        &slim,
        r#"{ "presets": { "work": { "reviewer": { "model": "acme/nested/model", "variant": "high" } } } }"#,
    )
    .unwrap();
    let before = file_bytes(home.path());
    let response = authed(
        reqwest::Method::DELETE,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme",
        Some(json!({})),
    )
    .await;
    assert_eq!(response.status(), 409);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("references_blocked"));
    assert_eq!(file_bytes(home.path()), before);

    // Removing the reference unblocks deletion; unreferenced deletes succeed.
    fs::remove_file(slim_path(home.path())).unwrap();
    seeded(home.path());
    let response = authed(
        reqwest::Method::DELETE,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({ "providerId": "acme", "modelId": "nested/model" })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert!(source["providers"]["acme"]["models"]
        .get("nested/model")
        .is_none());

    let response = authed(
        reqwest::Method::DELETE,
        &listener,
        &client,
        &cookie,
        "/api/v1/providers/acme",
        Some(json!({})),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert!(source["providers"].get("acme").is_none());

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn route_body_limit_wins_over_the_outer_default_for_provider_and_model_bodies() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());

    // Mid-size provider payload (4096 < bytes < 65536) is admitted by the route layer.
    let body = json!({
        "expectedRevision": editor_revision(&listener, &client, &cookie).await,
        "fields": { "headers": { "op": "replace", "value": { "X-Pad": "a".repeat(8192) } } }
    })
    .to_string();
    assert!(
        body.len() > 4096,
        "provider mid-size body must exceed the outer 4 KiB default"
    );
    let response = client
        .put(url(&listener, "/api/v1/providers/acme"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin_of(&listener))
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let parsed: Value = response.json().await.unwrap();
    assert_eq!(parsed["outcome"]["disposition"], json!("applied"));

    // Mid-size model payload is admitted the same way.
    let body = json!({
        "providerId": "acme",
        "modelId": "padded/model",
        "fields": { "settings": { "op": "replace", "value": { "pad": "a".repeat(8192) } } }
    })
    .to_string();
    assert!(
        body.len() > 4096,
        "model mid-size body must exceed the outer 4 KiB default"
    );
    let response = client
        .post(url(&listener, "/api/v1/models"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin_of(&listener))
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let parsed: Value = response.json().await.unwrap();
    assert_eq!(parsed["outcome"]["disposition"], json!("applied"));
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert_eq!(
        source["providers"]["acme"]["models"]["padded/model"]["settings"]["pad"],
        json!("a".repeat(8192))
    );

    // From here on the file is the baseline: oversized bodies must not touch it.
    let before = file_bytes(home.path());

    let fixed = json!({
        "ok": false,
        "error": { "code": "payload_too_large", "message": "Invalid management request" },
        "outcome": { "disposition": "not_dispatched" }
    });

    // Oversized provider bodies (POST create and PUT update): 413, fixed envelope.
    let big = "a".repeat(80 * 1024);
    for (method, suffix, body) in [
        (
            reqwest::Method::POST,
            "/api/v1/providers",
            json!({
                "id": "toobig",
                "fields": {
                    "package": { "op": "replace", "value": "@pkg/toobig" },
                    "headers": { "op": "replace", "value": { "X-Pad": big.clone() } }
                }
            }),
        ),
        (
            reqwest::Method::PUT,
            "/api/v1/providers/acme",
            json!({
                "expectedRevision": editor_revision(&listener, &client, &cookie).await,
                "fields": { "headers": { "op": "replace", "value": { "X-Pad": big.clone() } } }
            }),
        ),
    ] {
        let body_string = body.to_string();
        assert!(
            body_string.len() > 64 * 1024,
            "provider oversized body must exceed 64 KiB"
        );
        let response = client
            .request(method, url(&listener, suffix))
            .header("cookie", &cookie)
            .header("x-mom-session", "1")
            .header("origin", &origin_of(&listener))
            .header("content-type", "application/json")
            .body(body_string)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 413, "{suffix}");
        let parsed: Value = response.json().await.unwrap();
        assert_eq!(
            parsed, fixed,
            "oversized {suffix} must return the fixed rejection envelope"
        );
        assert_eq!(
            file_bytes(home.path()),
            before,
            "oversized {suffix} wrote to the config"
        );
    }

    // Oversized model bodies (POST create and PUT update): 413, fixed envelope.
    for (method, body) in [
        (
            reqwest::Method::POST,
            json!({
                "providerId": "acme",
                "modelId": "toobig/model",
                "fields": { "settings": { "op": "replace", "value": { "pad": big.clone() } } }
            }),
        ),
        (
            reqwest::Method::PUT,
            json!({
                "providerId": "acme",
                "modelId": "nested/model",
                "expectedRevision": model_revision(&listener, &client, &cookie).await,
                "fields": { "settings": { "op": "replace", "value": { "pad": big.clone() } } }
            }),
        ),
    ] {
        let body_string = body.to_string();
        assert!(
            body_string.len() > 64 * 1024,
            "model oversized body must exceed 64 KiB"
        );
        let response = client
            .request(method.clone(), url(&listener, "/api/v1/models"))
            .header("cookie", &cookie)
            .header("x-mom-session", "1")
            .header("origin", &origin_of(&listener))
            .header("content-type", "application/json")
            .body(body_string)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 413, "model {method} oversized body");
        let parsed: Value = response.json().await.unwrap();
        assert_eq!(
            parsed, fixed,
            "oversized model body must return the fixed rejection envelope"
        );
        let source_text = fs::read_to_string(opencode_path(home.path())).unwrap();
        assert!(
            !source_text.contains("toobig/model"),
            "oversized model body reached the config"
        );
        assert_eq!(
            file_bytes(home.path()),
            before,
            "oversized model body wrote to the config"
        );
    }

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn multi_level_slash_model_ids_are_routed_by_body_identity() {
    let deep_document = json!({
        "providers": {
            "acme": {
                "package": "@pkg/deep",
                "settings": { "apiKey": "sk-deep-canary" },
                "models": {
                    "vendor/family/model": {
                        "name": "Nested Deep Model",
                        "family": "deep",
                        "settings": { "temperature": 0 },
                        "headers": { "X-Deep": "deep-header-canary" }
                    }
                }
            }
        }
    });
    let (home, mut listener, cookie, client) = start_with(deep_document).await;
    // Editor read with the two-level slash id: identity travels in the JSON body.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models/editor",
        Some(json!({ "providerId": "acme", "modelId": "vendor/family/model" })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["summary"]["id"], json!("vendor/family/model"));
    assert_eq!(body["data"]["summary"]["has_settings"], json!(true));
    assert_eq!(body["data"]["summary"]["has_headers"], json!(true));
    let encoded = body.to_string();
    assert!(
        !encoded.contains("deep-header-canary"),
        "summary leaked the deep model header canary"
    );
    assert!(
        !encoded.contains("sk-deep-canary"),
        "summary leaked the provider secret"
    );
    let model_revision = body["data"]["revision"].as_str().unwrap().to_owned();

    // Section reads return the raw deep values at the current revision.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models/section",
        Some(json!({
            "providerId": "acme",
            "modelId": "vendor/family/model",
            "expectedRevision": model_revision,
            "section": "headers"
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"], json!({ "X-Deep": "deep-header-canary" }));

    // Revision-gated update: the slashes do not escape into the JSONC path.
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "vendor/family/model",
            "expectedRevision": model_revision,
            "fields": { "family": { "op": "replace", "value": "deep-replaced" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    let model = &source["providers"]["acme"]["models"]["vendor/family/model"];
    assert_eq!(model["family"], json!("deep-replaced"));
    assert_eq!(model["name"], json!("Nested Deep Model"));
    assert_eq!(model["headers"]["X-Deep"], json!("deep-header-canary"));

    // Stale revision against the slashy id is rejected without writing.
    let before_stale = file_bytes(home.path());
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "vendor/family/model",
            "expectedRevision": "stale",
            "fields": { "family": { "op": "clear" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 500);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("configuration_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(file_bytes(home.path()), before_stale);

    // Create through the body path with a two-slash id, then delete it again.
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "fresh/deep/model",
            "fields": { "family": { "op": "replace", "value": "fresh-deep" } }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert_eq!(
        source["providers"]["acme"]["models"]["fresh/deep/model"]["family"],
        json!("fresh-deep")
    );

    let response = authed(
        reqwest::Method::DELETE,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({ "providerId": "acme", "modelId": "vendor/family/model" })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert!(source["providers"]["acme"]["models"]
        .get("vendor/family/model")
        .is_none());

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn closed_accepted_work_admission_rejects_provider_and_model_mutations() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());
    // Capture revisions while admission is open; closing the gate must not
    // invalidate the already-issued session token.
    let provider_revision = editor_revision(&listener, &client, &cookie).await;
    let model_revision = model_revision(&listener, &client, &cookie).await;
    let before = file_bytes(home.path());

    listener.owner.work.close();

    let cases: Vec<(&str, reqwest::Method, &str, Option<Value>)> = vec![
        (
            "provider create",
            reqwest::Method::POST,
            "/api/v1/providers",
            Some(
                json!({ "id": "closed", "fields": { "package": { "op": "replace", "value": "@pkg/closed" } } }),
            ),
        ),
        (
            "provider update",
            reqwest::Method::PUT,
            "/api/v1/providers/acme",
            Some(
                json!({ "expectedRevision": provider_revision, "fields": { "package": { "op": "replace", "value": "@pkg/closed" } } }),
            ),
        ),
        (
            "provider delete",
            reqwest::Method::DELETE,
            "/api/v1/providers/acme",
            Some(json!({})),
        ),
        (
            "model create",
            reqwest::Method::POST,
            "/api/v1/models",
            Some(
                json!({ "providerId": "acme", "modelId": "closed/model", "fields": { "family": { "op": "replace", "value": "closed" } } }),
            ),
        ),
        (
            "model update",
            reqwest::Method::PUT,
            "/api/v1/models",
            Some(
                json!({ "providerId": "acme", "modelId": "nested/model", "expectedRevision": model_revision, "fields": { "family": { "op": "replace", "value": "closed" } } }),
            ),
        ),
        (
            "model delete",
            reqwest::Method::DELETE,
            "/api/v1/models",
            Some(json!({ "providerId": "acme", "modelId": "nested/model" })),
        ),
    ];
    for (name, method, suffix, body) in cases {
        let response = authed(method, &listener, &client, &cookie, suffix, body).await;
        let status = response.status();
        let text = response.text().await.unwrap();
        assert_eq!(
            status,
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "{name} ({suffix}) must be 503 service_unavailable while admission is closed: {text}"
        );
        let body: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            body["error"]["code"],
            json!("service_unavailable"),
            "{name}"
        );
        assert_eq!(
            body["outcome"]["disposition"],
            json!("not_dispatched"),
            "{name}"
        );
        assert_eq!(
            file_bytes(home.path()),
            before,
            "{name} wrote to the config while admission was closed"
        );
    }

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn model_settings_and_variant_option_canaries_stay_out_of_summaries_and_mutations() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());

    // Explicit section reads are the sanctioned raw surface for the canaries.
    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models/section",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "section": "settings"
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["data"],
        json!({ "temperature": 0, "apiKey": MODEL_SETTINGS_CANARY })
    );

    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::POST,
        &listener,
        &client,
        &cookie,
        "/api/v1/models/section",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "section": "variants"
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["data"],
        json!([{
            "id": "fast",
            "settings": { "reasoning": false, "apiKey": VARIANT_SETTINGS_CANARY },
            "body": { "n": 0, "token": VARIANT_BODY_CANARY }
        }])
    );

    // Summary, provider editor default, and model editor default expose flags
    // and ids only.
    for (method, suffix, body) in [
        (reqwest::Method::GET, "/api/v1/providers", None),
        (reqwest::Method::GET, "/api/v1/providers/acme/editor", None),
        (
            reqwest::Method::POST,
            "/api/v1/models/editor",
            Some(json!({ "providerId": "acme", "modelId": "nested/model" })),
        ),
    ] {
        let response = authed(method, &listener, &client, &cookie, suffix, body).await;
        assert_eq!(response.status(), 200, "{suffix}");
        let body: Value = response.json().await.unwrap();
        assert_no_canary(&body);
    }

    // A submitted settings secret must persist but never echo back, not even in
    // the mutation response that reports the write as applied.
    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "fields": { "settings": { "op": "replace", "value": { "apiKey": SUBMITTED_SETTINGS_CANARY } } }
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_no_canary(&body);
    assert!(
        !body.to_string().contains(SUBMITTED_SETTINGS_CANARY),
        "mutation response echoed the submitted secret"
    );
    let source: Value = serde_json::from_slice(&file_bytes(home.path())).unwrap();
    assert_eq!(
        source["providers"]["acme"]["models"]["nested/model"]["settings"]["apiKey"],
        json!(SUBMITTED_SETTINGS_CANARY)
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn model_rename_migrates_group_ref_and_signals_reload_when_selected() {
    use uuid::Uuid;

    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());

    // Write a config.json with one group that has an openCodeAgentOverrides binding
    // to acme/nested/model, and mark it selected.
    let group_id = Uuid::new_v4();
    let config = serde_json::json!({
        "groups": [{
            "id": group_id,
            "name": "test-group",
            "description": "integration fixture",
            "type": "opencode",
            "openCodeAgentOverrides": [{
                "agentName": "coder",
                "modelRef": "acme/nested/model"
            }],
            "slimAgentOverrides": null,
            "omoAgentOverrides": null,
            "omoCategoryMappings": null,
            "isEnabled": true,
            "updatedAt": "2026-11-17T00:00:00Z"
        }],
        "state": {
            "selectedGroupID": group_id,
            "selectedGroupName": "test-group"
        }
    });
    let config_path = ConfigPaths::for_home(home.path()).config_file();
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();

    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(serde_json::json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "fields": { "modelId": "nested/model-v2" }
        })),
    )
    .await;

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], serde_json::json!("applied"));
    assert_eq!(
        body["data"]["reloadRecommended"],
        serde_json::json!(true),
        "rename affecting selected group must set reloadRecommended"
    );
    assert_eq!(
        body["data"]["summary"]["id"],
        serde_json::json!("nested/model-v2")
    );

    // Group binding must be migrated to the new model ref.
    let saved: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(
        saved["groups"][0]["openCodeAgentOverrides"][0]["modelRef"],
        serde_json::json!("acme/nested/model-v2"),
        "group binding must be rewritten to new model ref"
    );

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn model_rename_no_reload_recommended_when_selected_group_unaffected() {
    use uuid::Uuid;

    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());

    // Selected group references a different model — rename should not signal reload.
    let group_id = Uuid::new_v4();
    let config = serde_json::json!({
        "groups": [{
            "id": group_id,
            "name": "other-group",
            "description": "integration fixture",
            "type": "opencode",
            "openCodeAgentOverrides": [{
                "agentName": "coder",
                "modelRef": "acme/other/model"
            }],
            "slimAgentOverrides": null,
            "omoAgentOverrides": null,
            "omoCategoryMappings": null,
            "isEnabled": true,
            "updatedAt": "2026-11-17T00:00:00Z"
        }],
        "state": {
            "selectedGroupID": group_id,
            "selectedGroupName": "other-group"
        }
    });
    let config_path = ConfigPaths::for_home(home.path()).config_file();
    fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).unwrap();

    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(serde_json::json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "fields": { "modelId": "nested/model-v2" }
        })),
    )
    .await;

    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], serde_json::json!("applied"));
    assert!(
        body["data"]["reloadRecommended"].is_null(),
        "reloadRecommended must be absent when selected group is unaffected, got: {}",
        body["data"]["reloadRecommended"]
    );

    listener.shutdown().await.unwrap();
}

/// Regression: when a slim preset file is corrupt (not valid JSON), the rename
/// must fail with notDispatched — opencode.jsonc must be untouched.
#[tokio::test]
async fn model_rename_aborts_before_any_write_when_dependent_file_is_corrupt() {
    let (home, mut listener, cookie, client) = start().await;
    seeded(home.path());

    // Write a corrupt slim preset so the staging phase fails during parse.
    let slim = slim_path(home.path());
    fs::create_dir_all(slim.parent().unwrap()).unwrap();
    fs::write(&slim, b"{ this is not valid json !!!").unwrap();

    // Capture opencode.jsonc content before the attempt.
    let oc_before = fs::read(opencode_path(home.path())).unwrap();

    let revision = model_revision(&listener, &client, &cookie).await;
    let response = authed(
        reqwest::Method::PUT,
        &listener,
        &client,
        &cookie,
        "/api/v1/models",
        Some(serde_json::json!({
            "providerId": "acme",
            "modelId": "nested/model",
            "expectedRevision": revision,
            "fields": { "modelId": "nested/model-v2" }
        })),
    )
    .await;

    // Must fail.
    assert_ne!(
        response.status(),
        200,
        "rename must fail when a dependent file is corrupt"
    );

    // opencode.jsonc must be bit-for-bit identical — no partial write.
    let oc_after = fs::read(opencode_path(home.path())).unwrap();
    assert_eq!(
        oc_before, oc_after,
        "opencode.jsonc must be untouched when rename aborts"
    );

    // Outcome must be notDispatched (nothing committed).
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["outcome"]["disposition"],
        serde_json::json!("not_dispatched"),
        "disposition must be notDispatched, got: {}",
        body["outcome"]["disposition"]
    );

    listener.shutdown().await.unwrap();
}
