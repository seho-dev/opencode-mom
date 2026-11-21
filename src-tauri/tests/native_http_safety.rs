#![cfg(feature = "native-safety-test")]
#![forbid(unsafe_code)]

//! Real-owner desktop safety integration. Exercises the exact production
//! `set_service_target_owned` transaction (Power/Island/Notification
//! prepare → persist → invalidate → finish) through the feature-gated
//! `native_safety_test::Owner` seam, and production `bootstrap_session`
//! through `native_safety_test::bootstrap`. No native policy, OS
//! notification, or real window is touched; all state lives in a temporary
//! HOME and the only socket is the loopback management listener.
//!
//! Run serially (`--test-threads=1`): the production target transition uses a
//! process-global mutex shared by these cases.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mom_core::accepted_work::AcceptedWork;
use mom_core::error::{AppError, ErrorCode, MutationDisposition};
use mom_core::opencode::target::transition;
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;
use opencode_mom_tauri::native_safety_test::{bootstrap, Owner};
use tauri::async_runtime::block_on;

const URL: &str = "http://127.0.0.1:1";

fn owner(root: &Path, target: PathBuf) -> Owner {
    Owner::new(root, target).unwrap()
}

fn assert_error(error: &AppError, code: ErrorCode, disposition: Option<MutationDisposition>) {
    assert_eq!(error.code, code, "unexpected error code: {error:?}");
    if let Some(expected) = disposition {
        assert_eq!(
            error.outcome.as_ref().map(|outcome| outcome.disposition),
            Some(expected),
            "error must carry the typed outcome: {error:?}"
        );
    }
}

#[test]
fn preparation_busy_leaves_target_absent_snapshot_and_all_generations_unchanged_not_dispatched() {
    let home = tempfile::tempdir().unwrap();
    let target = home.path().join("opencode-service.json");
    let owner = owner(home.path(), target.clone());

    let before = owner.snapshot().unwrap();
    let generations = owner.generations();
    owner.set_preparing(true);

    let finished = Arc::new(AtomicBool::new(false));
    let observed = finished.clone();
    let error = owner
        .set_target(URL, move |_| observed.store(true, Ordering::SeqCst))
        .unwrap_err();

    assert_error(
        &error,
        ErrorCode::Busy,
        Some(MutationDisposition::NotDispatched),
    );
    assert!(error.message.contains("Lid protection"));
    assert!(!finished.load(Ordering::SeqCst), "finish must never run");
    assert!(!target.exists(), "busy preparation must not persist");
    assert_eq!(
        owner.snapshot().unwrap().revision,
        before.revision,
        "snapshot revision must be unchanged"
    );
    assert_eq!(owner.generations(), generations, "no generation may move");
}

#[test]
fn persist_failure_with_parent_as_file_leaves_snapshot_and_generations_unchanged_without_finish() {
    let home = tempfile::tempdir().unwrap();
    // The target's parent is a regular file: publish cannot create the temp
    // file inside it, so `set_with_refresh` fails before commit.
    let parent = home.path().join("not-a-directory");
    fs::write(&parent, "canary").unwrap();
    let target = parent.join("opencode-service.json");
    let owner = owner(home.path(), target.clone());
    let generations = owner.generations();

    let finished = Arc::new(AtomicBool::new(false));
    let observed = finished.clone();
    let error = owner
        .set_target(URL, move |_| observed.store(true, Ordering::SeqCst))
        .unwrap_err();

    assert_error(
        &error,
        ErrorCode::ConfigurationFailed,
        Some(MutationDisposition::NotDispatched),
    );
    assert!(!finished.load(Ordering::SeqCst), "finish must never run");
    assert!(!target.exists(), "failed persist must not create target");
    assert_eq!(
        fs::read_to_string(&parent).unwrap(),
        "canary",
        "parent untouched"
    );
    assert_eq!(
        owner.generations(),
        generations,
        "no invalidation on persist failure"
    );
}

#[test]
fn successful_target_commits_before_finish_with_generations_incremented_and_no_transition_lock() {
    let home = tempfile::tempdir().unwrap();
    let target = home.path().join("opencode-service.json");
    let owner = owner(home.path(), target.clone());

    let before = owner.snapshot().unwrap();
    let generations = owner.generations();
    let before_finish = before.clone();
    let target_finish = target.clone();
    let owner_ref = &owner;

    let observed = Arc::new(Mutex::new(Vec::new()));
    let recorder = observed.clone();
    let status = owner
        .set_target(URL, move |generation| {
            // finish runs after persist + invalidate, but outside the
            // production target-transition lock.
            let stale = before_finish.ensure_current().is_err();
            let committed = target_finish.exists();
            let transition_free = transition().is_ok();
            recorder.lock().unwrap().push((
                stale,
                committed,
                generation.is_some(),
                transition_free,
                owner_ref.generations(),
            ));
            std::thread::sleep(Duration::from_millis(5));
        })
        .unwrap();

    assert_eq!(status.target.mode, "explicit");
    assert_eq!(status.target.url.as_deref(), Some(URL));
    let records = observed.lock().unwrap();
    assert_eq!(records.len(), 1, "finish must run exactly once");
    let (stale, committed, has_generation, transition_free, after) = records[0];
    assert!(
        stale,
        "the pre-change snapshot must be stale at finish time"
    );
    assert!(committed, "target must be persisted before finish runs");
    assert!(has_generation, "island refresh must supply a generation");
    assert!(transition_free, "finish must not hold the transition lock");
    assert!(after.0 > generations.0, "power generation must advance");
    assert!(after.1 > generations.1, "island generation must advance");
    assert!(
        after.2 > generations.2,
        "notification generation must advance"
    );
    drop(records);

    let after = owner.snapshot().unwrap();
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(after.selection.url.as_deref(), Some(URL));
    assert!(target.exists());
}

#[test]
fn bootstrap_accepts_native_labels_and_origins_but_rejects_foreign_port_and_userinfo_then_closes() {
    let started = Instant::now();
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let mut listener = block_on(Listener::bind_with_owner(
        0,
        paths,
        None,
        Arc::new(AcceptedWork::default()),
    ))
    .unwrap();

    for label in ["main", "tray", "island"] {
        for url in ["tauri://localhost", "http://tauri.localhost"] {
            let value = bootstrap(label, url, &listener).unwrap();
            let token = value["token"].as_str().unwrap();
            assert_eq!(token.len(), 64, "bootstrap must issue a real session token");
            assert_eq!(
                value["endpoint"].as_str().unwrap(),
                format!("http://{}", listener.address)
            );
            assert!(
                listener.owner.sessions.authenticate_bearer(token),
                "issued token must authenticate"
            );
        }
    }

    for (label, url) in [
        ("settings", "tauri://localhost"),
        ("main", "https://evil.example"),
        ("main", "tauri://localhost:8080"),
        ("main", "http://user@tauri.localhost"),
    ] {
        let error = bootstrap(label, url, &listener).unwrap_err();
        assert_error(&error, ErrorCode::ValidationFailed, None);
    }

    listener.owner.sessions.close();
    let error = bootstrap("main", "tauri://localhost", &listener).unwrap_err();
    assert_error(&error, ErrorCode::ConfigurationFailed, None);
    assert_eq!(error.message, "Management session unavailable");
    block_on(listener.shutdown()).unwrap();

    assert!(
        started.elapsed() < Duration::from_secs(5),
        "suite must stay bounded"
    );
}

// R-010: desktop fixed port 18766 must fail fast when already occupied.
// Uses the same bind_with_hooks path that desktop startup calls; documents
// the startup failure without launching Tauri.
#[test]
fn management_bind_fails_fast_when_port_already_occupied() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    // Occupy the desktop management port.
    let occupant = std::net::TcpListener::bind(("127.0.0.1", 18766));
    let Ok(_occupant) = occupant else {
        // Port already held by something else on this machine — skip.
        return;
    };
    let result = block_on(Listener::bind_with_owner(
        18766,
        paths,
        Some("http://tauri.localhost"),
        Arc::new(AcceptedWork::default()),
    ));
    assert!(
        result.is_err(),
        "bind must fail when port 18766 is occupied"
    );
    let err = result.err().unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
}

// R-009: repeated bootstrap for the same window supersedes prior sessions so
// the 32-slot pool is not exhausted by WebView reloads, and simultaneous
// independent windows each hold their own live session.
#[test]
fn repeated_bootstrap_for_same_window_does_not_exhaust_session_pool() {
    let home = tempfile::tempdir().unwrap();
    let paths = ConfigPaths::for_home(home.path());
    let mut listener = block_on(Listener::bind_with_owner(
        0,
        paths,
        Some("tauri://localhost"),
        Arc::new(AcceptedWork::default()),
    ))
    .unwrap();

    let mut last_token = String::new();
    for _ in 0..40 {
        let value = bootstrap("main", "tauri://localhost", &listener).unwrap();
        let token = value["token"].as_str().unwrap().to_owned();
        assert_eq!(token.len(), 64);
        if !last_token.is_empty() {
            assert!(
                !listener.owner.sessions.authenticate_bearer(&last_token),
                "previous token must be superseded"
            );
        }
        assert!(
            listener.owner.sessions.authenticate_bearer(&token),
            "current token must be valid"
        );
        last_token = token;
    }
    assert_eq!(
        listener.owner.sessions.session_count(),
        1,
        "supersession keeps pool size at 1 for a single window"
    );

    // Simultaneous independent windows each hold their own live session.
    let tray = bootstrap("tray", "tauri://localhost", &listener).unwrap();
    let island = bootstrap("island", "tauri://localhost", &listener).unwrap();
    assert!(listener
        .owner
        .sessions
        .authenticate_bearer(tray["token"].as_str().unwrap()));
    assert!(listener
        .owner
        .sessions
        .authenticate_bearer(island["token"].as_str().unwrap()));
    assert!(listener.owner.sessions.authenticate_bearer(&last_token));
    assert_eq!(
        listener.owner.sessions.session_count(),
        3,
        "three independent windows must each hold one session"
    );

    block_on(listener.shutdown()).unwrap();
}
