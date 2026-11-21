use std::time::{Duration, Instant};

use crate::error::{ErrorCode, MutationDisposition, MutationOutcome};
use crate::opencode::token_usage::tests::{connection, healthy_response, respond, FakeApi};

#[test]
fn reload_accepts_204_and_never_retries_or_exposes_errors() {
    for status in [204, 200, 302, 401, 500] {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let requested = calls.clone();
        let api = FakeApi::new(move |target, stream| {
            if target == "/api/info" {
                healthy_response(stream);
            } else {
                assert_eq!(target, "/api/location/reload");
                requested.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                respond(
                    stream,
                    status,
                    "",
                    if status == 204 { b"" } else { b"PRIVATE_ERROR" },
                );
            }
        });
        let result = connection(&api).reload(Instant::now() + Duration::from_secs(1));
        if status == 204 {
            assert_eq!(result.unwrap().disposition, MutationDisposition::Applied);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.code, ErrorCode::ConfigurationFailed);
            assert_eq!(
                error.outcome,
                Some(MutationOutcome::new(MutationDisposition::Unknown))
            );
            assert!(!error.message.contains("PRIVATE"));
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}

#[test]
fn reload_connection_loss_and_untrusted_response_are_unknown_after_one_post() {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    for failure in ["disconnect", "malformed", "timeout"] {
        let posts = Arc::new(AtomicUsize::new(0));
        let count = posts.clone();
        let api = FakeApi::new(move |path, stream| {
            if path == "/api/info" {
                healthy_response(stream);
                return;
            }
            assert_eq!(path, "/api/location/reload");
            count.fetch_add(1, Ordering::SeqCst);
            match failure {
                "malformed" => stream.write_all(b"PRIVATE_INVALID_HTTP\r\n\r\n").unwrap(),
                "timeout" => std::thread::sleep(Duration::from_millis(300)),
                _ => {}
            }
        });
        let connection = connection(&api);
        let error = connection
            .reload(Instant::now() + Duration::from_millis(150))
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ConfigurationFailed);
        assert_eq!(
            error.outcome,
            Some(MutationOutcome::new(MutationDisposition::Unknown))
        );
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            serde_json::json!({
                "code": "configuration_failed",
                "message": error.message,
                "outcome": {"disposition": "unknown"}
            })
        );
        assert!(!error.message.contains("PRIVATE"));
        assert_eq!(posts.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn reload_expired_preflight_is_not_dispatched() {
    let api = FakeApi::new(|path, stream| {
        assert_eq!(path, "/api/info", "no POST allowed");
        healthy_response(stream);
    });
    let connection = connection(&api);
    let error = connection.reload(Instant::now()).unwrap_err();
    assert_eq!(
        error.outcome,
        Some(MutationOutcome::new(MutationDisposition::NotDispatched))
    );
}
