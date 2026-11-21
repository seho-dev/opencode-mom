#![cfg(all(unix, feature = "publication-test"))]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

struct Process(Child, Vec<std::thread::JoinHandle<()>>);

impl Drop for Process {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            // SAFETY: the live child starts a new process group owned by this test.
            unsafe { libc::kill(-(self.0.id() as i32), libc::SIGKILL) };
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
        for reader in self.1.drain(..) {
            let _ = reader.join();
        }
    }
}

fn until_line(receiver: &mpsc::Receiver<String>, expected: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let line = receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| panic!("waiting for {expected}: {error}"));
        if line.contains(expected) {
            return line;
        }
    }
}

type LineLog = Arc<Mutex<Vec<String>>>;

fn line_log() -> LineLog {
    Arc::new(Mutex::new(Vec::new()))
}

fn collect_report(log: &LineLog) -> String {
    log.lock().unwrap().join("\n")
}

fn read_lines(
    stream: impl std::io::Read + Send + 'static,
    log: LineLog,
) -> (mpsc::Receiver<String>, std::thread::JoinHandle<()>) {
    let (sender, receiver) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            log.lock().unwrap().push(line.clone());
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    (receiver, reader)
}

#[test]
fn real_process_joins_before_and_after_publication_on_signal() {
    for (stage, signal, long) in [("pre", libc::SIGINT, true), ("post", libc::SIGTERM, true)] {
        let home = tempfile::tempdir().unwrap();
        let script = home.path().join("peer.sh");
        let child_pid = home.path().join("peer.pid");
        let grandchild_pid = home.path().join("grandchild.pid");
        std::fs::write(
            &script,
            format!(
                "echo $$ > '{}'; sleep 60 & echo $! > '{}'; wait\n",
                child_pid.display(),
                grandchild_pid.display()
            ),
        )
        .unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let config_dir = home.path().join(".config/opencode-mom");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(
            config_dir.join("mom-http.json"),
            format!(r#"{{"port":{port},"allowLan":false,"auth":{{"tokenVerifier":null}}}}"#),
        )
        .unwrap();
        std::fs::set_permissions(
            config_dir.join("mom-http.json"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_opencode-mom"))
            .process_group(0)
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env_remove("OPENCODE_CONFIG")
            .env_remove("OPENCODE_CONFIG_DIR")
            .env("MOM_PUBLICATION_TEST_STAGE", stage)
            .env("MOM_PUBLICATION_TEST_PEER", &script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let log = line_log();
        let mut child = Process(child, Vec::new());
        let (stdout, reader) = read_lines(child.0.stdout.take().unwrap(), log.clone());
        child.1.push(reader);
        let (stderr, reader) = read_lines(child.0.stderr.take().unwrap(), log.clone());
        child.1.push(reader);
        until_line(
            &stdout,
            &format!("MOM_PUBLICATION_TEST_{stage}"),
            Duration::from_secs(30),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < deadline, "HTTP listener did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !(child_pid.exists() && grandchild_pid.exists()) {
            assert!(
                Instant::now() < deadline,
                "owned process peer did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let peer: u32 = std::fs::read_to_string(&child_pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let grandchild: u32 = std::fs::read_to_string(&grandchild_pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        for pid in [peer, grandchild] {
            // SAFETY: these PIDs were written by the just-started, owned test peer.
            assert_eq!(unsafe { libc::kill(pid as i32, 0) }, 0);
        }
        let config = home.path().join(".config/opencode-mom/config.json");
        if stage == "post" {
            let data: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
            assert_eq!(data["state"]["preferences"]["locale"], "zh");
        }
        // SAFETY: the PID belongs to the child spawned above and remains owned until wait.
        assert_eq!(unsafe { libc::kill(child.0.id() as i32, signal) }, 0);
        until_line(
            &stderr,
            "MOM_PUBLICATION_TEST_ADMISSION_CLOSED=true",
            Duration::from_secs(5),
        );
        assert!(child.0.try_wait().unwrap().is_none());
        if long {
            until_line(&stderr, "shutdown_incomplete", Duration::from_secs(12));
            assert!(child.0.try_wait().unwrap().is_none());
        }
        writeln!(child.0.stdin.as_mut().unwrap(), "release").unwrap();
        let report = until_line(
            &stderr,
            "accepted workers drained after shutdown deadline; tracked mutation dispositions",
            Duration::from_secs(10),
        );
        assert!(report.ends_with("[0, 0, 1, 0, 0]"), "{report}");
        let deadline = Instant::now() + Duration::from_secs(15);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "process did not exit after publication"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success());
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        for pid in [peer, grandchild] {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let output = Command::new("ps")
                    .args(["-o", "stat=", "-p", &pid.to_string()])
                    .output()
                    .unwrap();
                let state = String::from_utf8_lossy(&output.stdout);
                if state.trim().is_empty() || state.trim().starts_with('Z') {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "owned process {pid} still running: {state}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(config).unwrap()).unwrap();
        assert_eq!(data["state"]["preferences"]["locale"], "zh");
        // Past the soft deadline the shutdown reports must stay truthful.
        let shutdown_log = collect_report(&log);
        assert!(
            shutdown_log.contains("failed to cleanly shut down MOM HTTP service"),
            "past-deadline shutdown must truthfully report HTTP/proxy cleanup failure\n{shutdown_log}"
        );
        assert!(
            shutdown_log.contains("MCP cleanup is still running"),
            "past-deadline shutdown must truthfully report MCP cleanup still running\n{shutdown_log}"
        );
        assert!(
            shutdown_log.contains("MCP cleanup failed; recovery may be required"),
            "past-deadline shutdown must truthfully report MCP cleanup failure\n{shutdown_log}"
        );
    }
}

fn spawn_publication_app(
    home: &std::path::Path,
    stage: &str,
    script: &std::path::Path,
    port: u16,
) -> (
    Process,
    mpsc::Receiver<String>,
    mpsc::Receiver<String>,
    LineLog,
) {
    let config_dir = home.join(".config/opencode-mom");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("mom-http.json"),
        format!(r#"{{"port":{port},"allowLan":false,"auth":{{"tokenVerifier":null}}}}"#),
    )
    .unwrap();
    std::fs::set_permissions(
        config_dir.join("mom-http.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_opencode-mom"))
        .process_group(0)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("OPENCODE_CONFIG")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env("MOM_PUBLICATION_TEST_STAGE", stage)
        .env("MOM_PUBLICATION_TEST_PEER", script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let log = line_log();
    let mut process = Process(child, Vec::new());
    let (stdout, reader) = read_lines(process.0.stdout.take().unwrap(), log.clone());
    process.1.push(reader);
    let (stderr, reader) = read_lines(process.0.stderr.take().unwrap(), log.clone());
    process.1.push(reader);
    (process, stdout, stderr, log)
}

#[test]
fn clean_graceful_shutdown_reports_no_spurious_http_or_proxy_cleanup_failure() {
    for (stage, signal) in [("pre", libc::SIGINT), ("post", libc::SIGTERM)] {
        let home = tempfile::tempdir().unwrap();
        let script = home.path().join("peer.sh");
        let child_pid = home.path().join("peer.pid");
        let grandchild_pid = home.path().join("grandchild.pid");
        std::fs::write(
            &script,
            // Delayed cleanup: peer stays owned until the app closes its
            // stdin during join_cleanup, then exits (no leaked grandchild).
            format!(
                "echo $$ > '{}'; echo $$ > '{}'; read line || true; exit 0\n",
                child_pid.display(),
                grandchild_pid.display()
            ),
        )
        .unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (mut child, stdout, stderr, log) =
            spawn_publication_app(home.path(), stage, &script, port);
        until_line(
            &stdout,
            &format!("MOM_PUBLICATION_TEST_{stage}"),
            Duration::from_secs(30),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < deadline, "HTTP listener did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !(child_pid.exists() && grandchild_pid.exists()) {
            assert!(
                Instant::now() < deadline,
                "owned process peer did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let peer: u32 = std::fs::read_to_string(&child_pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let grandchild: u32 = std::fs::read_to_string(&grandchild_pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Peer is still owned before cleanup; ownership is truthful when it
        // is gone after the app closes its stdin, not leaked.
        for pid in [peer, grandchild] {
            // SAFETY: PID written by the just-started, owned test peer.
            assert_eq!(unsafe { libc::kill(pid as i32, 0) }, 0);
        }
        let config = home.path().join(".config/opencode-mom/config.json");
        if stage == "post" {
            // Post-publication: the rename already committed before the signal.
            let data: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
            assert_eq!(data["state"]["preferences"]["locale"], "zh");
        } else {
            // Pre-publication: nothing is committed before the barrier release.
            assert!(!config.exists());
        }
        // SAFETY: the PID belongs to the child spawned above and remains owned until wait.
        assert_eq!(unsafe { libc::kill(child.0.id() as i32, signal) }, 0);
        until_line(
            &stderr,
            "MOM_PUBLICATION_TEST_ADMISSION_CLOSED=true",
            Duration::from_secs(5),
        );
        assert!(child.0.try_wait().unwrap().is_none());
        // Release the publication barrier inside the soft deadline so accepted
        // work drains before the deadline and the publication applies cleanly.
        writeln!(child.0.stdin.as_mut().unwrap(), "release").unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "process did not exit after publication"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success());
        for pid in [peer, grandchild] {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let output = Command::new("ps")
                    .args(["-o", "stat=", "-p", &pid.to_string()])
                    .output()
                    .unwrap();
                let state = String::from_utf8_lossy(&output.stdout);
                if state.trim().is_empty() || state.trim().starts_with('Z') {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "owned process {pid} still running: {state}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
        assert_eq!(data["state"]["preferences"]["locale"], "zh");
        let shutdown_log = collect_report(&log);
        assert!(
            shutdown_log.contains("MOM_PUBLICATION_TEST_ADMISSION_CLOSED=true"),
            "admission closure must be reported\n{shutdown_log}"
        );
        assert!(
            shutdown_log.contains("MOM_PUBLICATION_TEST_RESULT=applied"),
            "publication must report applied truthfully\n{shutdown_log}"
        );
        // The directly owned peer is closed by join_cleanup after the soft
        // deadline, so exactly one truthful HTTP/proxy cleanup failure report
        // is allowed; a duplicated shutdown path would report it twice.
        for marker in [
            "failed to cleanly shut down MOM HTTP service",
            "MCP cleanup is still running",
            "MCP cleanup failed; recovery may be required",
        ] {
            let count = shutdown_log.matches(marker).count();
            assert_eq!(
                count, 1,
                "expected exactly one truthful {marker} report\n{shutdown_log}"
            );
        }
        // Spurious failure reports must not appear on a clean graceful exit.
        for spurious in [
            "accepted workers remain",
            "accepted workers drained after shutdown deadline",
            "HTTP cleanup task failed",
            "power cleanup task failed",
            "logging cleanup task failed",
        ] {
            assert!(
                !shutdown_log.contains(spurious),
                "clean graceful shutdown must not report {spurious}\n{shutdown_log}"
            );
        }
    }
}
