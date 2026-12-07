//! Socket-level regression for POST /api/v1/plugins/update through the real
//! management listener: an accepted upstream POST that disconnects returns a
//! full HTTP 500 typed `unknown` outcome and is never retried. A target that is
//! rejected before dispatch performs no upstream POST at all.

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

const DECLARED: &str = "pkg";
const UNDECLARED: &str = "not-declared";

struct FakeUpstream {
    url: String,
    update_posts: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl FakeUpstream {
    fn start(directory: String, config_path: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let update_posts = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let posts = update_posts.clone();
        let stopping = stop.clone();
        let declared = DECLARED.to_owned();
        let worker = thread::spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let request = read_request(&mut stream);
                let path = request.path.as_str();
                match (request.method.as_str(), path) {
                    ("GET", "/api/info") => {
                        respond(&mut stream, 200, &json!({"version":"2.0.22","pid":42}));
                    }
                    ("GET", "/api/plugin") => {
                        respond(&mut stream, 200, &runtime_envelope(&directory, DECLARED));
                    }
                    ("GET", "/api/config") => {
                        respond(
                            &mut stream,
                            200,
                            &json!([{
                                "type": "document",
                                "path": config_path,
                                "info": { "plugins": [declared] }
                            }]),
                        );
                    }
                    ("POST", "/api/plugin/update") => {
                        posts.fetch_add(1, Ordering::SeqCst);
                        assert_eq!(request.body, json!({"targets":[DECLARED]}));
                        // Accept the POST, then disconnect without any response.
                    }
                    _ => {
                        respond(&mut stream, 500, &json!({"PRIVATE":"upstream detail"}));
                    }
                }
            }
        });
        Self {
            url,
            update_posts,
            stop,
            worker: Some(worker),
        }
    }

    fn posts(&self) -> usize {
        self.update_posts.load(Ordering::SeqCst)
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

struct Request {
    method: String,
    path: String,
    body: Value,
}

fn read_request(stream: &mut TcpStream) -> Request {
    let mut header_bytes = Vec::new();
    let mut byte = [0u8; 1];
    while !header_bytes.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(0) | Err(_) => break,
            Ok(_) => header_bytes.push(byte[0]),
        }
        if header_bytes.len() > 16 * 1024 {
            break;
        }
    }
    let headers = String::from_utf8_lossy(&header_bytes).to_string();
    let mut words = headers.lines().next().unwrap_or("").split_whitespace();
    let method = words.next().unwrap_or("").to_owned();
    let raw_path = words.next().unwrap_or("").to_owned();
    let path = raw_path.split('?').next().unwrap_or("").to_owned();
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    let mut body = vec![0u8; content_length.min(8192)];
    if !body.is_empty() {
        let _ = stream.read_exact(&mut body);
    }
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Request { method, path, body }
}

fn respond(stream: &mut TcpStream, status: u16, value: &Value) {
    let body = serde_json::to_vec(value).unwrap();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}

fn runtime_envelope(directory: &str, target: &str) -> Value {
    json!({
        "location": { "directory": directory },
        "data": [{
            "id": "custom.plugin",
            "source": { "type": "package", "target": target, "version": "1.0.0", "outdated": true },
            "features": { "server": true },
            "state": { "status": "active" }
        }]
    })
}

fn seed(home: &Path) -> ConfigPaths {
    let paths = ConfigPaths::for_home(home);
    let config = paths.opencode_file();
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, json!({"plugins":[DECLARED]}).to_string()).unwrap();
    paths
}

fn seed_target(paths: &ConfigPaths, url: &str) {
    let dir = paths.home_dir().join(".config").join("opencode-mom");
    fs::create_dir_all(&dir).unwrap();
    let target = dir.join("opencode-service.json");
    fs::write(&target, format!(r#"{{"url":"{url}","password":null}}"#)).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

async fn paired(origin: &str, client: &Client, listener: &Listener) -> String {
    let code = listener.new_pairing().unwrap();
    let pairing = client
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", origin)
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
    cookie_hdr.split(';').next().unwrap().trim().to_owned()
}

#[tokio::test]
async fn plugin_update_outcomes_over_real_loopback() {
    let home = tempfile::tempdir().unwrap();
    let paths = seed(home.path());
    let directory = std::env::current_dir()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let config_path = paths.opencode_file().to_str().unwrap().to_owned();
    let upstream = FakeUpstream::start(directory, config_path);
    seed_target(&paths, &upstream.url);
    mom_core::opencode::target::initialize(&paths).unwrap();

    let mut listener = Listener::bind(0, paths).await.unwrap();
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let token = paired(&origin, &client, &listener).await;

    // Rejection before dispatch: an undeclared target performs no upstream POST.
    let rejected = client
        .post(format!("{origin}/api/v1/plugins/update"))
        .header("cookie", &token)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&json!({ "target": UNDECLARED }))
        .send()
        .await
        .unwrap();
    let rejected_status = rejected.status();
    let rejected_text = rejected.text().await.unwrap_or_default();
    assert_eq!(rejected_status, 400, "reject body: {rejected_text}");
    let body: Value = serde_json::from_str(&rejected_text).unwrap_or(json!({}));
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("validation_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("not_dispatched"));
    assert_eq!(
        upstream.posts(),
        0,
        "rejected update must not reach the upstream"
    );

    // Accepted POST then disconnect: full HTTP 500 typed unknown, no retry.
    let response = client
        .post(format!("{origin}/api/v1/plugins/update"))
        .header("cookie", &token)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .json(&json!({ "target": DECLARED }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 500);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["ok"], json!(false));
    assert_eq!(body["error"]["code"], json!("configuration_failed"));
    assert_eq!(body["outcome"]["disposition"], json!("unknown"));
    assert_eq!(
        body["error"]["message"],
        json!("Configuration unavailable"),
        "upstream detail must not be echoed: {body}"
    );
    assert_eq!(upstream.posts(), 1, "plugin update must not be retried");

    listener.shutdown().await.unwrap();
}
