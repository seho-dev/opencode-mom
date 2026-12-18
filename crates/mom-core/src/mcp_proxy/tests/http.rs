use super::common::*;

#[tokio::test]
async fn mom_http_settings_are_independent_persisted_and_failed_updates_restore_listener() {
    let temp = tempfile::tempdir().unwrap();
    let proxy = Arc::new(ProxyService::new_with_path(temp.path().join("mcp-proxy.json")).unwrap());
    let path = temp.path().join("mom-http.json");
    let app = router((*proxy).clone())
        .merge(axum::Router::new().route("/health", axum::routing::get(|| async { "ok" })));
    let http = HttpServer::new_with_path(path.clone(), app).unwrap();
    assert_eq!(http.settings().await, MomHttpSettings::default());
    let first = MomHttpSettings {
        port: unused_port().await,
        allow_lan: false,
    };
    http.set_settings(first).await.unwrap();
    let addr = http.bound_addr().await.unwrap();
    assert_eq!(
        http_client()
            .get(format!("http://{addr}/health"))
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(http.start().await.unwrap(), addr);
    let url = format!("http://{addr}/mcp-proxy?server=missing");
    assert_eq!(
        http_client().post(&url).send().await.unwrap().status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );

    let mut config = proxy.config().await;
    config.gateway.enabled = true;
    proxy
        .save_gateway_settings(config.gateway, config.revision)
        .await
        .unwrap();
    assert_eq!(http.bound_addr().await, Some(addr));
    assert_eq!(
        http_client().post(&url).send().await.unwrap().status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );
    let token = http.rotate_key(async { Ok(()) }).await.unwrap();
    assert_eq!(
        http_client()
            .get(format!("http://{addr}/health"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(
        http_client().post(&url).send().await.unwrap().status(),
        reqwest::StatusCode::UNAUTHORIZED
    );

    let reserved = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let occupied = MomHttpSettings {
        port: reserved.local_addr().unwrap().port(),
        allow_lan: false,
    };
    assert!(http.set_settings(occupied).await.is_err());
    assert_eq!(http.settings().await, first);
    assert_eq!(http.bound_addr().await, Some(addr));
    assert!(http
        .set_settings(MomHttpSettings {
            port: 0,
            allow_lan: true
        })
        .await
        .is_err());
    assert_eq!(http.bound_addr().await, Some(addr));

    let next = MomHttpSettings {
        port: unused_port().await,
        allow_lan: true,
    };
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(http.set_settings(next).await.is_err());
    assert_eq!(http.settings().await, first);
    // The listener restoration happens asynchronously after set_settings completes.
    // Wait for the listener to be fully restored before checking bound_addr.
    tokio::time::timeout(DEADLINE, async {
        while http.bound_addr().await != Some(addr) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("listener must be restored after failed settings update");
    assert_eq!(http.bound_addr().await, Some(addr));
    std::fs::remove_dir(&path).unwrap();
    http.set_settings(next).await.unwrap();
    assert!(http.bound_addr().await.unwrap().ip().is_unspecified());
    let reloaded = HttpServer::new_with_path(path.clone(), router((*proxy).clone())).unwrap();
    assert_eq!(reloaded.settings().await, next);
    assert!(reloaded.auth_ready());
    assert!(
        !serde_json::to_value(proxy.config().await).unwrap()["gateway"]
            .as_object()
            .unwrap()
            .contains_key("port")
    );
    let (http_result, proxy_result) =
        tokio::join!(http.shutdown(DEADLINE), proxy.shutdown(DEADLINE));
    http_result.unwrap();
    proxy_result.unwrap();
    assert!(http.start().await.is_err());
    crate::private_file::publish(&path, b"invalid").unwrap();
    assert!(HttpServer::new_with_path(path, router((*proxy).clone())).is_err());
}

#[tokio::test]
async fn disabling_proxy_does_not_stop_shared_http_listener() {
    let server = TestServer::start(4).await;
    let client = http_client();
    let url = format!("{}?server=legacy-svc", server.url);
    let response = client
        .post(&url)
        .bearer_auth(&server.raw_token)
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();
    let id = response.headers()["Mcp-Session-Id"].to_str().unwrap();
    let stream = client
        .get(&url)
        .bearer_auth(&server.raw_token)
        .header("Mcp-Session-Id", id)
        .send()
        .await
        .unwrap();
    let bound = server.http.bound_addr().await;
    let mut config = server.proxy.config().await;
    config.gateway.enabled = false;
    server
        .proxy
        .save_gateway_settings(config.gateway, config.revision)
        .await
        .unwrap();
    assert_eq!(server.http.bound_addr().await, bound);
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    assert_eq!(server.budget.available_permits(), 4);
    tokio::time::timeout(DEADLINE, stream.bytes())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&server.raw_token)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );
    let mut config = server.proxy.config().await;
    config.gateway.enabled = true;
    server
        .proxy
        .save_gateway_settings(config.gateway, config.revision)
        .await
        .unwrap();
    assert_eq!(
        client.post(&url).send().await.unwrap().status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    server.close().await;
}

#[tokio::test]
async fn rotation_cancels_old_http_epoch_and_rejects_old_key() {
    let server = TestServer::start(2).await;
    let client = http_client();
    let url = format!("{}?server=legacy-svc", server.url);
    let initialized = client
        .post(&url)
        .bearer_auth(&server.raw_token)
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();
    assert_eq!(initialized.status(), reqwest::StatusCode::OK);
    let id = initialized.headers()["Mcp-Session-Id"].to_str().unwrap();
    let stream = client
        .get(&url)
        .bearer_auth(&server.raw_token)
        .header("Mcp-Session-Id", id)
        .send()
        .await
        .unwrap();
    let epoch = server.proxy.request_token().await;
    let bound = server.http.bound_addr().await;
    let config = server.proxy.config().await;
    let new_key = rotate_http_key(server.http.clone(), server.proxy.as_ref().clone())
        .await
        .unwrap();
    assert!(epoch.is_cancelled());
    assert!(!server.proxy.request_token().await.is_cancelled());
    assert_eq!(server.http.bound_addr().await, bound);
    assert_eq!(server.proxy.config().await, config);
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    assert_eq!(server.budget.available_permits(), 2);
    tokio::time::timeout(DEADLINE, stream.bytes())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        client
            .get(&url)
            .bearer_auth(&server.raw_token)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(&url)
            .bearer_auth(&new_key)
            .header("Mcp-Session-Id", id)
            .send()
            .await
            .unwrap()
            .status(),
        reqwest::StatusCode::NOT_FOUND
    );
    server.close().await;
}

#[tokio::test]
async fn unchanged_http_settings_preserve_proxy_epoch_and_live_session() {
    let server = TestServer::start(1).await;
    let session = server.legacy_session().await;
    let settings = server.http.settings().await;
    let addr = server.http.bound_addr().await;
    let epoch = server.proxy.request_token().await;
    let generation = server.proxy.generation();
    update_http_settings(server.http.clone(), server.proxy.as_ref().clone(), settings)
        .await
        .unwrap();
    assert!(!epoch.is_cancelled());
    assert!(!session.is_process_closed());
    assert_eq!(server.proxy.generation(), generation);
    assert_eq!(server.http.bound_addr().await, addr);
    assert_eq!(server.legacy_sessions.active_count().await, 1);
    assert_eq!(server.budget.available_permits(), 0);
    server.close().await;
}

#[tokio::test(flavor = "current_thread")]
async fn rotation_cancels_legacy_initialize_waiting_for_admission_without_leaking_session() {
    let server = TestServer::start(1).await;
    let admission = server.proxy.admission.write().await;
    let request = http_client()
        .post(format!("{}?server=legacy-svc", server.url))
        .bearer_auth(&server.raw_token)
        .json(&initialize(LEGACY))
        .timeout(DEADLINE);
    let initialize = tokio::spawn(async move { request.send().await });
    tokio::time::timeout(DEADLINE, async {
        while server.budget.available_permits() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("legacy initialize must reach the owned creation await");
    let rotation = tokio::spawn(rotate_http_key(
        server.http.clone(),
        server.proxy.as_ref().clone(),
    ));
    let response = tokio::time::timeout(DEADLINE, initialize)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    drop(admission);
    let key = tokio::time::timeout(DEADLINE, rotation)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(key.len(), 64);
    assert_eq!(server.legacy_sessions.active_count().await, 0);
    assert_eq!(server.budget.available_permits(), 1);
    assert!(server.proxy.admission.try_write().is_ok());
    assert!(!server.proxy.cleanup_failed());
    server.close().await;
}

#[tokio::test(flavor = "current_thread")]
async fn revocation_drains_queued_legacy_creation_before_publishing_request_epoch() {
    for shutdown in [false, true] {
        let server = TestServer::start(1).await;
        let service = server.proxy.config().await.services[0].clone();
        let epoch = server.proxy.request_token().await;
        let admission = server.proxy.admission.write().await;
        let mut creation = Box::pin(server.legacy_sessions.create_session(
            &service,
            server.budget.try_acquire().unwrap(),
            300,
            server.proxy.admission.clone(),
            tokio_util::sync::CancellationToken::new(),
            epoch.clone(),
        ));
        assert!(futures::poll!(&mut creation).is_pending());
        tokio::task::yield_now().await;
        let mut revocation = Box::pin(server.proxy.revoke_http_requests());
        assert!(futures::poll!(&mut revocation).is_pending());
        assert!(epoch.is_cancelled());
        let mut next_epoch = Box::pin(server.proxy.request_token());
        assert!(futures::poll!(&mut next_epoch).is_pending());
        if shutdown {
            let mut stop = Box::pin(server.proxy.shutdown(DEADLINE));
            assert!(futures::poll!(&mut stop).is_pending());
            drop(admission);
            let (created, revoked, stopped) = tokio::join!(creation, revocation, stop);
            assert!(created.is_err());
            revoked.unwrap();
            stopped.unwrap();
        } else {
            drop(admission);
            let (created, revoked) = tokio::join!(creation, revocation);
            assert!(created.is_err());
            revoked.unwrap();
        }
        assert_eq!(next_epoch.await.is_cancelled(), shutdown);
        assert_eq!(server.legacy_sessions.active_count().await, 0);
        assert_eq!(server.budget.available_permits(), 1);
        assert!(server.proxy.admission.try_write().is_ok());
        assert!(!server.proxy.cleanup_failed());
        server.close().await;
    }
}
