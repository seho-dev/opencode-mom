//! Socket-level regression: an upstream that accepts the single reload POST
//! and then disconnects produces a full HTTP 500 typed `unknown` outcome.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use reqwest::Client;
use serde_json::{json, Value};

struct FakeUpstream {
    url: String,
    posts: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl FakeUpstream {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let posts = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let count = posts.clone();
        let stopping = stop.clone();
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut buf = Vec::new();
                let mut byte = [0u8; 1];
                while !buf.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => buf.push(byte[0]),
                    }
                    if buf.len() > 8192 {
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&buf).to_string();
                let mut parts = request.lines().next().unwrap_or("").split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");
                match (method, path) {
                    ("GET", "/api/info") => {
                        let body = br#"{"version":"2.0.22","pid":42}"#;
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(body);
                    }
                    ("POST", path) if path.starts_with("/api/location/reload") => {
                        count.fetch_add(1, Ordering::SeqCst);
                        // Drop the stream without a response: simulated disconnect.
                    }
                    _ => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 500 Unexpected\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                        );
                    }
                }
            }
        });
        Self {
            url,
            posts,
            stop,
            worker: Some(worker),
        }
    }

    fn posts(&self) -> usize {
        self.posts.load(Ordering::SeqCst)
    }
}

impl Drop for FakeUpstream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn seed_target(home: &Path, url: &str) {
    let dir = home.join(".config").join("opencode-mom");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("opencode-service.json");
    fs::write(&path, format!(r#"{{"url":"{url}","password":null}}"#)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[tokio::test]
async fn reload_upstream_disconnect_returns_full_http500_typed_unknown() {
    let upstream = FakeUpstream::start();
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_target(home.path(), &upstream.url);
    mom_core::opencode::target::initialize(&paths).unwrap();

    let mut listener = Listener::bind(0, paths).await.unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let code = listener.new_pairing().unwrap();
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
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

    let response = client
        .post(format!("{origin}/api/v1/opencode/reload"))
        .header("cookie", &cookie)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&json!({}))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 500);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("configuration_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("unknown"));
    assert_eq!(upstream.posts(), 1, "reload must not be retried");
    assert_eq!(
        body["error"]["message"],
        json!("Configuration unavailable"),
        "upstream detail must not be echoed: {body}"
    );

    listener.shutdown().await.unwrap();
}
