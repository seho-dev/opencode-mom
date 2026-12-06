use super::common::*;
use serde_json::json;

#[tokio::test]
async fn closing_legacy_process_id_cleans_session_bridge_sdk_and_budget() {
    let server = TestServer::start(2).await;
    let (session, session_id) = server.legacy_session_with_id().await;
    let unrelated = server.legacy_session().await;
    let (generation, processes) = server.proxy.process_snapshot().await;
    let process_id = session.process_id();
    assert_eq!(generation, server.proxy.generation());
    assert_eq!(processes.len(), 2);
    assert!(processes
        .iter()
        .any(|owner| owner.summary().0 == process_id));

    server
        .proxy
        .close_unit(&process_id, generation)
        .await
        .unwrap();

    assert!(session.is_process_closed());
    assert!(session.task.lock().await.is_none());
    assert!(server
        .legacy_sessions
        .get_session(&session_id)
        .await
        .is_none());
    assert!(session
        .create_standalone_stream()
        .await
        .is_err());
    assert_eq!(server.legacy_sessions.active_count().await, 1);
    assert!(!unrelated.is_process_closed());
    assert_eq!(server.budget.available_permits(), 1);
    let (next_generation, remaining) = server.proxy.process_snapshot().await;
    assert_eq!(next_generation, generation);
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].summary().0, unrelated.process_id());
    server.close().await;
}
#[tokio::test]
async fn auto_protocol_forwards_standard_handshake_without_draft_metadata() {
    let server = TestServer::start(4).await;
    let mut configuration = server.proxy.config().await;
    configuration
        .services
        .iter_mut()
        .find(|service| service.id == "legacy-svc")
        .unwrap()
        .protocol = ProxyProtocol::Auto;
    let revision = configuration.revision;
    server
        .proxy
        .save_config(configuration, revision)
        .await
        .unwrap();
    let client = http_client();
    let response = client
        .post(format!("{}?server=legacy-svc", server.url))
        .bearer_auth(&server.raw_token)
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let session = response
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let response = client
        .post(format!("{}?server=legacy-svc", server.url))
        .bearer_auth(&server.raw_token)
        .header("Mcp-Session-Id", &session)
        .json(&call(7, "echo", None))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let mut stream: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        response.bytes_stream(),
    ));
    let result = until_result(&mut stream).await;
    assert_eq!(result["result"]["structuredContent"]["tag"], "leg-tag");
    drop(stream);
    server.close().await;
}
#[tokio::test]
async fn legacy_lifecycle_initialize_sessions_no_crosstalk_and_delete_closes() {
    let server = TestServer::start(4).await;
    let client = http_client();

    // Session A
    let res_a = client
        .post(format!("{}?server=legacy-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();

    assert_eq!(res_a.status(), reqwest::StatusCode::OK);
    let session_a_id = res_a
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // Session B
    let res_b = client
        .post(format!("{}?server=legacy-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();

    assert_eq!(res_b.status(), reqwest::StatusCode::OK);
    let session_b_id = res_b
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    assert_ne!(session_a_id, session_b_id);
    assert_eq!(server.budget.available_permits(), 2);

    // Call tool on session A with ID 7
    let stream_a_res = client
        .post(format!("{}?server=legacy-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Mcp-Session-Id", &session_a_id)
        .json(&call(7, "echo", None))
        .send()
        .await
        .unwrap();
    assert_eq!(stream_a_res.status(), reqwest::StatusCode::OK);

    let mut stream_a: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        stream_a_res.bytes_stream(),
    ));
    let result_a = until_result(&mut stream_a).await;
    assert_eq!(result_a["id"], 7);
    assert_eq!(result_a["result"]["structuredContent"]["tag"], "leg-tag");

    // Call tool on session B with same ID 7 - verifying no crosstalk
    let stream_b_res = client
        .post(format!("{}?server=legacy-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Mcp-Session-Id", &session_b_id)
        .json(&call(7, "echo", None))
        .send()
        .await
        .unwrap();
    assert_eq!(stream_b_res.status(), reqwest::StatusCode::OK);

    let mut stream_b: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        stream_b_res.bytes_stream(),
    ));
    let result_b = until_result(&mut stream_b).await;
    assert_eq!(result_b["id"], 7);
    assert_eq!(result_b["result"]["structuredContent"]["tag"], "leg-tag");

    // Dropping stream A does NOT close session A
    drop(stream_a);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(server
        .legacy_sessions
        .get_session(&session_a_id)
        .await
        .is_some());

    // DELETE session A explicitly closes and releases permit
    let del_a = client
        .delete(format!("{}?server=legacy-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Mcp-Session-Id", &session_a_id)
        .send()
        .await
        .unwrap();
    assert_eq!(del_a.status(), reqwest::StatusCode::NO_CONTENT);

    assert_eq!(server.budget.available_permits(), 3);
    assert!(server
        .legacy_sessions
        .get_session(&session_a_id)
        .await
        .is_none());

    // Subsequent call to deleted session A returns 404
    let post_del = client
        .post(format!("{}?server=legacy-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Mcp-Session-Id", &session_a_id)
        .json(&call(8, "echo", None))
        .send()
        .await
        .unwrap();
    assert_eq!(post_del.status(), reqwest::StatusCode::NOT_FOUND);

    // Session B is still alive
    assert!(server
        .legacy_sessions
        .get_session(&session_b_id)
        .await
        .is_some());

    server.close().await;
}

// -----------------------------------------------------------------------------
// Test 3: Modern Protocol (Per-Request Process, Disconnect Cancel & Reap, MRTR)
// -----------------------------------------------------------------------------
#[tokio::test]
async fn modern_fresh_process_per_request_and_cancellation_reaps_child() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    let wire = call(7, "echo", Some(metadata("client-1")));
    let res = client
        .post(format!("{}?server=modern-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", MODERN)
        .header("Mcp-Method", "tools/call")
        .json(&wire)
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), reqwest::StatusCode::OK);
    assert!(res.headers().get("Mcp-Session-Id").is_none());

    let mut reader: SseReader =
        Box::pin(sse_stream::SseStream::from_bytes_stream(res.bytes_stream()));
    let progress = next_sse(&mut reader).await;
    assert_eq!(progress["method"], "notifications/progress");

    let result = until_result(&mut reader).await;
    assert_eq!(result["id"], 7);
    assert_eq!(result["result"]["structuredContent"]["tag"], "mod-tag");

    let first_pid = match server.event().await {
        Observation::Started(pid) => pid,
        other => panic!("expected Started, got {other:?}"),
    };
    assert!(matches!(server.event().await, Observation::Closed(pid) if pid == first_pid));
    assert_eq!(server.budget.available_permits(), 4);

    // Now test client disconnect on a hanging tool ("wait")
    let wait_wire = call(8, "wait", Some(metadata("client-1")));
    let wait_res = client
        .post(format!("{}?server=modern-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", MODERN)
        .header("Mcp-Method", "tools/call")
        .json(&wait_wire)
        .send()
        .await
        .unwrap();

    let mut wait_reader: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        wait_res.bytes_stream(),
    ));
    let _wait_prog = next_sse(&mut wait_reader).await;

    let wait_pid = match server.event().await {
        Observation::Started(pid) => pid,
        other => panic!("expected Started, got {other:?}"),
    };

    // Client drops the response stream!
    drop(wait_reader);

    // Server must cancel stdio child and reap it
    assert!(matches!(
        server.event().await,
        Observation::Cancelled(RequestId::Number(8))
    ));
    assert!(matches!(server.event().await, Observation::Closed(pid) if pid == wait_pid));
    assert_eq!(server.budget.available_permits(), 4);

    server.close().await;
}
#[tokio::test]
async fn modern_unread_stdin_cancellation_and_timeout_reap_owner_and_release_admission() {
    for action in [
        "disconnect",
        "rotate",
        "disable",
        "service-disable",
        "shutdown",
        "timeout",
    ] {
        let mut server = TestServer::start(1).await;
        let mut config = server.proxy.config().await;
        let revision = config.revision;
        let service = config
            .services
            .iter_mut()
            .find(|service| service.id == "modern-svc")
            .unwrap();
        service.command[1] = "unread".into();
        service.timeouts.execution_secs = if action == "timeout" { 1 } else { 30 };
        server.proxy.save_config(config, revision).await.unwrap();

        let mut wire = call(17, "wait", Some(metadata("unread-client")));
        wire["params"]["arguments"] = json!({"payload": "x".repeat(4 * 1024 * 1024)});
        let response = http_client()
            .post(format!("{}?server=modern-svc", server.url))
            .bearer_auth(&server.raw_token)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", MODERN)
            .header("Mcp-Method", "tools/call")
            .json(&wire)
            .timeout(DEADLINE)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let pid = match server.event().await {
            Observation::Started(pid) => pid,
            other => panic!("expected Started, got {other:?}"),
        };
        assert_eq!(server.budget.available_permits(), 0);
        assert!(server.proxy.admission.try_write().is_err());

        match action {
            "disconnect" => drop(response),
            "rotate" => {
                let key = tokio::time::timeout(
                    Duration::from_secs(4),
                    rotate_http_key(server.http.clone(), server.proxy.as_ref().clone()),
                )
                .await
                .expect("rotation must not wait for a blocked stdin write")
                .unwrap();
                assert_eq!(key.len(), 64);
                drop(response);
            }
            "shutdown" => {
                let (http, proxy) = tokio::join!(
                    server.http.shutdown(Duration::from_secs(4)),
                    server.proxy.shutdown(Duration::from_secs(4)),
                );
                http.unwrap();
                proxy.unwrap();
                drop(response);
            }
            "disable" | "service-disable" => {
                let mut config = server.proxy.config().await;
                let revision = config.revision;
                if action == "disable" {
                    config.gateway.enabled = false;
                } else {
                    config
                        .services
                        .iter_mut()
                        .find(|service| service.id == "modern-svc")
                        .unwrap()
                        .enabled = false;
                }
                tokio::time::timeout(
                    Duration::from_secs(4),
                    server.proxy.save_config(config, revision),
                )
                .await
                .expect("disable must not wait for a blocked stdin write")
                .unwrap();
                drop(response);
            }
            "timeout" => {
                let mut reader: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
                    response.bytes_stream(),
                ));
                let result = until_result(&mut reader).await;
                assert!(result["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("timed out sending request"));
            }
            _ => unreachable!(),
        }
        assert!(matches!(server.event().await, Observation::Closed(closed) if closed == pid));
        assert_eq!(server.budget.available_permits(), 1, "{action}");
        assert!(server.proxy.admission.try_write().is_ok(), "{action}");
        assert!(!server.proxy.cleanup_failed(), "{action}");
        #[cfg(unix)]
        {
            // SAFETY: signal zero only checks the test child's PID after owner cleanup.
            assert_eq!(unsafe { libc::kill(pid as libc::pid_t, 0) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        }
        server.close().await;
    }
}
#[tokio::test(flavor = "current_thread")]
async fn committed_disable_releases_config_lock_and_bounds_stalled_cleanup() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let stalled = tokio::spawn(async move {
        entered_tx.send(()).unwrap();
        release_rx.await.unwrap();
        Ok(())
    });
    entered_rx.await.unwrap();
    let previous = session.task.lock().await.replace(stalled).unwrap();
    previous.abort();
    let _ = previous.await;

    let mut config = server.proxy.config().await;
    let revision = config.revision;
    let epoch = server.proxy.request_token().await;
    config.gateway.enabled = false;
    let proxy = server.proxy.clone();
    let mut save = tokio::spawn(async move { proxy.save_config(config, revision).await });
    tokio::time::timeout(Duration::from_secs(2), epoch.cancelled())
        .await
        .unwrap();
    let committed = tokio::time::timeout(Duration::from_secs(1), server.proxy.config())
        .await
        .expect("committed config must be readable during stalled cleanup");
    assert!(!committed.gateway.enabled);
    assert_eq!(committed.revision, revision + 1);
    assert_eq!(
        crate::mcp_proxy::config::load_config(&server.proxy.config_path).unwrap(),
        committed
    );
    assert!(futures::poll!(&mut save).is_pending());
    let closing = session.clone();
    let close = tokio::spawn(async move { closing.close().await });
    assert_eq!(
        http_client()
            .post(format!("{}?server=legacy-svc", server.url))
            .bearer_auth(&server.raw_token)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );
    tokio::time::timeout(super::CLEANUP_TIMEOUT + Duration::from_secs(2), save)
        .await
        .expect("post-commit cleanup must be bounded")
        .unwrap()
        .expect("cleanup failure must not report committed config as a failed save");
    assert!(server.proxy.cleanup_failed());
    assert!(
        tokio::time::timeout(Duration::from_millis(30), server.proxy.join_cleanup())
            .await
            .is_err()
    );
    assert!(tokio::time::timeout(Duration::from_secs(2), close)
        .await
        .expect("closing an active unit must also be bounded")
        .unwrap()
        .is_err());
    release_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), server.proxy.join_cleanup())
        .await
        .unwrap();
    session.close().await.unwrap();
    server.http.shutdown(DEADLINE).await.unwrap();
    assert!(server.proxy.shutdown(DEADLINE).await.is_err());
}
#[tokio::test(flavor = "current_thread")]
async fn changed_service_cleanup_preserves_sessions_from_the_committed_revision() {
    let server = TestServer::start(2).await;
    let session = server.legacy_session().await;
    let token = server.proxy.service_token("legacy-svc").await;
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let stalled = tokio::spawn(async move {
        release_rx.await.unwrap();
        Ok(())
    });
    let previous = session.task.lock().await.replace(stalled).unwrap();
    previous.abort();
    let _ = previous.await;
    let mut config = server.proxy.config().await;
    let revision = config.revision;
    config.services[0].name = "Updated service".into();
    let proxy = server.proxy.clone();
    let save = tokio::spawn(async move { proxy.save_config(config, revision).await });
    tokio::time::timeout(DEADLINE, token.cancelled())
        .await
        .unwrap();
    assert_eq!(server.proxy.config().await.revision, revision + 1);
    let fresh = server.legacy_session().await;
    release_tx.send(()).unwrap();
    save.await.unwrap().unwrap();
    assert!(session.is_process_closed());
    assert!(!fresh.is_process_closed());
    assert_eq!(server.legacy_sessions.active_count().await, 1);
    assert!(!server.proxy.cleanup_failed());
    server.close().await;
}
#[tokio::test]
async fn modern_service_change_cancels_only_its_inflight_requests() {
    let mut server = TestServer::start(2).await;
    let legacy = server.legacy_session().await;
    let epoch = server.proxy.request_token().await;
    let response = http_client()
        .post(format!("{}?server=modern-svc", server.url))
        .bearer_auth(&server.raw_token)
        .header("MCP-Protocol-Version", MODERN)
        .json(&call(23, "wait", Some(metadata("service-change"))))
        .send()
        .await
        .unwrap();
    let mut reader: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        response.bytes_stream(),
    ));
    next_sse(&mut reader).await;
    let pid = match server.event().await {
        Observation::Started(pid) => pid,
        other => panic!("expected Started, got {other:?}"),
    };
    let mut config = server.proxy.config().await;
    let revision = config.revision;
    config
        .services
        .iter_mut()
        .find(|service| service.id == "modern-svc")
        .unwrap()
        .enabled = false;
    server.proxy.save_config(config, revision).await.unwrap();
    assert!(matches!(
        server.event().await,
        Observation::Cancelled(RequestId::Number(23))
    ));
    assert!(matches!(server.event().await, Observation::Closed(closed) if closed == pid));
    assert!(!epoch.is_cancelled());
    assert!(!legacy.is_process_closed());
    assert_eq!(server.legacy_sessions.active_count().await, 1);
    assert_eq!(server.budget.available_permits(), 1);
    server.close().await;
}
#[tokio::test]
async fn modern_mrtr_stateless_fresh_processes() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    // Round 1: invoke mrtr tool
    let wire1 = call(7, "mrtr", Some(metadata("client-1")));
    let res1 = client
        .post(format!("{}?server=modern-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", MODERN)
        .header("Mcp-Method", "tools/call")
        .json(&wire1)
        .send()
        .await
        .unwrap();

    let mut reader1: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        res1.bytes_stream(),
    ));
    let input = until_result(&mut reader1).await;
    assert_eq!(input["result"]["resultType"], "input_required");
    let state_str = input["result"]["requestState"].as_str().unwrap();

    let pid1 = match server.event().await {
        Observation::Started(pid) => pid,
        other => panic!("expected Started, got {other:?}"),
    };
    assert!(matches!(server.event().await, Observation::Closed(pid) if pid == pid1));

    // Round 2: invoke mrtr with requestState and response
    let mut wire2 = call(7, "mrtr", Some(metadata("client-1")));
    wire2["params"]["requestState"] = json!(state_str);
    wire2["params"]["inputResponses"] = json!({"roots": {"roots": []}});

    let res2 = client
        .post(format!("{}?server=modern-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", MODERN)
        .header("Mcp-Method", "tools/call")
        .json(&wire2)
        .send()
        .await
        .unwrap();

    let mut reader2: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        res2.bytes_stream(),
    ));
    let final_res = until_result(&mut reader2).await;
    assert_eq!(final_res["result"]["structuredContent"]["continued"], true);

    let pid2 = match server.event().await {
        Observation::Started(pid) => pid,
        other => panic!("expected Started, got {other:?}"),
    };
    assert_ne!(pid1, pid2);
    assert!(matches!(server.event().await, Observation::Closed(pid) if pid == pid2));

    server.close().await;
}

// -----------------------------------------------------------------------------
// Test 4: Capacity and Budget Limits
// -----------------------------------------------------------------------------
#[tokio::test]
async fn owner_budget_exhaustion_rejects_with_429() {
    let server = TestServer::start(1).await;
    let client = http_client();

    // Start a legacy session which holds the 1 available unit
    let res = client
        .post(format!("{}?server=legacy-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), reqwest::StatusCode::OK);
    assert_eq!(server.budget.available_permits(), 0);

    // Second request cannot spawn a process -> 429
    let res_blocked = client
        .post(format!("{}?server=modern-svc", server.url))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", MODERN)
        .header("Mcp-Method", "tools/call")
        .json(&call(7, "echo", Some(metadata("client-1"))))
        .send()
        .await
        .unwrap();

    assert_eq!(res_blocked.status(), reqwest::StatusCode::TOO_MANY_REQUESTS);

    server.close().await;
}

// -----------------------------------------------------------------------------
// Test 5: Config Persistence, Validation & Unix 0600
// -----------------------------------------------------------------------------
#[tokio::test]
async fn failed_legacy_spawn_removes_sdk_session_and_releases_budget() {
    let sessions = LegacySessionManager::new();
    let budget = OwnerBudget::new(1);
    let temp = tempfile::tempdir().unwrap();
    let service = ProxyServiceConfig {
        id: "missing".into(),
        name: "Missing".into(),
        enabled: true,
        command: vec![temp
            .path()
            .join("missing-executable")
            .to_string_lossy()
            .into()],
        cwd: temp.path().to_string_lossy().into(),
        environment: HashMap::new(),
        protocol: ProxyProtocol::Legacy,
        timeouts: ServiceTimeouts::default(),
    };
    assert!(sessions
        .create_session(
            &service,
            budget.try_acquire().unwrap(),
            300,
            Arc::new(tokio::sync::RwLock::new(())),
            tokio_util::sync::CancellationToken::new(),
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .is_err());
    assert_eq!(sessions.active_count().await, 0);
    assert_eq!(budget.available_permits(), 1);
}
#[tokio::test]
async fn shutdown_closes_live_streams_and_sessions_before_waiting_for_listener() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("mcp-proxy.json");
    let config = ProxyConfig {
        gateway: GatewaySettings {
            enabled: true,
            max_units: 5,
            ..GatewaySettings::default()
        },
        services: vec![ProxyServiceConfig {
            id: "legacy".into(),
            name: "Legacy".into(),
            enabled: true,
            command: vec![test_peer_binary(), "legacy".into(), "shutdown".into()],
            cwd: temp.path().to_string_lossy().into(),
            environment: HashMap::new(),
            protocol: ProxyProtocol::Auto,
            timeouts: ServiceTimeouts::default(),
        }],
        ..ProxyConfig::default()
    };
    save_config(&path, &config).unwrap();
    let service = Arc::new(ProxyService::new_with_path(path).unwrap());
    let http =
        HttpServer::new_with_path(temp.path().join("mom-http.json"), router((*service).clone())).unwrap();
    let token = http.rotate_key(async { Ok(()) }).await.unwrap();
    http.set_settings(MomHttpSettings {
        port: unused_port().await,
        allow_lan: false,
    })
    .await
    .unwrap();
    let addr = http.bound_addr().await.unwrap();
    let url = format!("http://{addr}/mcp-proxy?server=legacy");
    let client = http_client();
    let mut streams = Vec::new();
    for _ in 0..4 {
        let response = client
            .post(&url)
            .bearer_auth(&token)
            .json(&initialize(LEGACY))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let id = response.headers()["Mcp-Session-Id"].to_str().unwrap();
        let stream = client
            .get(&url)
            .bearer_auth(&token)
            .header("Mcp-Session-Id", id)
            .send()
            .await
            .unwrap();
        assert_eq!(stream.status(), reqwest::StatusCode::OK);
        streams.push(stream);
    }

    let mut config = service.config().await;
    let mut modern = config.services[0].clone();
    modern.id = "modern".into();
    modern.command[1] = "modern".into();
    config.services.push(modern);
    service
        .save_config(config.clone(), config.revision)
        .await
        .unwrap();
    let response = client
        .post(format!("http://{addr}/mcp-proxy?server=modern"))
        .bearer_auth(&token)
        .header("MCP-Protocol-Version", MODERN)
        .header("Mcp-Method", "tools/call")
        .json(&call(7, "wait", Some(metadata("shutdown"))))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let mut reader: SseReader = Box::pin(sse_stream::SseStream::from_bytes_stream(
        response.bytes_stream(),
    ));
    next_sse(&mut reader).await;
    assert_eq!(service.budget().available_permits(), 0);
    let (http_result, proxy_result) = tokio::join!(
        http.shutdown(Duration::from_secs(2)),
        service.shutdown(Duration::from_secs(2))
    );
    http_result.unwrap();
    proxy_result.unwrap();
    assert_eq!(service.legacy_sessions().active_count().await, 0);
    assert_eq!(service.budget().available_permits(), 5);
    assert_eq!(http.bound_addr().await, None);
    drop(streams);
}

// -----------------------------------------------------------------------------
// Test 7: Churn under sequential rapid requests (no permit leak)
// -----------------------------------------------------------------------------
#[tokio::test]
async fn modern_churn_rapid_sequential_requests_no_permit_leak() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    for i in 0..10 {
        let wire = call(i, "echo", Some(metadata(&format!("client-{i}"))));
        let res = client
            .post(format!("{}?server=modern-svc", server.url))
            .header("Authorization", format!("Bearer {}", server.raw_token))
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", MODERN)
            .header("Mcp-Method", "tools/call")
            .json(&wire)
            .send()
            .await
            .unwrap();

        assert_eq!(res.status(), reqwest::StatusCode::OK);
        let mut reader: SseReader =
            Box::pin(sse_stream::SseStream::from_bytes_stream(res.bytes_stream()));
        let _prog = next_sse(&mut reader).await;
        let result = until_result(&mut reader).await;
        assert_eq!(result["id"], i);

        let pid = match server.event().await {
            Observation::Started(p) => p,
            other => panic!("expected Started, got {other:?}"),
        };
        assert!(matches!(server.event().await, Observation::Closed(p) if p == pid));
    }

    // All permits returned after churn
    assert_eq!(server.budget.available_permits(), 4);

    server.close().await;
}
