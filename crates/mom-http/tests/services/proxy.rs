//! Focused socket-level coverage for `/api/v1/proxy/*` and
//! `/api/v1/external-http/*`.
//!
//! Two modes share one management-listener harness:
//! - no owner handles (desktop `setup_http` unsupported): every route is 503,
//!   mutations are `not_dispatched`;
//! - injected temp `ProxyService` + `HttpServer` (same handle injected for both
//!   proxy and external-http routes): success, stale-revision and auth
//!   isolation. The injected HttpServer carries `router((*proxy).clone())` and is bound,
//!   but **no child MCP service is configured**, so no command/native process
//!   is ever started. Cleanup shuts down both runtimes and joins proxy cleanup.

use std::sync::Arc;
use std::time::Duration;

use mom_core::http_server::{HttpServer, MomHttpSettings};
use mom_core::mcp_proxy::dto::McpProxyServerDto;
use mom_core::mcp_proxy::router;
use mom_core::mcp_proxy::ProxyService;
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::OwnerHooks;
use reqwest::{Client, Method, Response};
use serde_json::{json, Value};

const CLEANUP: Duration = Duration::from_secs(8);

async fn unused_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

struct Harness {
    _home: tempfile::TempDir,
    listener: Listener,
    cookie: String,
    client: Client,
    origin: String,
    proxy: Option<Arc<ProxyService>>,
    http: Option<Arc<HttpServer>>,
}

impl Harness {
    fn req(&self, method: Method, suffix: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{suffix}", self.origin))
            .header("origin", &self.origin)
    }

    async fn get(&self, suffix: &str) -> Response {
        self.req(Method::GET, suffix)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .send()
            .await
            .unwrap()
    }

    async fn post(&self, suffix: &str, body: Value) -> Response {
        self.req(Method::POST, suffix)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn put(&self, suffix: &str, body: Value) -> Response {
        self.req(Method::PUT, suffix)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    /// PUT a pre-serialized body so tests can control exact byte size.
    async fn put_raw(&self, suffix: &str, body: String) -> Response {
        self.req(Method::PUT, suffix)
            .header("cookie", &self.cookie)
            .header("x-mom-session", "1")
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap()
    }

    fn proxy(&self) -> &Arc<ProxyService> {
        self.proxy.as_ref().expect("injected proxy handle")
    }

    async fn shutdown(mut self) {
        self.listener.shutdown().await.unwrap();
        if let Some(http) = &self.http {
            http.shutdown(CLEANUP).await.unwrap();
        }
        if let Some(proxy) = &self.proxy {
            proxy.shutdown(CLEANUP).await.unwrap();
            proxy.join_cleanup().await;
        }
    }
}

async fn start(inject: bool) -> Harness {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let (mut hooks, proxy, http) = if inject {
        // Same-handle injection: both the proxy and external-http routes see
        // the one proxy/http pair. The HttpServer carries router((*proxy).clone()) but
        // no service is configured, so it never spawns a child process.
        let proxy = Arc::new(ProxyService::new(&paths).unwrap());
        let http = Arc::new(HttpServer::new(&paths, router((*proxy).clone())).unwrap());
        http.rotate_key(async { Ok(()) }).await.unwrap();
        http.set_settings(MomHttpSettings {
            port: unused_port().await,
            allow_lan: false,
        })
        .await
        .unwrap();
        http.start().await.unwrap();
        (
            OwnerHooks {
                proxy: Some(proxy.clone()),
                http: Some(http.clone()),
                ..OwnerHooks::default()
            },
            Some(proxy),
            Some(http),
        )
    } else {
        (OwnerHooks::default(), None, None)
    };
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
    Harness {
        _home: home,
        listener,
        cookie,
        client,
        origin,
        proxy,
        http,
    }
}

fn assert_unavailable(body: &Value, mutation: bool) {
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("unsupported_capability"));
    if mutation {
        assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    } else {
        assert!(body.get("outcome").is_none());
    }
}

fn sample_server(id: &str) -> McpProxyServerDto {
    McpProxyServerDto {
        id: id.into(),
        name: "Sample".into(),
        enabled: true,
        command: vec!["opencode-mcp-test-peer".into()],
        cwd: String::new(),
        env: Default::default(),
        protocol: "modern".into(),
        startup_timeout: 30,
        execution_timeout: 300,
    }
}

#[tokio::test]
async fn read_routes_are_unsupported_without_owner_handles() {
    let harness = start(false).await;
    for suffix in [
        "/api/v1/proxy/state",
        "/api/v1/proxy/settings",
        "/api/v1/proxy/processes",
        "/api/v1/proxy/servers/any-id",
        "/api/v1/external-http/settings",
    ] {
        let response = harness.get(suffix).await;
        assert_eq!(response.status(), 503, "route {suffix}");
        assert_unavailable(&response.json().await.unwrap(), false);
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn write_routes_are_not_dispatched_without_owner_handles() {
    let harness = start(false).await;

    let response = harness
        .put(
            "/api/v1/proxy/settings",
            json!({
                "settings": { "enabled": false, "idleTimeout": 300, "maxUnits": 16 },
                "expectedRevision": 0,
            }),
        )
        .await;
    assert_eq!(response.status(), 503);
    assert_unavailable(&response.json().await.unwrap(), true);

    let response = harness
        .put(
            "/api/v1/external-http/settings",
            json!({ "port": 18765, "allowLan": false }),
        )
        .await;
    assert_eq!(response.status(), 503);
    assert_unavailable(&response.json().await.unwrap(), true);

    for suffix in [
        "/api/v1/proxy/servers/create",
        "/api/v1/proxy/servers/update",
        "/api/v1/proxy/processes/close",
        "/api/v1/external-http/key/rotate",
    ] {
        let body = match suffix {
            "/api/v1/proxy/processes/close" => {
                json!({ "unitId": "missing-unit", "expectedGeneration": 1 })
            }
            "/api/v1/external-http/key/rotate" => json!({}),
            _ => json!({ "server": sample_server("svc-1"), "expectedRevision": 1 }),
        };
        let response = harness.post(suffix, body).await;
        assert_eq!(response.status(), 503, "route {suffix}");
        assert_unavailable(&response.json().await.unwrap(), true);
    }
    // `import` is read-only (config paths, not owner handles): missing server
    // yields 404 without touching state, not unsupported_capability.
    let response = harness
        .post(
            "/api/v1/proxy/servers/import",
            json!({ "sourceScope": "global", "serverName": "missing-server" }),
        )
        .await;
    assert_eq!(response.status(), 404, "import");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("not_found"));
    assert!(body.get("outcome").is_none());

    harness.shutdown().await;
}

#[tokio::test]
async fn proxy_routes_require_authentication_before_reaching_owner_gate() {
    let harness = start(false).await;
    for suffix in [
        "/api/v1/proxy/state",
        "/api/v1/proxy/settings",
        "/api/v1/proxy/processes",
        "/api/v1/proxy/servers/any-id",
        "/api/v1/external-http/settings",
    ] {
        let response = harness.req(Method::GET, suffix).send().await.unwrap();
        assert_eq!(response.status(), 401, "route {suffix}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["ok"], json!(false));
        assert_eq!(body["error"]["code"], json!("unauthenticated"));
    }
    for suffix in [
        "/api/v1/proxy/processes/close",
        "/api/v1/proxy/servers/import",
        "/api/v1/external-http/key/rotate",
    ] {
        let response = harness.req(Method::POST, suffix).send().await.unwrap();
        assert_eq!(response.status(), 401, "route {suffix}");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["ok"], json!(false));
        assert_eq!(body["error"]["code"], json!("unauthenticated"));
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn injected_handles_serve_state_settings_and_external_http() {
    let harness = start(true).await;

    let response = harness.get("/api/v1/proxy/settings").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["data"]["revision"], json!(1));

    let response = harness.get("/api/v1/proxy/state").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["data"]["desired"], json!(false));
    assert_eq!(body["data"]["totalServices"], json!(0));

    let response = harness.get("/api/v1/external-http/settings").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["data"]["allowLan"], json!(false));

    harness.shutdown().await;
}

#[tokio::test]
async fn injected_handle_writes_apply_with_applied_outcome() {
    let harness = start(true).await;

    let response = harness
        .put(
            "/api/v1/proxy/settings",
            json!({
                "settings": { "enabled": false, "idleTimeout": 300, "maxUnits": 16 },
                "expectedRevision": 1,
            }),
        )
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));

    let config = harness.proxy().config().await;
    assert_eq!(config.revision, 2);
    assert_eq!(config.gateway.idle_timeout_secs, 300);
    assert_eq!(config.gateway.max_units, 16);

    let port = unused_port().await;
    let response = harness
        .put(
            "/api/v1/external-http/settings",
            json!({ "port": port, "allowLan": false }),
        )
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(harness.http.as_ref().unwrap().settings().await.port, port);

    harness.shutdown().await;
}

#[tokio::test]
async fn stale_revision_is_not_dispatched_and_does_not_mutate() {
    let harness = start(true).await;

    let response = harness
        .put(
            "/api/v1/proxy/settings",
            json!({
                "settings": { "enabled": true, "idleTimeout": 60, "maxUnits": 4 },
                "expectedRevision": 99,
            }),
        )
        .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    let config = harness.proxy().config().await;
    assert_eq!(config.revision, 1);
    assert!(!config.gateway.enabled);
    assert_eq!(config.gateway.idle_timeout_secs, 300);

    harness.shutdown().await;
}

#[tokio::test]
async fn proxy_server_crud_respects_revision_and_readback() {
    let harness = start(true).await;
    let server = sample_server("svc-1");

    let response = harness
        .post(
            "/api/v1/proxy/servers/create",
            json!({ "server": server, "expectedRevision": 1 }),
        )
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["id"], json!("svc-1"));
    assert_eq!(harness.proxy().config().await.revision, 2);

    let response = harness.get("/api/v1/proxy/servers/svc-1").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["id"], json!("svc-1"));

    let response = harness
        .post(
            "/api/v1/proxy/servers/delete",
            json!({ "id": "svc-1", "expectedRevision": 1 }),
        )
        .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(harness.proxy().config().await.services.len(), 1);

    let response = harness
        .post(
            "/api/v1/proxy/servers/delete",
            json!({ "id": "svc-1", "expectedRevision": 2 }),
        )
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(harness.proxy().config().await.services.len(), 0);
    assert_eq!(harness.proxy().config().await.revision, 3);

    harness.shutdown().await;
}

#[tokio::test]
async fn injected_management_token_does_not_authenticate_external_listener() {
    let harness = start(true).await;

    let addr = harness.http.as_ref().unwrap().bound_addr().await.unwrap();
    let response = harness
        .client
        .get(format!("http://{addr}/mcp-proxy?server=svc-1"))
        .header("cookie", &harness.cookie)
        .header("x-mom-session", "1")
        .header("origin", format!("http://{addr}"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401, "management token must not open MCP");

    harness.shutdown().await;
}

#[tokio::test]
async fn injected_processes_and_close_report_no_child_process() {
    let harness = start(true).await;

    let response = harness.get("/api/v1/proxy/processes").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["data"]["generation"], json!(1));
    assert_eq!(body["data"]["processes"], json!([]));

    let response = harness
        .post(
            "/api/v1/proxy/processes/close",
            json!({ "unitId": "missing-unit", "expectedGeneration": 1 }),
        )
        .await;
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("not_found"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(harness.proxy().config().await.revision, 1);

    let response = harness
        .post(
            "/api/v1/proxy/processes/close",
            json!({ "unitId": "missing-unit", "expectedGeneration": 99 }),
        )
        .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));

    harness.shutdown().await;
}

#[tokio::test]
async fn injected_import_is_read_only_and_does_not_change_config() {
    let harness = start(true).await;

    let response = harness
        .post(
            "/api/v1/proxy/servers/import",
            json!({ "sourceScope": "global", "serverName": "missing-server" }),
        )
        .await;
    assert_eq!(response.status(), 404);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("not_found"));
    assert!(body.get("outcome").is_none());
    let config = harness.proxy().config().await;
    assert_eq!(config.revision, 1);
    assert!(config.services.is_empty());

    harness.shutdown().await;
}

#[tokio::test]
async fn injected_key_rotate_applies_and_management_auth_still_works() {
    let harness = start(true).await;

    let response = harness
        .post("/api/v1/external-http/key/rotate", json!({}))
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    let first = body["data"]
        .as_str()
        .expect("rotated key string")
        .to_owned();
    assert!(!first.is_empty());

    let response = harness
        .post("/api/v1/external-http/key/rotate", json!({}))
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    let second = body["data"]
        .as_str()
        .expect("rotated key string")
        .to_owned();
    assert_ne!(second, first);

    // Management token is independent: rotation must not invalidate it.
    let response = harness.get("/api/v1/proxy/settings").await;
    assert_eq!(response.status(), 200);

    harness.shutdown().await;
}

#[tokio::test]
async fn injected_server_update_respects_revision_and_readback() {
    let harness = start(true).await;

    let response = harness
        .post(
            "/api/v1/proxy/servers/create",
            json!({ "server": sample_server("svc-1"), "expectedRevision": 1 }),
        )
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));

    let mut updated = sample_server("svc-1");
    updated.name = "Renamed".into();
    let response = harness
        .post(
            "/api/v1/proxy/servers/update",
            json!({ "server": updated, "expectedRevision": 2 }),
        )
        .await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(body["data"]["name"], json!("Renamed"));
    assert_eq!(harness.proxy().config().await.revision, 3);

    let response = harness.get("/api/v1/proxy/servers/svc-1").await;
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["name"], json!("Renamed"));

    let response = harness
        .post(
            "/api/v1/proxy/servers/update",
            json!({ "server": updated, "expectedRevision": 2 }),
        )
        .await;
    assert_eq!(response.status(), 400);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    let config = harness.proxy().config().await;
    assert_eq!(config.revision, 3);
    assert_eq!(config.services[0].name, "Renamed");

    harness.shutdown().await;
}

/// R-012: proxy server create/update accept payloads above the 4 KiB router
/// default and reject payloads above the 64 KiB per-route allowance with
/// `not_dispatched`.
#[tokio::test]
async fn proxy_write_routes_accept_above_default_and_reject_above_allowance() {
    let harness = start(true).await;

    // Build a server DTO whose env map pushes the JSON body above 4 KiB.
    let mut big_server = sample_server("svc-budget");
    // Inject enough env vars to exceed 4 KiB while staying under 64 KiB.
    let val = "v".repeat(200);
    for i in 0..25 {
        big_server
            .env
            .insert(format!("ENV_KEY_{i:03}"), val.clone());
    }
    let body = json!({ "server": big_server, "expectedRevision": 1 });
    let body_size = serde_json::to_vec(&body).unwrap().len();
    assert!(body_size > 4096, "create body must exceed 4 KiB default");
    assert!(
        body_size < 64 * 1024,
        "create body must stay under 64 KiB limit"
    );

    // Should be accepted and the conflict detection correctly applied.
    let response = harness.post("/api/v1/proxy/servers/create", body).await;
    assert_eq!(
        response.status(),
        200,
        "create above 4 KiB must succeed (size {body_size})"
    );
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["outcome"]["disposition"], json!("applied"));
    assert_eq!(harness.proxy().config().await.services.len(), 1);

    // Build a request well above the 64 KiB allowance.
    let huge_val = "x".repeat(600);
    let mut big_env = std::collections::HashMap::new();
    for i in 0..150 {
        big_env.insert(format!("HUGE_KEY_{i:04}"), huge_val.clone());
    }
    let mut oversized_server = sample_server("svc-oversized");
    oversized_server.env = big_env;
    let oversized_body = json!({ "server": oversized_server, "expectedRevision": 2 });
    let oversized_size = serde_json::to_vec(&oversized_body).unwrap().len();
    assert!(
        oversized_size > 64 * 1024,
        "must exceed 64 KiB limit (actual {oversized_size})"
    );

    let response = harness
        .post("/api/v1/proxy/servers/create", oversized_body)
        .await;
    assert_eq!(response.status(), 413);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("payload_too_large"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    // Config unchanged: the rejected create did not modify state.
    assert_eq!(harness.proxy().config().await.services.len(), 1);
    assert_eq!(harness.proxy().config().await.revision, 2);

    harness.shutdown().await;
}

/// R-012: the settings save route accepts a body above the 4 KiB router
/// default and rejects a body above the 64 KiB per-route allowance with
/// `not_dispatched`. `SettingsWrite` uses `deny_unknown_fields`, so padding is
/// added as leading JSON whitespace, which counts toward the body limit but is
/// ignored by serde.
#[tokio::test]
async fn proxy_settings_save_respects_allowance() {
    let harness = start(true).await;
    let body = serde_json::to_string(&json!({
        "settings": { "enabled": false, "idleTimeout": 300, "maxUnits": 16 },
        "expectedRevision": 1,
    }))
    .unwrap();

    // Above the 4 KiB default, below the 64 KiB allowance: must be dispatched.
    let padded = format!("{}{}", " ".repeat(5_000), body);
    assert!(padded.len() > 4096 && padded.len() < 64 * 1024);
    let response = harness.put_raw("/api/v1/proxy/settings", padded).await;
    assert_eq!(
        response.status(),
        200,
        "5 KiB settings body must be accepted"
    );
    let result: Value = response.json().await.unwrap();
    assert_eq!(result["ok"], json!(true));
    assert_eq!(result["outcome"]["disposition"], json!("applied"));
    assert_eq!(harness.proxy().config().await.revision, 2);

    // Above the 64 KiB allowance: rejected before dispatch, state unchanged.
    let oversized = format!("{}{}", " ".repeat(70 * 1024), body);
    assert!(oversized.len() > 64 * 1024);
    let response = harness.put_raw("/api/v1/proxy/settings", oversized).await;
    assert_eq!(
        response.status(),
        413,
        "settings body above 64 KiB must be rejected"
    );
    let result: Value = response.json().await.unwrap();
    assert_eq!(result["ok"], json!(false));
    assert_eq!(result["error"]["code"], json!("payload_too_large"));
    assert_eq!(result["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(harness.proxy().config().await.revision, 2);

    harness.shutdown().await;
}
