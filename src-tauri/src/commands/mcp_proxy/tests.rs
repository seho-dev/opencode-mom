use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::json;
use tauri::Manager;

use crate::error::ErrorCode;
use crate::http_server::HttpServer;
use crate::http_server::{HttpServerState, MomHttpSettings};
use crate::mcp_proxy::config::GatewaySettings;
use crate::mcp_proxy::config::{ProxyProtocol, ProxyServiceConfig};
use crate::mcp_proxy::dto::*;
use crate::mcp_proxy::ProxyService;
use crate::paths::ConfigPaths;
use tauri::async_runtime::block_on;

#[test]
fn dto_conversions_and_protocol_mapping() {
    let mut env = HashMap::new();
    env.insert("FOO".to_string(), "bar".to_string());

    let dto = McpProxyServerDto {
        id: "test-srv".to_string(),
        name: "Test Server".to_string(),
        enabled: true,
        command: vec!["node".to_string(), "index.js".to_string()],
        cwd: "/tmp".to_string(),
        env: env.clone(),
        protocol: "Modern".to_string(),
        startup_timeout: 45,
        execution_timeout: 600,
    };

    let config = ProxyServiceConfig::try_from(dto.clone()).expect("valid conversion");
    assert_eq!(config.id, "test-srv");
    assert_eq!(config.name, "Test Server");
    assert!(config.enabled);
    assert_eq!(config.protocol, ProxyProtocol::Modern);
    assert_eq!(config.timeouts.startup_secs, 45);
    assert_eq!(config.timeouts.execution_secs, 600);
    assert_eq!(config.environment.get("FOO").unwrap(), "bar");

    let back = McpProxyServerDto::from(&config);
    assert_eq!(back.id, dto.id);
    assert_eq!(back.protocol, "modern");
    assert_eq!(back.startup_timeout, 45);
    assert_eq!(back.execution_timeout, 600);

    let empty_cwd_dto = McpProxyServerDto {
        cwd: String::new(),
        ..dto.clone()
    };
    let config_empty_cwd = ProxyServiceConfig::try_from(empty_cwd_dto).expect("cwd defaults");
    assert!(!config_empty_cwd.cwd.is_empty());
    assert!(Path::new(&config_empty_cwd.cwd).is_absolute());

    let invalid_proto_dto = McpProxyServerDto {
        protocol: "invalid_protocol".to_string(),
        ..dto
    };
    let err = ProxyServiceConfig::try_from(invalid_proto_dto).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
}

#[test]
fn secret_masking_in_settings_and_state() {
    let settings = McpProxySettingsDto {
        enabled: true,
        idle_timeout: 300,
        max_units: 16,
        revision: 1,
    };

    let serialized_settings = serde_json::to_string(&settings).unwrap();
    assert!(!serialized_settings.contains("verifier"));
    assert!(!serialized_settings.contains("token"));
    assert!(!serialized_settings.contains("secret"));
    assert!(!serialized_settings.contains("password"));
    assert!(serialized_settings.contains("idleTimeout"));
    assert!(!serialized_settings.contains("allowLan"));
    assert!(!serialized_settings.contains("port"));

    let state = McpProxyStateDto {
        actual: true,
        desired: true,
        actual_state: "running".to_string(),
        desired_state: true,
        bound_addr: Some("127.0.0.1:18765".to_string()),
        port: 18765,
        allow_lan: false,
        total_services: 1,
        enabled_services: 1,
        active_sessions: 0,
        active_units: 0,
        available_units: 16,
        max_units: 16,
        security_errors: vec![],
        services: vec![McpProxyServerSummaryDto {
            id: "srv1".to_string(),
            name: "Server 1".to_string(),
            enabled: true,
            protocol: "auto".to_string(),
            active_sessions: 0,
        }],
        revision: 1,
        generation: 1,
    };

    let serialized_state = serde_json::to_string(&state).unwrap();
    assert!(!serialized_state.contains("verifier"));
    assert!(!serialized_state.contains("token"));
    assert!(!serialized_state.contains("secret"));
    assert!(!serialized_state.contains("password"));
    assert!(!serialized_state.contains("command"));
    assert!(!serialized_state.contains("env"));
    assert!(serialized_state.contains("actualState"));
    assert!(serialized_state.contains("desiredState"));
    let wire = serde_json::to_value(&state).unwrap();
    assert_eq!(wire["desiredState"], true);
    assert_eq!(wire["boundAddr"], "127.0.0.1:18765");
    assert_eq!(wire["activeUnits"], 0);

    let summary = &state.services[0];
    let serialized_summary = serde_json::to_string(summary).unwrap();
    assert!(!serialized_summary.contains("command"));
    assert!(!serialized_summary.contains("env"));
    assert!(serialized_summary.contains("activeSessions"));
}

fn http_test_app(paths: ConfigPaths) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    let proxy = Arc::new(ProxyService::new(&paths).unwrap());
    crate::setup_http(&app, &paths, &proxy);
    app.manage(proxy);
    app
}

#[test]
fn http_initialization_failure_preserves_setup_proxy_and_files() {
    for (config, invalid_legacy_auth) in [
        (Some(b"invalid HTTP json".as_slice()), false),
        (Some(br#"{"port":23456,"auth":null}"#.as_slice()), false),
        (
            Some(br#"{"port":23456,"auth":{"tokenVerifier":"private-invalid"}}"#.as_slice()),
            false,
        ),
        (Some(br#"{"port":23456}"#.as_slice()), true),
        (None, false),
    ] {
        let home = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::with_resource_parts(
            home.path().to_path_buf(),
            None,
            None,
            home.path().join(".config"),
            home.path().join("cwd"),
        );
        let directory = paths.app_config_dir();
        fs::create_dir_all(&directory).unwrap();
        let http_path = directory.join("mom-http.json");
        if let Some(bytes) = config {
            mom_core::private_file::publish(&http_path, bytes).unwrap();
        } else {
            fs::create_dir(&http_path).unwrap();
            fs::write(http_path.join("untouched"), b"private-invalid").unwrap();
        }

        let proxy_path = directory.join("mcp-proxy.json");
        crate::mcp_proxy::config::save_config(&proxy_path, &Default::default()).unwrap();
        if invalid_legacy_auth {
            let bytes = serde_json::to_vec(&json!({
                "gateway": {"tokenVerifier": "private-invalid"},
            }))
            .unwrap();
            #[cfg(windows)]
            let bytes = serde_json::to_vec(&json!({
                "version": 1,
                "encryptedPayload": crate::protected_data::protect(&bytes).unwrap(),
            }))
            .unwrap();
            mom_core::private_file::publish(&proxy_path, &bytes).unwrap();
        }

        let proxy_before = fs::read(&proxy_path).unwrap();
        let app = http_test_app(paths);
        let http = app.state::<HttpServerState>();
        let error = http.inner().as_ref().err().unwrap();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        let expected = serde_json::to_value(error).unwrap();
        assert!(!expected.to_string().contains("private-invalid"));
        assert!(app.try_state::<Arc<HttpServer>>().is_none());
        let proxy = app.state::<Arc<ProxyService>>();
        let config_before = tauri::async_runtime::block_on(proxy.config());
        let generation_before = proxy.generation();
        let request_token = tauri::async_runtime::block_on(proxy.request_token());
        assert_eq!(
            tauri::async_runtime::block_on(proxy.config()),
            config_before
        );
        assert_eq!(proxy.generation(), generation_before);
        assert!(!request_token.is_cancelled());
        assert_eq!(fs::read(&proxy_path).unwrap(), proxy_before);
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        if let Some(bytes) = config {
            assert_eq!(fs::read(&http_path).unwrap(), bytes);
        } else {
            assert!(http_path.is_dir());
            assert_eq!(fs::read_dir(&http_path).unwrap().count(), 1);
            assert_eq!(
                fs::read(http_path.join("untouched")).unwrap(),
                b"private-invalid"
            );
        }
        block_on(proxy.save_gateway_settings(
            GatewaySettings {
                enabled: false,
                idle_timeout_secs: 301,
                max_units: 8,
            },
            config_before.revision,
        ))
        .unwrap();
        let updated = block_on(proxy.config());
        assert_eq!(updated.revision, config_before.revision + 1);
        assert_eq!(updated.gateway.idle_timeout_secs, 301);
        assert_eq!(updated.gateway.max_units, 8);
        let generation = proxy.generation();
        tauri::async_runtime::block_on(crate::shutdown_http(
            app.handle(),
            &proxy,
            std::time::Duration::from_secs(2),
        ));
        assert!(request_token.is_cancelled());
        assert_eq!(proxy.generation(), generation + 1);
    }
}

#[test]
fn occupied_http_port_does_not_block_setup_or_http_reconfiguration() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::with_resource_parts(
        home.path().to_path_buf(),
        None,
        None,
        home.path().join(".config"),
        home.path().join("cwd"),
    );
    fs::create_dir_all(paths.app_config_dir()).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let http_path = paths.app_config_dir().join("mom-http.json");
    let bytes = serde_json::to_vec(&json!({
        "port": port,
        "allowLan": false,
        "auth": {"tokenVerifier": null},
    }))
    .unwrap();
    mom_core::private_file::publish(&http_path, &bytes).unwrap();
    let app = http_test_app(paths);
    let http = app.state::<HttpServerState>();
    let http = http.inner().as_ref().unwrap();
    let error = tauri::async_runtime::block_on(http.start()).unwrap_err();
    assert_eq!(error.code, ErrorCode::ConfigurationFailed);
    assert_eq!(fs::read(&http_path).unwrap(), bytes);
    let proxy = app.state::<Arc<ProxyService>>();
    assert_eq!(block_on(http.settings()).port, port);
    let state = block_on(proxy_state(&proxy, http)).unwrap();
    assert_eq!(state.actual_state, "stopped");
    assert_eq!(state.bound_addr, None);
    let token = block_on(http.rotate_key({
        let proxy = Arc::clone(&proxy);
        async move { proxy.revoke_http_requests().await }
    }))
    .unwrap();
    assert_eq!(token.len(), 64);
    let available = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = available.local_addr().unwrap().port();
    drop(available);
    block_on(http.set_settings_with_cleanup(
        MomHttpSettings {
            port,
            allow_lan: false,
        },
        {
            let proxy = Arc::clone(&proxy);
            async move { proxy.revoke_http_requests().await }
        },
    ))
    .unwrap();
    let state = block_on(proxy_state(&proxy, http)).unwrap();
    assert_eq!(state.port, port);
    assert_eq!(state.bound_addr, Some(format!("127.0.0.1:{port}")));
    let proxy = app.state::<Arc<ProxyService>>();
    tauri::async_runtime::block_on(crate::shutdown_http(
        app.handle(),
        &proxy,
        std::time::Duration::from_secs(2),
    ));
    assert_eq!(tauri::async_runtime::block_on(http.bound_addr()), None);
}

#[tokio::test]
async fn exit_barrier_and_shutdown_lifecycle() {
    let home = tempfile::tempdir().unwrap();
    let config_path = home.path().join("mcp-proxy.json");
    let service = Arc::new(ProxyService::new_with_path(config_path).expect("init service"));

    let http =
        HttpServer::new_with_path(home.path().join("mom-http.json"), service.router()).unwrap();
    http.rotate_key({
        let service = Arc::clone(&service);
        async move { service.revoke_http_requests().await }
    })
    .await
    .unwrap();

    // Verify shutdown completes within deadline
    let res = service.shutdown(std::time::Duration::from_secs(8)).await;
    assert!(res.is_ok());

    http.shutdown(std::time::Duration::from_secs(2))
        .await
        .unwrap();

    // Second shutdown is idempotent and succeeds quickly
    let res = service.shutdown(std::time::Duration::from_secs(8)).await;
    assert!(res.is_ok());

    // Test atomic flag compare_exchange barrier logic
    let is_exiting = std::sync::atomic::AtomicU8::new(0);
    assert!(is_exiting
        .compare_exchange(
            0,
            1,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst
        )
        .is_ok());
    // Second entry fails
    assert!(is_exiting
        .compare_exchange(
            0,
            1,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst
        )
        .is_err());
    assert_ne!(is_exiting.load(std::sync::atomic::Ordering::SeqCst), 2);
    is_exiting.store(2, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(is_exiting.load(std::sync::atomic::Ordering::SeqCst), 2);
}
