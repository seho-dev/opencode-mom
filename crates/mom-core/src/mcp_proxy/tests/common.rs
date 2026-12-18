#![allow(deprecated)]

pub(crate) use std::collections::HashMap;
pub(crate) use std::sync::Arc;
pub(crate) use std::time::Duration;

pub(crate) use futures::StreamExt;
pub(crate) use rmcp::model::*;
pub(crate) use serde_json::{json, Value};
pub(crate) use tokio::net::TcpListener;
pub(crate) use tokio::sync::mpsc;

pub(crate) use crate::http_server::{auth, HttpServer, MomHttpSettings};
pub(crate) use crate::mcp_proxy::config::{
    save_config, GatewaySettings, ProxyConfig, ProxyProtocol, ProxyServiceConfig, ServiceTimeouts,
};
pub(crate) use crate::mcp_proxy::process::OwnerBudget;
pub(crate) use crate::mcp_proxy::router;
pub(crate) use crate::mcp_proxy::session::{LegacySessionManager, Observation};
pub(crate) use crate::mcp_proxy::ProxyService;

pub(crate) fn test_peer_binary() -> String {
    let exe = format!("mcp-test-peer{}", std::env::consts::EXE_SUFFIX);
    // Candidate 1: the workspace target relative to this crate's manifest (compile-time path).
    // The custom cargo setup builds examples into <workspace>/target/<profile>/examples/ while the
    // test binary itself lands in a build-script out dir, so relative-to-current_exe alone fails.
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for profile in ["debug", "release"] {
        let mut path = manifest.to_path_buf();
        path.pop(); // crates/
        path.pop(); // workspace root
        path.push("target");
        path.push(profile);
        path.push("examples");
        path.push(&exe);
        if path.is_file() {
            return path.to_string_lossy().to_string();
        }
    }
    // Candidate 2: standard cargo layout relative to the running test binary.
    let mut path = std::env::current_exe().expect("current test exe");
    path.pop();
    if path.ends_with("deps") {
        path.pop();
    }
    path.push("examples");
    path.push(&exe);
    let result = path.to_string_lossy().to_string();
    // Validate the executable exists - fail early if it doesn't instead of failing
    // during process spawn with a confusing error
    if !std::path::Path::new(&result).is_file() {
        panic!(
            "mcp-test-peer executable not found at {} (expected location for test binaries)",
            result
        );
    }
    result
}

pub(crate) const DEADLINE: Duration = Duration::from_secs(8);
pub(crate) const MODERN: &str = "2026-07-28";
pub(crate) const LEGACY: &str = "2025-11-25";

pub(crate) type SseReader = std::pin::Pin<
    Box<dyn futures::Stream<Item = Result<sse_stream::Sse, sse_stream::Error>> + Send>,
>;

pub(crate) struct TestServer {
    pub(crate) url: String,
    pub(crate) raw_token: String,
    pub(crate) budget: OwnerBudget,
    pub(crate) legacy_sessions: LegacySessionManager,
    pub(crate) events: mpsc::UnboundedReceiver<Observation>,
    pub(crate) http: HttpServer,
    pub(crate) proxy: Arc<ProxyService>,
    pub(crate) _temp: tempfile::TempDir,
}

impl TestServer {
    pub(crate) async fn start(max_units: usize) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let config_path = temp.path().join("mcp-proxy.json");

        let port = unused_port().await;

        let peer_bin = test_peer_binary();

        let services = vec![
            ProxyServiceConfig {
                id: "legacy-svc".into(),
                name: "Legacy Service".into(),
                enabled: true,
                command: vec![peer_bin.clone(), "legacy".into(), "leg-tag".into()],
                cwd: temp.path().to_string_lossy().to_string(),
                environment: HashMap::new(),
                protocol: ProxyProtocol::Legacy,
                timeouts: ServiceTimeouts::default(),
            },
            ProxyServiceConfig {
                id: "modern-svc".into(),
                name: "Modern Service".into(),
                enabled: true,
                command: vec![peer_bin.clone(), "modern".into(), "mod-tag".into()],
                cwd: temp.path().to_string_lossy().to_string(),
                environment: HashMap::new(),
                protocol: ProxyProtocol::Modern,
                timeouts: ServiceTimeouts::default(),
            },
            ProxyServiceConfig {
                id: "disabled-svc".into(),
                name: "Disabled Service".into(),
                enabled: false,
                command: vec![peer_bin, "modern".into(), "dis-tag".into()],
                cwd: temp.path().to_string_lossy().to_string(),
                environment: HashMap::new(),
                protocol: ProxyProtocol::Modern,
                timeouts: ServiceTimeouts::default(),
            },
        ];

        let config = ProxyConfig {
            schema_version: 1,
            revision: 1,
            gateway: GatewaySettings {
                enabled: true,
                idle_timeout_secs: 300,
                max_units,
            },
            services,
        };

        save_config(&config_path, &config).unwrap();

        let (tx, rx) = mpsc::unbounded_channel();
        let mut proxy = ProxyService::new_with_path(config_path).unwrap();
        proxy.events = Some(tx);
        let proxy = Arc::new(proxy);
        let budget = proxy.budget().clone();
        let legacy_sessions = proxy.legacy_sessions().clone();
        let http =
            HttpServer::new_with_path(temp.path().join("mom-http.json"), router((*proxy).clone()))
                .unwrap();
        let raw_token = http.rotate_key(async { Ok(()) }).await.unwrap();
        http.set_settings(MomHttpSettings {
            port,
            allow_lan: false,
        })
        .await
        .unwrap();

        Self {
            url: format!("http://127.0.0.1:{port}/mcp-proxy"),
            raw_token,
            budget,
            legacy_sessions,
            events: rx,
            http,
            proxy,
            _temp: temp,
        }
    }

    pub(crate) async fn event(&mut self) -> Observation {
        tokio::time::timeout(DEADLINE, self.events.recv())
            .await
            .expect("event timeout")
            .expect("event sender closed")
    }

    pub(crate) async fn legacy_session(&self) -> Arc<crate::mcp_proxy::session::LegacySession> {
        let response = http_client()
            .post(format!("{}?server=legacy-svc", self.url))
            .bearer_auth(&self.raw_token)
            .json(&initialize(LEGACY))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let id = response.headers()["Mcp-Session-Id"].to_str().unwrap();
        // Retry get_session briefly to handle races with concurrent shutdown
        tokio::time::timeout(DEADLINE, async move {
            loop {
                if let Some(session) = self.legacy_sessions.get_session(id).await {
                    return session;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("session not found before shutdown deadline")
    }

    pub(crate) async fn legacy_session_with_id(
        &self,
    ) -> (Arc<crate::mcp_proxy::session::LegacySession>, String) {
        let response = http_client()
            .post(format!("{}?server=legacy-svc", self.url))
            .bearer_auth(&self.raw_token)
            .json(&initialize(LEGACY))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let id = response.headers()["Mcp-Session-Id"]
            .to_str()
            .unwrap()
            .to_owned();
        // Retry get_session briefly to handle races with concurrent shutdown
        let id_clone = id.clone();
        let session = tokio::time::timeout(DEADLINE, async move {
            loop {
                if let Some(session) = self.legacy_sessions.get_session(&id_clone).await {
                    return session;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("session not found before shutdown deadline");
        (session, id)
    }

    pub(crate) async fn close(self) {
        let (http, proxy) =
            tokio::join!(self.http.shutdown(DEADLINE), self.proxy.shutdown(DEADLINE));
        http.unwrap();
        proxy.unwrap();
    }
}

pub(crate) async fn unused_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

pub(crate) fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap()
}

pub(crate) fn metadata(client: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": MODERN,
        "io.modelcontextprotocol/clientCapabilities": {"roots": {"listChanged": true}},
        "io.modelcontextprotocol/clientInfo": {"name": client, "version": "0.0.0"},
        "progressToken": "same-token",
    })
}

pub(crate) fn call(id: u64, name: &str, meta: Option<Value>) -> Value {
    let mut value = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": name,
            "arguments": {"test": true}
        }
    });
    if let Some(meta) = meta {
        value["params"]["_meta"] = meta;
    }
    value
}

pub(crate) fn initialize(version: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": version,
            "capabilities": {},
            "clientInfo": {"name": "test-client", "version": "0.0.0"}
        }
    })
}

pub(crate) async fn next_sse(response: &mut SseReader) -> Value {
    loop {
        let event = tokio::time::timeout(DEADLINE, response.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Some(data) = event.data.filter(|data| !data.is_empty()) {
            let message: ServerJsonRpcMessage =
                serde_json::from_str(&data).expect("official rmcp server model");

            return serde_json::to_value(message).unwrap();
        }
    }
}

pub(crate) async fn until_result(response: &mut SseReader) -> Value {
    loop {
        let wire = next_sse(response).await;
        if wire.get("result").is_some() || wire.get("error").is_some() {
            return wire;
        }
    }
}

// -----------------------------------------------------------------------------
// Test 1: Inbound Pipeline Security Gates (Zero Process Spawns)
// -----------------------------------------------------------------------------

pub(crate) async fn update_http_settings(
    http: crate::http_server::HttpServer,
    proxy: ProxyService,
    settings: crate::http_server::MomHttpSettings,
) -> Result<(), crate::error::AppError> {
    http.set_settings_with_cleanup(settings, async move { proxy.revoke_http_requests().await })
        .await
}
pub(crate) async fn rotate_http_key(
    http: crate::http_server::HttpServer,
    proxy: ProxyService,
) -> Result<String, crate::error::AppError> {
    http.rotate_key(async move { proxy.revoke_http_requests().await })
        .await
}
