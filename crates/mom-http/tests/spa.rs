#![cfg(feature = "embedded-spa")]

//! Socket-level regression for the embedded SPA served by the authenticated
//! MOM HTTP listener: documents are unauthenticated and hardened, hashed public
//! assets are served, API paths never fall back to HTML, and Bearer auth still
//! guards the API.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::{Client, Method, Response, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const FONT: &str = "fonts/space-grotesk-regular.woff2";
const DECLARED: &str = "pkg";

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

async fn start() -> (tempfile::TempDir, Listener, String, Client, String) {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let listener = Listener::bind(0, paths).await.unwrap();
    let code = listener.owner.sessions.new_pairing().unwrap();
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
    assert!(body["data"]["token"].is_null(), "token must not appear in body");
    let cookie = cookie_hdr.split(';').next().unwrap().trim().to_owned();
    (home, listener, cookie, client, origin)
}

fn url(origin: &str, suffix: &str) -> String {
    format!("{origin}{suffix}")
}

async fn raw_get(port: u16, path: &str) -> String {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || raw_get_blocking(port, &path))
        .await
        .unwrap()
}

fn raw_get_blocking(port: u16, path: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .unwrap();
    let request =
        format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAccept: text/html\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut response = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => response.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&response).into_owned()
}

async fn get(client: &Client, origin: &str, suffix: &str, html: bool) -> Response {
    let mut request = client.get(url(origin, suffix));
    if html {
        request = request.header("accept", "text/html,application/xhtml+xml");
    }
    request.send().await.unwrap()
}

fn assert_hardened(response: &Response) {
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
}

fn assert_document_hardened(response: &Response) {
    assert_hardened(response);
    assert_eq!(response.headers()["x-frame-options"], "DENY");
}

fn assert_csp(csp: &str, index: &str) {
    let start = index
        .find("<script>")
        .expect("SPA must inline one bootstrap script");
    let script = &index[start + "<script>".len()..];
    let script = script
        .split_once("</script>")
        .expect("Unclosed SPA bootstrap script")
        .0;
    let hash = base64(&Sha256::digest(script.as_bytes()));
    assert!(
        csp.contains(&format!("'sha256-{hash}'")),
        "CSP must pin the runtime-computed bootstrap hash: {csp}"
    );
    for forbidden in ["unsafe-eval", "http://", "https://", "wasm-unsafe-eval"] {
        assert!(
            !csp.contains(forbidden),
            "CSP must not allow `{forbidden}`: {csp}"
        );
    }
    for required in [
        "default-src 'self'",
        "object-src 'none'",
        "base-uri 'none'",
        "form-action 'none'",
        "frame-ancestors 'none'",
    ] {
        assert!(csp.contains(required), "CSP missing `{required}`: {csp}");
    }
}

#[tokio::test]
async fn documents_are_unauthenticated_with_hardened_headers_and_pinned_csp() {
    let (_home, mut listener, _cookie, client, origin) = start().await;

    let index = get(&client, &origin, "/", true).await;
    assert_eq!(index.status(), StatusCode::OK);
    assert_eq!(index.headers()["content-type"], "text/html; charset=utf-8");
    assert_document_hardened(&index);
    let csp = index.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_owned();
    let html = index.text().await.unwrap();
    assert!(html.starts_with("<!doctype html>"));
    assert_csp(&csp, &html);

    // HEAD mirrors document headers with an empty body and the full length.
    let head = client
        .head(url(&origin, "/"))
        .header("accept", "text/html")
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()["content-type"], "text/html; charset=utf-8");
    assert_eq!(head.headers()["content-length"], html.len().to_string());
    assert_document_hardened(&head);
    assert!(head.bytes().await.unwrap().is_empty());

    // Arbitrary client-side route falls back to the same unauthenticated document.
    let deep = get(&client, &origin, "/groups", true).await;
    assert_eq!(deep.status(), StatusCode::OK);
    assert_eq!(deep.headers()["content-type"], "text/html; charset=utf-8");
    assert_eq!(deep.text().await.unwrap(), html);

    // Without an HTML Accept header, the route is not treated as a document.
    let non_html = get(&client, &origin, "/groups", false).await;
    assert_eq!(non_html.status(), StatusCode::NOT_FOUND);
    assert_eq!(non_html.headers()["content-type"], "application/json");

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn hashed_public_assets_and_fonts_are_served_without_auth() {
    let (_home, mut listener, _cookie, client, origin) = start().await;

    let index = get(&client, &origin, "/", true).await.text().await.unwrap();
    let mut js = None;
    let mut css = None;
    for value in index.split(['"', '\'']) {
        if value.starts_with("/_app/immutable/") && value.ends_with(".js") {
            js = Some(value.to_owned());
        }
        if value.starts_with("/_app/immutable/") && value.ends_with(".css") && css.is_none() {
            css = Some(value.to_owned());
        }
    }
    let js = js.expect("index must reference hashed JS");
    let css = css.expect("index must reference hashed CSS");

    let response = get(&client, &origin, &js, false).await;
    assert_eq!(response.status(), StatusCode::OK, "asset {js}");
    assert_eq!(
        response.headers()["content-type"],
        "text/javascript; charset=utf-8"
    );
    assert_hardened(&response);
    assert!(!response.bytes().await.unwrap().is_empty());

    let response = get(&client, &origin, &css, false).await;
    assert_eq!(response.status(), StatusCode::OK, "asset {css}");
    assert_eq!(
        response.headers()["content-type"],
        "text/css; charset=utf-8"
    );
    assert!(!response.bytes().await.unwrap().is_empty());

    let response = get(&client, &origin, &format!("/{FONT}"), false).await;
    assert_eq!(response.status(), StatusCode::OK, "asset {FONT}");
    assert_eq!(response.headers()["content-type"], "font/woff2");
    assert!(!response.bytes().await.unwrap().is_empty());

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn api_unknown_and_encoded_paths_never_fall_back_to_html() {
    let (home, mut listener, cookie, client, origin) = start().await;
    let config = ConfigPaths::for_home(home.path()).opencode_file();
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, format!(r#"{{"plugins":["{DECLARED}"]}}"#)).unwrap();

    // Unauthenticated API request is a typed 401, not the SPA document.
    let response = get(&client, &origin, "/api/v1/unknown", true).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()["content-type"], "application/json");
    assert!(!response.text().await.unwrap().contains("<!doctype"));

    // Authenticated but unrouted API request is a typed 404, still not HTML.
    let response = client
        .get(url(&origin, "/api/v1/unknown"))
        .header("cookie", &cookie).header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("not_found"));

    // Percent-encoded traversal and encoded separators are rejected before the
    // SPA fallback. Use raw TCP: reqwest normalizes dot segments client-side.
    for suffix in [
        "/%2e%2e/index.html",
        "/_app/%2e%2e/immutable/chunks/x.js",
        "/fonts/%2e%2e/index.html",
        "/%5cindex.html",
        "/..%2findex.html",
    ] {
        let text = raw_get(listener.address.port(), suffix).await;
        assert!(
            text.contains("404"),
            "path {suffix} unexpectedly served SPA: {text}"
        );
        assert!(!text.contains("<!doctype"), "path {suffix} served HTML");
        assert!(!text.contains(DECLARED), "path {suffix} leaked config");
    }
    // Over-long path is rejected by the SPA guard (still no HTML disclosure).
    let long = raw_get(listener.address.port(), &format!("/{}", "a".repeat(2100))).await;
    assert!(!long.contains("<!doctype"), "long path served HTML");
    assert!(!long.contains(DECLARED), "long path leaked config");

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn spa_fallback_guard_rejects_literal_traversal_and_backslash() {
    let (_home, mut listener, _cookie, _client, _origin) = start().await;

    // Literal dot segments and backslash hit the guard directly (unlike the
    // percent-encoded forms above, which are caught by the '%' branch).
    for suffix in [
        "/../index.html",
        "/./index.html",
        "/_app/../index.html",
        "/fonts/../../index.html",
        "/\\index.html",
    ] {
        let text = raw_get(listener.address.port(), suffix).await;
        assert!(
            text.contains("404"),
            "guard path {suffix} unexpectedly served SPA: {text}"
        );
        assert!(
            !text.contains("<!doctype"),
            "guard path {suffix} served HTML"
        );
    }
    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn invalid_host_and_origin_are_rejected_and_api_requires_bearer() {
    let (_home, mut listener, cookie, client, origin) = start().await;

    // Bad authority is rejected even for an otherwise public document.
    let bad_host = client
        .get(url(&origin, "/"))
        .header("accept", "text/html")
        .header("host", "evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_host.status(), StatusCode::BAD_REQUEST);
    let body: Value = bad_host.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("validation_failed"));

    // Forwarded headers cannot spoof the loopback authority.
    let forwarded = client
        .get(url(&origin, "/"))
        .header("accept", "text/html")
        .header("x-forwarded-host", "127.0.0.1:1")
        .send()
        .await
        .unwrap();
    assert_eq!(forwarded.status(), StatusCode::BAD_REQUEST);

    // Bad Origin is rejected on API routes, document GETs skip the origin gate.
    let bad_origin = client
        .get(url(&origin, "/api/v1/groups"))
        .header("origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);
    let body: Value = bad_origin.json().await.unwrap();
    assert_eq!(body["error"]["code"], json!("forbidden"));

    // API still requires a valid Bearer token.
    let missing = get(&client, &origin, "/api/v1/groups", true).await;
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
    let invalid = client
        .get(url(&origin, "/api/v1/groups"))
        .bearer_auth("not-a-session-token")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
    let authorized = client
        .get(url(&origin, "/api/v1/groups"))
        .header("cookie", &cookie).header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(authorized.status(), StatusCode::OK);
    assert_hardened(&authorized);
    let body: Value = authorized.json().await.unwrap();
    assert_eq!(body["ok"], json!(true));

    listener.shutdown().await.unwrap();
}

#[tokio::test]
async fn non_document_methods_do_not_serve_spa() {
    let (_home, mut listener, _cookie, client, origin) = start().await;

    // Non-document methods never fall back to SPA. Auth runs first: unauthenticated
    // POST gets 401; an authenticated unknown route is a typed 404.
    let response = client
        .request(Method::POST, url(&origin, "/groups"))
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()["content-type"], "application/json");

    listener.shutdown().await.unwrap();
}
