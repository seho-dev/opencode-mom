//! Socket-level regression for the authenticated MOM HTTP agents surface.
//! Reads return exact explicit editor snapshots; create/update/delete apply
//! only in Global scope; stale snapshots are rejected with bytes preserved;
//! project-scoped writes are refused before any write; auth is required.

use std::fs;
use std::path::Path;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, Method, Response};
use serde_json::{json, Value};

const SK_CANARY: &str = "sk-agents-provider-canary-a13f";
const AGENT_PROMPT_CANARY: &str = "AGENT_PROMPT_PRIVATE_b71c";
const AGENT_ID: &str = "helper";
const PROJECT: &str = "11111111-1111-4111-8111-111111111111";

fn opencode_path(home: &Path) -> std::path::PathBuf {
    ConfigPaths::for_home(home).opencode_file()
}

fn seed_document() -> Value {
    json!({
        "$schema": "https://opencode.ai/config.json",
        "providers": {
            "acme": {
                "package": "@pkg/agents-canary",
                "settings": { "apiKey": SK_CANARY },
                "models": { "fast": { "name": "Fast" } }
            }
        },
        "agents": {
            "reviewer": {
                "model": "acme/fast",
                "description": "review code",
                "system": AGENT_PROMPT_CANARY,
                "mode": "primary",
                "color": "#123456",
                "disabled": false,
                "hidden": false,
                "steps": 3,
                "permissions": [
                    { "action": "read", "resource": "*", "effect": "allow" }
                ]
            }
        }
    })
}

fn seed(home: &Path) {
    let path = opencode_path(home);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        serde_json::to_string_pretty(&seed_document()).unwrap(),
    )
    .unwrap();
}

fn opencode_bytes(home: &Path) -> Vec<u8> {
    fs::read(opencode_path(home)).unwrap()
}

fn assert_no_canary(body: &Value) {
    let text = body.to_string();
    // Provider credentials must never appear in agent responses; the agent's
    // own prompt is a legitimate field and is asserted explicitly instead.
    assert!(
        !text.contains(SK_CANARY),
        "response leaked {SK_CANARY}: {text}"
    );
}

async fn start() -> (tempfile::TempDir, Listener, String, Client, String) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let listener = Listener::bind(0, paths).await.unwrap();
    let code = listener.new_pairing().unwrap();
    let client = Client::builder()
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
    (home, listener, cookie, client, origin)
}

fn url(listener: &Listener, suffix: &str) -> String {
    format!("http://127.0.0.1:{}{suffix}", listener.address.port())
}

async fn send(
    method: Method,
    listener: &Listener,
    client: &Client,
    cookie: &str,
    origin: &str,
    suffix: &str,
    body: Option<Value>,
) -> Response {
    let mut request = client
        .request(method, url(listener, suffix))
        .header("cookie", cookie)
        .header("x-mom-session", "1")
        .header("origin", origin);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.unwrap()
}

async fn body_of(response: Response) -> Value {
    response.json().await.unwrap()
}

fn agent_draft(id: &str, description: &str, prompt: &str) -> Value {
    json!({
        "id": id,
        "source": "inline",
        "storage": "inline",
        "sources": [],
        "overrides": [],
        "mutation": {
            "fields": { "description": description },
            "prompt": prompt
        }
    })
}

#[tokio::test]
async fn read_returns_exact_explicit_snapshot_and_requires_auth() {
    let (home, mut listener, token, client, origin) = start().await;
    seed(home.path());

    let response = send(
        Method::GET,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/reviewer",
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = body_of(response).await;
    assert_eq!(body["ok"], json!(true));
    let data = &body["data"];
    assert_eq!(data["id"], json!("reviewer"));
    assert_eq!(data["source"], json!("inline"));
    assert_eq!(data["storage"], json!("inline"));
    assert_eq!(data["modelRef"], json!("acme/fast"));
    assert_eq!(data["mode"], json!("primary"));
    assert_eq!(data["description"], json!("review code"));
    assert_eq!(data["color"], json!("#123456"));
    assert_eq!(data["disabled"], json!(false));
    assert_eq!(data["hidden"], json!(false));
    assert_eq!(data["steps"], json!(3));
    assert_eq!(
        data["permissions"],
        json!([{ "action": "read", "resource": "*", "effect": "allow" }])
    );
    assert_eq!(data["prompt"], json!(AGENT_PROMPT_CANARY)); // Frozen source snapshots are echoed verbatim, not regenerated by JS.
    let source = &data["sources"][0];
    assert_eq!(source["storage"], json!("inline"));
    assert!(source["resolvedPath"].is_string());
    assert_eq!(source["content"], source["raw"].to_string());
    assert_eq!(source["fields"]["model"], json!("acme/fast"));
    assert_no_canary(&json!({"data": data}));
    // The prompt is a legitimate agent field on read; the provider key never is.
    assert!(!body.to_string().contains(SK_CANARY));

    // Reads never create or rewrite configuration.
    assert_eq!(
        opencode_bytes(home.path()),
        serde_json::to_string_pretty(&seed_document())
            .unwrap()
            .as_bytes()
    );

    // Unknown project scope fails before returning any data.
    let response = send(
        Method::GET,
        &listener,
        &client,
        &token,
        &origin,
        &format!("/api/v1/agents/reviewer?projectId={PROJECT}"),
        None,
    )
    .await;
    assert_eq!(response.status(), 404);
    let body = body_of(response).await;
    assert_eq!(body["error"]["code"], json!("not_found"));

    // Auth is mandatory for every agents route.
    let unauth = client
        .get(url(&listener, "/api/v1/agents/reviewer"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);
    let bad = client
        .get(url(&listener, "/api/v1/agents/reviewer"))
        .bearer_auth("not-a-session-token")
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 401);

    for (method, suffix, payload) in [
        (
            Method::POST,
            "/api/v1/agents/create",
            Some(json!({"agent": agent_draft("x", "d", "p")})),
        ),
        (
            Method::POST,
            "/api/v1/agents/update",
            Some(json!({"agent": agent_draft("x", "d", "p")})),
        ),
        (
            Method::POST,
            "/api/v1/agents/delete",
            Some(json!({"id": "x", "storage": "inline"})),
        ),
    ] {
        let mut request = client.request(method, url(&listener, suffix));
        if let Some(payload) = payload {
            request = request.json(&payload);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 401, "{suffix} must require auth");
    }

    // Origin is verified even with a valid cookie.
    let wrong = client
        .get(url(&listener, "/api/v1/agents/reviewer"))
        .header("cookie", &token)
        .header("x-mom-session", "1")
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 403);

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn create_update_delete_global_and_project_writes_rejected() {
    let (home, mut listener, token, client, origin) = start().await;
    seed(home.path());
    let before = opencode_bytes(home.path());

    // Global create succeeds and returns an explicit snapshot.
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/create",
        Some(json!({ "agent": agent_draft(AGENT_ID, "created", "You are helpful") })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = body_of(response).await;
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["id"], json!(AGENT_ID));
    assert_eq!(body["data"]["source"], json!("inline"));
    assert_eq!(body["data"]["storage"], json!("inline"));
    assert_eq!(body["data"]["description"], json!("created"));
    assert_no_canary(&body);
    assert_ne!(opencode_bytes(home.path()), before, "create must persist");

    let created_bytes = opencode_bytes(home.path());

    // Read back the frozen source/content used as the update snapshot.
    let response = send(
        Method::GET,
        &listener,
        &client,
        &token,
        &origin,
        &format!("/api/v1/agents/{AGENT_ID}"),
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = body_of(response).await;
    let expected_path = body["data"]["sources"][0]["resolvedPath"]
        .as_str()
        .unwrap()
        .to_owned();
    let expected_content = body["data"]["sources"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!expected_path.is_empty());
    assert!(!expected_content.is_empty());

    // Stale snapshot is rejected as validation failure; bytes are preserved.
    let mut stale = agent_draft(AGENT_ID, "edited", "edited prompt");
    stale["mutation"]["expectedPath"] = json!(expected_path);
    stale["mutation"]["expectedContent"] = json!("STALE_CONTENT_THAT_NEVER_MATCHED");
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/update",
        Some(json!({ "agent": stale })),
    )
    .await;
    assert_eq!(response.status(), 500);
    let body = body_of(response).await;
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("configuration_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(
        opencode_bytes(home.path()),
        created_bytes,
        "stale update rewrote config"
    );

    // Correct explicit snapshot applies.
    let mut valid = agent_draft(AGENT_ID, "edited", "edited prompt");
    valid["mutation"]["expectedPath"] = json!(expected_path);
    valid["mutation"]["expectedContent"] = json!(expected_content);
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/update",
        Some(json!({ "agent": valid })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = body_of(response).await;
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["description"], json!("edited"));
    assert_no_canary(&body);
    assert_ne!(
        opencode_bytes(home.path()),
        created_bytes,
        "update must persist"
    );

    let edited_bytes = opencode_bytes(home.path());

    // Project-scoped create/update/delete are refused before any write.
    for (suffix, payload) in [
        (
            "/api/v1/agents/create",
            json!({ "agent": agent_draft("project-agent", "d", "p"), "projectId": PROJECT }),
        ),
        (
            "/api/v1/agents/update",
            json!({ "agent": agent_draft(AGENT_ID, "d", "p"), "projectId": PROJECT }),
        ),
        (
            "/api/v1/agents/delete",
            json!({ "id": AGENT_ID, "storage": "inline", "projectId": PROJECT }),
        ),
    ] {
        let response = send(
            Method::POST,
            &listener,
            &client,
            &token,
            &origin,
            suffix,
            Some(payload),
        )
        .await;
        assert_eq!(
            response.status(),
            400,
            "{suffix} must reject project writes"
        );
        let body = body_of(response).await;
        assert_eq!(body["ok"], json!(false));
        assert_eq!(body["error"]["code"], json!("validation_failed"));
        assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
        assert_eq!(
            opencode_bytes(home.path()),
            edited_bytes,
            "{suffix} wrote config"
        );
    }

    // Global delete removes the agent.
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/delete",
        Some(json!({ "id": AGENT_ID, "storage": "inline" })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = body_of(response).await;
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_no_canary(&body);

    let response = send(
        Method::GET,
        &listener,
        &client,
        &token,
        &origin,
        &format!("/api/v1/agents/{AGENT_ID}"),
        None,
    )
    .await;
    assert_eq!(response.status(), 404);
    let body = body_of(response).await;
    assert_eq!(body["error"]["code"], json!("not_found"));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn list_returns_safe_summaries_while_detail_retains_exact_snapshot() {
    let (home, mut listener, token, client, origin) = start().await;
    seed(home.path());

    // Detail: exact explicit editor snapshot, including frozen source content.
    let detail = body_of(
        send(
            Method::GET,
            &listener,
            &client,
            &token,
            &origin,
            "/api/v1/agents/reviewer",
            None,
        )
        .await,
    )
    .await;
    let detail_data = &detail["data"];
    assert_eq!(detail_data["id"], json!("reviewer"));
    assert_eq!(detail_data["prompt"], json!(AGENT_PROMPT_CANARY));
    assert!(detail_data["effective"].is_object());
    assert!(detail_data["sources"][0]["content"].is_string());
    assert!(detail_data["sources"][0]["raw"].is_object());

    // List: safe summary only; no prompt, effective, raw, inline, markdown, content.
    let response = send(
        Method::GET,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents",
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = body_of(response).await;
    assert_eq!(body["ok"], json!(true));
    let list = body["data"].as_array().unwrap();
    let reviewer = list
        .iter()
        .find(|entry| entry["id"] == json!("reviewer"))
        .expect("reviewer must be listed");
    assert_eq!(reviewer["source"], json!("inline"));
    assert_eq!(reviewer["modelRef"], json!("acme/fast"));
    assert_eq!(reviewer["mode"], json!("primary"));
    assert_eq!(reviewer["description"], json!("review code"));
    assert_eq!(reviewer["color"], json!("#123456"));
    assert_eq!(reviewer["disabled"], json!(false));
    assert_eq!(reviewer["hidden"], json!(false));
    for forbidden in [
        "prompt",
        "effective",
        "raw",
        "content",
        "inline",
        "markdown",
        "permissions",
        "steps",
    ] {
        assert!(
            reviewer.get(forbidden).is_none(),
            "list summary leaked `{forbidden}`: {reviewer}"
        );
    }
    let serialized = reviewer.to_string();
    assert!(!serialized.contains(AGENT_PROMPT_CANARY));
    assert!(!serialized.contains(SK_CANARY));
    // sources/overrides are present but empty projection arrays.
    assert_eq!(reviewer["sources"], json!([]));
    assert_eq!(reviewer["overrides"], json!([]));

    listener.shutdown().await.unwrap();
}

/// R-007: agent write routes accept payloads above the 4 KiB router default
/// (an update's `expectedContent` precondition can be the full config) and
/// reject payloads above the per-route allowance with `not_dispatched`.
#[tokio::test]
async fn write_routes_accept_above_default_and_reject_above_allowance() {
    let (home, mut listener, token, client, origin) = start().await;
    seed(home.path());

    // A 6 KiB create body is above the 4 KiB default but well under the
    // 256 KiB agent write allowance. It must be accepted (then fail validation
    // at the domain layer for an invalid id, proving the body was parsed).
    let big_prompt = "x".repeat(6_000);
    let create = json!({ "agent": agent_draft("valid-id", "d", &big_prompt) });
    let create_size = serde_json::to_vec(&create).unwrap().len();
    assert!(create_size > 4096, "create body must exceed 4 KiB default");
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/create",
        Some(create),
    )
    .await;
    assert_eq!(
        response.status(),
        200,
        "create above 4 KiB must be accepted (size {create_size})"
    );
    let body = body_of(response).await;
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["id"], json!("valid-id"));
    let after_create = opencode_bytes(home.path());
    let before_update = after_create.clone();

    // Read back the snapshot used as the update precondition.
    let response = send(
        Method::GET,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/valid-id",
        None,
    )
    .await;
    assert_eq!(response.status(), 200);
    let body = body_of(response).await;
    let expected_path = body["data"]["sources"][0]["resolvedPath"]
        .as_str()
        .unwrap()
        .to_owned();
    let expected_content = body["data"]["sources"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();

    // An update carrying the full `expectedContent` snapshot (which is the
    // whole serialized inline config) must be accepted even though it exceeds
    // the 4 KiB default. It applies successfully.
    let mut valid = agent_draft("valid-id", "edited", "edited prompt");
    valid["mutation"]["expectedPath"] = json!(expected_path);
    valid["mutation"]["expectedContent"] = json!(expected_content);
    let update = json!({ "agent": valid });
    let update_size = serde_json::to_vec(&update).unwrap().len();
    assert!(update_size > 4096, "update body must exceed 4 KiB default");
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/update",
        Some(update),
    )
    .await;
    assert_eq!(
        response.status(),
        200,
        "update above 4 KiB must be accepted (size {update_size})"
    );
    let body = body_of(response).await;
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["description"], json!("edited"));
    assert_ne!(
        opencode_bytes(home.path()),
        before_update,
        "update must persist"
    );

    // A payload above the 256 KiB allowance is rejected before dispatch as
    // payload_too_large with a not_dispatched outcome.
    // 300 KiB prompt exceeds the 256 KiB allowance (262144 bytes) even with the
    // small JSON envelope overhead from agent_draft.
    let oversized = "x".repeat(300_000);
    let oversized_create = json!({ "agent": agent_draft("oversized", "d", &oversized) });
    let after_update = opencode_bytes(home.path());
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/create",
        Some(oversized_create),
    )
    .await;
    assert_eq!(response.status(), 413);
    let body = body_of(response).await;
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("payload_too_large"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    // Config unchanged by the rejected oversized create.
    assert_eq!(
        opencode_bytes(home.path()),
        after_update,
        "rejected payload must not mutate config"
    );

    listener.shutdown().await.unwrap();
}

/// R-007: small agent writes (list, delete) remain under the 4 KiB default
/// and an oversized delete is rejected as not_dispatched.
#[tokio::test]
async fn delete_route_rejects_oversized_body_as_not_dispatched() {
    let (home, mut listener, token, client, origin) = start().await;
    seed(home.path());
    let before = opencode_bytes(home.path());

    // Delete carries no large precondition; it stays under the 4 KiB default.
    let oversized = "x".repeat(6_000);
    let oversized_delete = json!({ "id": oversized, "storage": "inline" });
    let response = send(
        Method::POST,
        &listener,
        &client,
        &token,
        &origin,
        "/api/v1/agents/delete",
        Some(oversized_delete),
    )
    .await;
    assert_eq!(response.status(), 413);
    let body = body_of(response).await;
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("payload_too_large"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(
        opencode_bytes(home.path()),
        before,
        "rejected delete must not write"
    );

    listener.shutdown().await.unwrap();
}
