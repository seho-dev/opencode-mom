//! Loopback coverage for `GET /api/v1/preferences`: auth, allowlist and the
//! in-flight write barrier. Only the HTTP boundary is under test — no native
//! preference saver is involved.

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use mom_core::models::AppConfig;
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use mom_http::server::{OwnerHooks, PreferencesSaver};
use reqwest::Client;
use serde_json::{json, Value};

const GROUP_CANARY: &str = "group-name-canary";
const PROVIDER_CANARY: &str = "provider-secret-canary";
const PROJECT_CANARY: &str = "/private/project-canary";

fn seed_config(paths: &ConfigPaths) {
    let mut config = AppConfig::default();
    config.state.preferences.theme = mom_core::models::ThemePreference::Light;
    config.state.preferences.locale = mom_core::models::LocalePreference::Zh;
    config.state.preferences.default_plugin = mom_core::models::DefaultPlugin::Slim;
    config.state.selected_group_name = Some(GROUP_CANARY.to_owned());
    config.projects.push(mom_core::models::ProjectFolder {
        id: "11111111-1111-4111-8111-111111111111".parse().unwrap(),
        path: PROJECT_CANARY.to_owned(),
    });
    fs::create_dir_all(paths.config_file().parent().unwrap()).unwrap();
    fs::write(
        paths.config_file(),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let opencode = paths.opencode_file();
    fs::create_dir_all(opencode.parent().unwrap()).unwrap();
    fs::write(
        opencode,
        serde_json::to_string(&json!({
            "$schema": "https://opencode.ai/config.json",
            "providers": {
                "canary": {
                    "settings": { "apiKey": PROVIDER_CANARY },
                    "models": {}
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
}

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn pair(listener: &Listener, client: &Client) -> String {
    let origin = format!("http://127.0.0.1:{}", listener.address.port());
    let code = listener.new_pairing().unwrap();
    let response = client
        .post(format!("{origin}/api/v1/pairing"))
        .header("x-mom-pairing", "1")
        .header("origin", &origin)
        .json(&json!({ "code": code }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let cookie_hdr = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .to_owned();
    let body: Value = response.json().await.unwrap();
    assert!(
        body["data"]["token"].is_null(),
        "token must not appear in body"
    );
    cookie_hdr.split(';').next().unwrap().trim().to_owned()
}

fn assert_preferences_allowlist(body: &Value) {
    assert_eq!(body["ok"], json!(true));
    assert_eq!(body["data"]["theme"], json!("light"));
    assert_eq!(body["data"]["locale"], json!("zh"));
    assert_eq!(body["data"]["defaultPlugin"], json!("slim"));
    let text = body.to_string();
    for canary in [GROUP_CANARY, PROVIDER_CANARY, PROJECT_CANARY] {
        assert!(
            !text.contains(canary),
            "preferences leaked {canary}: {text}"
        );
    }
    assert!(
        !text.contains("selectedGroup"),
        "preferences leaked selection"
    );
    assert!(!text.contains("projects"), "preferences leaked projects");
}

#[tokio::test(flavor = "multi_thread")]
async fn preferences_get_waits_for_in_flight_write_and_returns_committed_value() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_config(&paths);
    let mut listener = Listener::bind_with_hooks(
        0,
        paths.clone(),
        None,
        std::sync::Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        OwnerHooks {
            auth_mode: mom_http::server::AuthMode::Browser,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let client = client();
    let token = pair(&listener, &client).await;
    let origin = format!("http://127.0.0.1:{}", listener.address.port());

    let (acquired_tx, acquired_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let writer_paths = paths.clone();
    let writer = thread::spawn(move || {
        let _guard = mom_core::models::config_write_lock();
        acquired_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut config = mom_core::models::load_config(&writer_paths.config_file()).unwrap();
        config.state.preferences.theme = mom_core::models::ThemePreference::Dark;
        mom_core::models::save_config(&writer_paths.config_file(), &config).unwrap();
    });
    acquired_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(listener.owner.work.active(), 0);

    let mut get = Box::pin(tokio::spawn({
        let client = client.clone();
        let url = format!("{origin}/api/v1/preferences");
        let token = token.clone();
        let origin = origin.clone();
        async move {
            client
                .get(url)
                .header("cookie", token)
                .header("x-mom-session", "1")
                .header("origin", origin)
                .send()
                .await
                .unwrap()
        }
    }));
    // The GET handler takes the process-wide config write lock in a blocking
    // worker. Once accepted work is active and the writer holds that lock, the
    // GET must remain pending; the 100ms timeout makes the check deterministic.
    tokio::time::timeout(Duration::from_secs(5), async {
        while listener.owner.work.active() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("GET must reach the config read path");
    assert!(
        tokio::time::timeout(Duration::from_millis(100), get.as_mut())
            .await
            .is_err(),
        "GET must not answer while a config writer holds the lock"
    );

    release_tx.send(()).unwrap();
    writer.join().unwrap();

    let response = get.await.unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["theme"], json!("dark"));
    assert_eq!(body["data"]["locale"], json!("zh"));
    assert_eq!(body["data"]["defaultPlugin"], json!("slim"));
    for canary in [GROUP_CANARY, PROVIDER_CANARY, PROJECT_CANARY] {
        assert!(!body.to_string().contains(canary), "leaked {canary}");
    }

    listener.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelled_put_then_get_waits_for_commit_and_saver_runs_once() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_config(&paths);

    let calls = Arc::new(AtomicUsize::new(0));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let counter = calls.clone();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let saver_paths = paths.clone();
    let saver: PreferencesSaver = Arc::new(move |preferences| {
        counter.fetch_add(1, Ordering::SeqCst);
        entered_tx.send(()).unwrap();
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        let _write = mom_core::models::config_write_lock();
        let mut config = mom_core::models::load_config(&saver_paths.config_file()).unwrap();
        config.state.preferences = preferences;
        mom_core::models::save_config(&saver_paths.config_file(), &config).unwrap();
        Ok(())
    });
    let mut listener = Listener::bind_with_hooks(
        0,
        paths.clone(),
        None,
        std::sync::Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        OwnerHooks {
            auth_mode: mom_http::server::AuthMode::Browser,
            preferences_saver: Some(saver),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let client = client();
    let token = pair(&listener, &client).await;
    let origin = format!("http://127.0.0.1:{}", listener.address.port());

    // PUT first: the saver blocks until released while holding the transition mutex.
    let put_client = client.clone();
    let put_token = token.clone();
    let put_origin = origin.clone();
    let put = tokio::spawn(async move {
        put_client
            .put(format!("{put_origin}/api/v1/preferences"))
            .header("cookie", &put_token)
            .header("x-mom-session", "1")
            .header("origin", &put_origin)
            .json(&json!({
                "theme": "dark",
                "locale": "en",
                "defaultPlugin": "omo"
            }))
            .send()
            .await
    });
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Cancel the client waiter; the accepted PUT worker must keep running.
    put.abort();

    // GET arrives while the PUT still holds the lock: no early response.
    let mut get = Box::pin(
        client
            .get(format!("{origin}/api/v1/preferences"))
            .header("cookie", &token)
            .header("x-mom-session", "1")
            .header("origin", &origin)
            .send(),
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), get.as_mut())
            .await
            .is_err(),
        "GET must not answer before the blocked PUT commits"
    );

    release_tx.send(()).unwrap();
    let _ = put.await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "saver must run exactly once even after client cancellation"
    );

    let response = client
        .get(format!("{origin}/api/v1/preferences"))
        .header("cookie", &token)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["data"]["theme"], json!("dark"));
    assert_eq!(body["data"]["locale"], json!("en"));
    assert_eq!(body["data"]["defaultPlugin"], json!("omo"));

    listener.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn preferences_get_requires_auth_and_returns_only_allowlisted_fields() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    seed_config(&paths);
    let mut listener = Listener::bind_with_hooks(
        0,
        paths,
        None,
        std::sync::Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        OwnerHooks {
            auth_mode: mom_http::server::AuthMode::Browser,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let client = client();
    let token = pair(&listener, &client).await;
    let origin = format!("http://127.0.0.1:{}", listener.address.port());

    let unauthenticated = client
        .get(format!("{origin}/api/v1/preferences"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), 401);
    assert!(!unauthenticated.text().await.unwrap().contains(GROUP_CANARY));

    let response = client
        .get(format!("{origin}/api/v1/preferences"))
        .header("cookie", &token)
        .header("x-mom-session", "1")
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_preferences_allowlist(&body);

    listener.shutdown().await.unwrap();
}
