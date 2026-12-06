use super::common::*;
use serde_json::json;

#[tokio::test]
async fn external_proxy_path_requires_auth_and_old_mcp_path_is_not_found() {
    let mut server = TestServer::start(4).await;
    let client = http_client();
    let addr = server.http.bound_addr().await.unwrap();

    for (path, expected) in [
        ("/mcp-proxy", reqwest::StatusCode::UNAUTHORIZED),
        (
            "/mcp-proxy?server=legacy-svc",
            reqwest::StatusCode::UNAUTHORIZED,
        ),
        ("/mcp", reqwest::StatusCode::NOT_FOUND),
        ("/mcp?server=legacy-svc", reqwest::StatusCode::NOT_FOUND),
    ] {
        for method in [
            reqwest::Method::POST,
            reqwest::Method::GET,
            reqwest::Method::DELETE,
        ] {
            let response = client
                .request(method.clone(), format!("http://{addr}{path}"))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{method} {path}");
        }
    }

    for path in ["/mcp", "/mcp?server=legacy-svc"] {
        for method in [
            reqwest::Method::GET,
            reqwest::Method::POST,
            reqwest::Method::DELETE,
        ] {
            let response = client
                .request(method.clone(), format!("http://{addr}{path}"))
                .bearer_auth(&server.raw_token)
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                reqwest::StatusCode::NOT_FOUND,
                "{method} {path}"
            );
        }
    }
    assert_eq!(server.budget.available_permits(), 4);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), server.events.recv())
            .await
            .is_err()
    );

    server.close().await;
}

#[tokio::test]
async fn unauthenticated_request_rejected_401_zero_spawns() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    let res = client
        .post(format!("{}?server=modern-svc", server.url))
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert_eq!(server.budget.available_permits(), 4);

    let no_event = tokio::time::timeout(Duration::from_millis(50), server.events.recv())
        .await
        .is_err();
    assert!(no_event);

    server.close().await;
}

#[tokio::test]
async fn wrong_key_rejected_401_zero_spawns() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    let res = client
        .post(format!("{}?server=modern-svc", server.url))
        .header("Authorization", "Bearer invalid-wrong-token")
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();

    assert_eq!(res.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert_eq!(server.budget.available_permits(), 4);

    let no_event = tokio::time::timeout(Duration::from_millis(50), server.events.recv())
        .await
        .is_err();
    assert!(no_event);

    server.close().await;
}

#[tokio::test]
async fn bad_origin_rejected_403_zero_spawns() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    for bad_origin in ["null", "https://malicious.com", "http://evil.org:18765"] {
        let res = client
            .post(format!("{}?server=modern-svc", server.url))
            .header("Authorization", format!("Bearer {}", server.raw_token))
            .header("Origin", bad_origin)
            .json(&initialize(LEGACY))
            .send()
            .await
            .unwrap();

        assert_eq!(res.status(), reqwest::StatusCode::FORBIDDEN);
        assert_eq!(server.budget.available_permits(), 4);
    }

    let no_event = tokio::time::timeout(Duration::from_millis(50), server.events.recv())
        .await
        .is_err();
    assert!(no_event);

    server.close().await;
}

#[tokio::test]
async fn bad_host_rejected_400_zero_spawns() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    for bad_host in ["evil.com", "*.attacker.org", "internal.corp"] {
        let res = client
            .post(format!("{}?server=modern-svc", server.url))
            .header("Authorization", format!("Bearer {}", server.raw_token))
            .header("Host", bad_host)
            .json(&initialize(LEGACY))
            .send()
            .await
            .unwrap();

        assert_eq!(res.status(), reqwest::StatusCode::BAD_REQUEST);
        assert_eq!(server.budget.available_permits(), 4);
    }

    let no_event = tokio::time::timeout(Duration::from_millis(50), server.events.recv())
        .await
        .is_err();
    assert!(no_event);

    server.close().await;
}

#[tokio::test]
async fn unknown_and_disabled_services_rejected_404_zero_spawns() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    for target in ["non-existent-svc", "disabled-svc"] {
        let res = client
            .post(format!("{}?server={}", server.url, target))
            .header("Authorization", format!("Bearer {}", server.raw_token))
            .json(&initialize(LEGACY))
            .send()
            .await
            .unwrap();

        assert_eq!(res.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(server.budget.available_permits(), 4);
    }

    let no_event = tokio::time::timeout(Duration::from_millis(50), server.events.recv())
        .await
        .is_err();
    assert!(no_event);

    server.close().await;
}

#[tokio::test]
async fn duplicate_or_missing_server_query_rejected_400_zero_spawns() {
    let mut server = TestServer::start(4).await;
    let client = http_client();

    let res_missing = client
        .post(&server.url)
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();
    assert_eq!(res_missing.status(), reqwest::StatusCode::BAD_REQUEST);

    let res_dup = client
        .post(format!(
            "{}?server=legacy-svc&server=modern-svc",
            server.url
        ))
        .header("Authorization", format!("Bearer {}", server.raw_token))
        .json(&initialize(LEGACY))
        .send()
        .await
        .unwrap();
    assert_eq!(res_dup.status(), reqwest::StatusCode::BAD_REQUEST);

    assert_eq!(server.budget.available_permits(), 4);

    let no_event = tokio::time::timeout(Duration::from_millis(50), server.events.recv())
        .await
        .is_err();
    assert!(no_event);

    server.close().await;
}

// -----------------------------------------------------------------------------
// Test 2: Legacy Protocol Loop (Initialize, Sessions, ID Isolation, DELETE)
// -----------------------------------------------------------------------------
