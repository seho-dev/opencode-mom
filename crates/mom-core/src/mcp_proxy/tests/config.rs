use super::common::*;

#[test]
fn config_persistence_validation_and_permissions() {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("mcp-proxy.json");

    let config = ProxyConfig {
        schema_version: 1,
        revision: 1,
        gateway: GatewaySettings {
            enabled: true,
            idle_timeout_secs: 180,
            max_units: 8,
        },
        services: vec![ProxyServiceConfig {
            id: "test-svc".into(),
            name: "Test Svc".into(),
            enabled: true,
            command: vec!["/bin/echo".into(), "hello".into()],
            cwd: temp.path().to_string_lossy().to_string(),
            environment: HashMap::new(),
            protocol: ProxyProtocol::Modern,
            timeouts: ServiceTimeouts::default(),
        }],
    };

    save_config(&config_path, &config).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(&config_path).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o600, "Unix config must be 0600 mode");
    }

    let loaded = crate::mcp_proxy::config::load_config(&config_path).unwrap();
    assert_eq!(loaded.schema_version, 1);
    assert_eq!(loaded.revision, 1);
    assert_eq!(loaded.gateway.max_units, 8);
    assert_eq!(loaded.services.len(), 1);
    assert_eq!(loaded.services[0].id, "test-svc");

    // Corrupt config fails closed
    std::fs::write(&config_path, b"corrupted { invalid json").unwrap();
    assert!(crate::mcp_proxy::config::load_config(&config_path).is_err());

    // Validation checks
    let mut bad_id = config.clone();
    bad_id.services.push(ProxyServiceConfig {
        id: "test-svc".into(), // Duplicate!
        name: "Dup".into(),
        enabled: true,
        command: vec!["/bin/echo".into()],
        cwd: temp.path().to_string_lossy().to_string(),
        environment: HashMap::new(),
        protocol: ProxyProtocol::Auto,
        timeouts: ServiceTimeouts::default(),
    });
    assert!(crate::mcp_proxy::config::validate_config(&bad_id).is_err());

    let mut rel_cwd = config;
    rel_cwd.services[0].cwd = "relative/path".into();
    assert!(crate::mcp_proxy::config::validate_config(&rel_cwd).is_err());
}

#[cfg(not(windows))]
#[test]
fn config_temporary_plaintext_is_wiped_on_parse_and_publication_failures() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("mcp-proxy.json");
    let wiped = || crate::protected_data::WIPED_BYTES.with(std::cell::Cell::get);
    let before = wiped();
    save_config(&path, &ProxyConfig::default()).unwrap();
    assert!(wiped() > before);
    crate::private_file::publish(&path, b"invalid private config").unwrap();
    let before = wiped();
    assert!(crate::mcp_proxy::config::load_config(&path).is_err());
    assert_eq!(wiped() - before, b"invalid private config".len());
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let before = wiped();
    assert!(save_config(&path, &ProxyConfig::default()).is_err());
    assert!(wiped() > before);
}

// -----------------------------------------------------------------------------
// Test 6: Key Rotation and ProxyService Lifecycle
// -----------------------------------------------------------------------------
#[tokio::test]
async fn shared_http_key_rotation_persists_verifier_without_changing_proxy_revision() {
    let temp = tempfile::tempdir().unwrap();
    let config_path = temp.path().join("mcp-proxy.json");

    let config = ProxyConfig {
        schema_version: 1,
        revision: 1,
        gateway: GatewaySettings {
            enabled: true,
            idle_timeout_secs: 300,
            max_units: 4,
        },
        services: vec![],
    };
    save_config(&config_path, &config).unwrap();

    let service = ProxyService::new_with_path(config_path.clone()).unwrap();
    let http_path = temp.path().join("mom-http.json");
    let http = HttpServer::new_with_path(http_path.clone(), router(service.clone())).unwrap();
    assert!(!http.auth_ready());
    assert_eq!(service.generation(), 1);

    let new_token = rotate_http_key(http.clone(), service.clone())
        .await
        .unwrap();
    assert_eq!(new_token.len(), 64);
    assert_eq!(service.generation(), 2);
    assert!(http.auth_ready());

    let updated_config = service.config().await;
    assert_eq!(updated_config, config);
    let persisted: Value = serde_json::from_slice(&std::fs::read(&http_path).unwrap()).unwrap();
    let verifier = persisted["auth"]["tokenVerifier"].as_str().unwrap();
    assert!(auth::verify_token(&new_token, verifier));
    assert!(!persisted.to_string().contains(&new_token));
    assert!(
        HttpServer::new_with_path(http_path.clone(), router(service.clone()))
            .unwrap()
            .auth_ready()
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(std::fs::metadata(&http_path).unwrap().mode() & 0o777, 0o600);
    }

    let on_disk = crate::mcp_proxy::config::load_config(&config_path).unwrap();
    assert_eq!(on_disk, config);
    let proxy_wire = serde_json::to_value(on_disk).unwrap();
    assert!(!proxy_wire["gateway"]
        .as_object()
        .unwrap()
        .contains_key("tokenVerifier"));

    // Shutdown completes within bounded deadline
    service.shutdown(Duration::from_secs(2)).await.unwrap();
    http.shutdown(Duration::from_secs(2)).await.unwrap();
}
#[tokio::test]
async fn cancelled_shared_rotation_waiter_still_commits_and_revokes_sessions() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let before = server.proxy.config().await;
    let generation = server.proxy.generation();
    let epoch = server.proxy.request_token().await;
    let path = server._temp.path().join("mom-http.json");
    let guard = server.proxy.config.write().await;
    let http = server.http.clone();
    let proxy = server.proxy.as_ref().clone();
    let waiter = tokio::spawn(rotate_http_key(http, proxy));
    tokio::time::timeout(DEADLINE, async {
        loop {
            let bytes = match std::fs::read(&path) {
                Ok(b) => b,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    continue;
                }
            };
            let persisted: Value = match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    continue;
                }
            };
            if !auth::verify_token(
                &server.raw_token,
                persisted["auth"]["tokenVerifier"].as_str().unwrap(),
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("shared HTTP rotation must persist before proxy revocation");
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    drop(guard);
    tokio::time::timeout(DEADLINE, async {
        while !epoch.is_cancelled() || !session.is_process_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("owned key rotation must outlive its waiter");
    assert_eq!(server.proxy.config().await, before);
    assert_eq!(server.proxy.generation(), generation + 1);
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    assert_eq!(server.budget.available_permits(), 1);
    assert_eq!(
        http_client()
            .get(format!("{}?server=legacy-svc", server.url))
            .bearer_auth(&server.raw_token)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    server.close().await;
}
#[tokio::test]
async fn failed_rotation_preserves_config_and_revision() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let before = server.proxy.config().await;
    let generation = server.proxy.generation();
    let epoch = server.proxy.request_token().await;
    let path = server._temp.path().join("mom-http.json");
    let persisted = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();

    assert!(
        rotate_http_key(server.http.clone(), server.proxy.as_ref().clone(),)
            .await
            .is_err()
    );
    assert_eq!(server.proxy.config().await, before);
    assert_eq!(server.proxy.generation(), generation);
    assert!(!epoch.is_cancelled());
    assert!(!session.is_process_closed());
    assert_eq!(server.legacy_sessions.active_count().await, 1);
    assert_eq!(server.budget.available_permits(), 0);
    assert_eq!(
        http_client()
            .get(format!("{}?server=missing", server.url))
            .bearer_auth(&server.raw_token)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND
    );
    std::fs::remove_dir(&path).unwrap();
    crate::private_file::publish(&path, &persisted).unwrap();
    server.close().await;
}
#[tokio::test(flavor = "current_thread")]
async fn cancelled_publication_waiter_still_commits_disk_and_memory() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("mcp-proxy.json");
    let service = ProxyService::new_with_path(path.clone()).unwrap();
    let mut config = service.config().await;
    let revision = config.revision;
    config.gateway.max_units = 3;
    let guard = service.config.write().await;
    let publisher = service.clone();
    let waiter = tokio::spawn(async move { publisher.save_config(config, revision).await });
    tokio::task::yield_now().await;
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    drop(guard);

    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if service.config().await.revision == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("owned publication must outlive its waiter");
    assert_eq!(
        crate::mcp_proxy::config::load_config(&path).unwrap(),
        service.config().await
    );
    assert_eq!(service.generation(), 2);
}
#[tokio::test(flavor = "current_thread")]
async fn cancelled_config_waiter_still_closes_changed_service_sessions() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let epoch = server.proxy.request_token().await;
    let mut config = server.proxy.config().await;
    let revision = config.revision;
    config.services[0].enabled = false;
    let guard = server.proxy.config.write().await;
    let publisher = server.proxy.clone();
    let waiter = tokio::spawn(async move { publisher.save_config(config, revision).await });
    tokio::task::yield_now().await;
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    drop(guard);
    tokio::time::timeout(DEADLINE, async {
        loop {
            if server.proxy.config().await.revision == revision + 1 && session.is_process_closed() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!epoch.is_cancelled());
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    assert_eq!(server.budget.available_permits(), 1);
    server.close().await;
}
#[tokio::test(flavor = "current_thread")]
async fn cancelled_failed_publication_preserves_memory_budget_and_epoch() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("mcp-proxy.json");
    let mut service = ProxyService::new_with_path(path.clone()).unwrap();
    let config = service.config().await;
    service
        .save_config(config.clone(), config.revision)
        .await
        .unwrap();
    let before = service.config().await;
    let generation = service.generation();
    let token = service.request_token().await;
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    service.publish_hook = Some(Arc::new(move || {
        entered_tx.send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
    }));
    let publisher = service.clone();
    let mut updated = before.clone();
    updated.gateway.max_units = 2;
    let revision = before.revision;
    let waiter = tokio::spawn(async move { publisher.save_config(updated, revision).await });
    entered_rx.recv().await.unwrap();
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    release_tx.send(()).unwrap();
    assert_eq!(service.config().await, before);
    assert_eq!(service.generation(), generation);
    assert_eq!(service.budget.total_permits(), before.gateway.max_units);
    assert!(!token.is_cancelled());
    assert!(path.is_dir());
}
#[tokio::test(flavor = "current_thread")]
async fn single_worker_publication_offloads_io_and_survives_cancel() {
    for settings_only in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mcp-proxy.json");
        let mut service = ProxyService::new_with_path(path.clone()).unwrap();
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = std::sync::Mutex::new(release_rx);
        let runtime_thread = std::thread::current().id();
        service.publish_hook = Some(Arc::new(move || {
            assert_ne!(
                runtime_thread,
                std::thread::current().id(),
                "filesystem work must not run on the async worker"
            );
            entered_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
        }));
        let publisher = service.clone();
        let mut updated = service.config().await;
        let revision = updated.revision;
        updated.gateway.max_units = 3;
        let waiter = tokio::spawn(async move {
            if settings_only {
                publisher
                    .save_gateway_settings(updated.gateway, revision)
                    .await
            } else {
                publisher.save_config(updated, revision).await
            }
        });
        tokio::time::timeout(Duration::from_secs(1), entered_rx.recv())
            .await
            .unwrap()
            .unwrap();
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());
        let contender = service.clone();
        let stale = service.config.try_read().is_err();
        assert!(stale, "publisher must retain the config lock through I/O");
        let conflict = tokio::spawn(async move {
            contender
                .save_config(ProxyConfig::default(), revision)
                .await
        });
        release_tx.send(()).unwrap();
        assert_eq!(
            conflict.await.unwrap().unwrap_err().code,
            crate::error::ErrorCode::ValidationFailed
        );
        let memory = service.config().await;
        assert_eq!(memory.revision, revision + 1);
        assert_eq!(
            crate::mcp_proxy::config::load_config(&path).unwrap(),
            memory
        );
        assert_eq!(service.generation(), 2);
    }
}
#[tokio::test]
async fn disabled_fallback_preserves_corrupt_file() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::ConfigPaths::for_home(temp.path());
    let path = paths.app_config_dir().join("mcp-proxy.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    crate::private_file::publish(&path, b"invalid JSON").unwrap();
    assert!(ProxyService::new(&paths).is_err());
    let service = ProxyService::new_disabled(&paths);
    assert!(!service.config().await.gateway.enabled);
    assert_eq!(std::fs::read(&path).unwrap(), b"invalid JSON");

    // The disabled fallback must never repair/overwrite the corrupt source: any
    // save is refused before publish with a typed `not_dispatched` outcome.
    let mut config = service.config().await;
    config.gateway.enabled = true;
    let error = service
        .save_config(config.clone(), config.revision)
        .await
        .unwrap_err();
    assert_eq!(error.code, crate::error::ErrorCode::ConfigurationFailed);
    assert_eq!(
        error.outcome.unwrap().disposition,
        crate::error::MutationDisposition::NotDispatched
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"invalid JSON");
    assert!(!service.config().await.gateway.enabled);
}
#[tokio::test]
async fn capacity_changes_apply_to_existing_budget_clones_and_held_permits() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("mcp-proxy.json");
    let service = ProxyService::new_with_path(path.clone()).unwrap();
    let budget = service.budget().clone();
    let mut config = service.config().await;
    config.gateway.max_units = 2;
    service
        .save_config(config.clone(), config.revision)
        .await
        .unwrap();
    let first = budget.try_acquire().unwrap();
    let second = budget.try_acquire().unwrap();

    let mut config = service.config().await;
    config.gateway.max_units = 1;
    service
        .save_gateway_settings(config.gateway, config.revision)
        .await
        .unwrap();
    assert_eq!(budget.total_permits(), 1);
    assert_eq!(budget.used_permits(), 2);
    drop(first);
    assert!(budget.try_acquire().is_err());
    drop(second);
    assert_eq!(budget.available_permits(), 1);

    let mut config = service.config().await;
    config.gateway.max_units = 3;
    service
        .save_gateway_settings(config.gateway, config.revision)
        .await
        .unwrap();
    assert_eq!(budget.available_permits(), 3);

    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let mut config = service.config().await;
    config.gateway.max_units = 4;
    assert!(service
        .save_gateway_settings(config.gateway, config.revision)
        .await
        .is_err());
    assert_eq!(budget.total_permits(), 3);
    assert_eq!(budget.available_permits(), 3);
}
#[tokio::test(flavor = "current_thread")]
async fn cancelled_save_config_waiter_keeps_isolated_registry_busy_until_commit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("mcp-proxy.json");
    let mut service = ProxyService::new_with_path(path.clone()).unwrap();
    let work = Arc::new(crate::accepted_work::AcceptedWork::default());
    service.accepted_work = work.clone();

    let config = service.config().await;
    let revision = config.revision;
    let mut updated = config.clone();
    updated.gateway.max_units = 3;

    let (entered_tx, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release_rx = std::sync::Mutex::new(release_rx);
    service.publish_hook = Some(Arc::new(move || {
        entered_tx.send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
    }));

    let publisher = service.clone();
    let waiter = tokio::spawn(async move { publisher.save_config(updated, revision).await });
    tokio::time::timeout(Duration::from_secs(2), entered_rx.recv())
        .await
        .expect("publication must reach the barrier")
        .unwrap();
    assert_eq!(work.active(), 1, "owned publication must hold the permit");

    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());

    work.close();
    tokio::time::timeout(Duration::from_millis(100), work.join())
        .await
        .expect_err("registry must stay busy while the barrier is held");

    release_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), work.join())
        .await
        .expect("registry must drain after the owned publication commits");
    assert_eq!(work.active(), 0);

    let memory = service.config().await;
    assert_eq!(work.dispositions(), [0, 0, 1, 0, 0]);
    assert_eq!(memory.revision, revision + 1);
    assert_eq!(
        crate::mcp_proxy::config::load_config(&path).unwrap(),
        memory
    );
    assert_eq!(service.generation(), 2);
}
#[tokio::test]
async fn stale_proxy_revision_is_recorded_as_not_dispatched() {
    let temp = tempfile::tempdir().unwrap();
    let mut service = ProxyService::new_with_path(temp.path().join("mcp-proxy.json")).unwrap();
    let work = Arc::new(crate::accepted_work::AcceptedWork::default());
    service.accepted_work = work.clone();
    let config = service.config().await;
    let error = service.save_config(config, 0).await.unwrap_err();
    assert_eq!(
        error.outcome.unwrap().disposition,
        crate::error::MutationDisposition::NotDispatched
    );
    assert_eq!(work.dispositions(), [1, 0, 0, 0, 0]);
}
