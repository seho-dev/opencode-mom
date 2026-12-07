//! Focused CLI coverage for `web` redirected stdio and a missing
//! controlling terminal: the command exits 2 with a typed JSON error before
//! `Runtime::start`, so no network listener binds and no config file is
//! created. The no-TTY condition is deterministic: the child calls `setsid`
//! in `pre_exec`, detaching from any terminal the test runner inherited.
//! `--help` returns before that path and has no side effects.

#[cfg(unix)]
use std::io;
use std::path::Path;
use std::process::Command;
#[cfg(unix)]
use std::process::Output;

#[cfg(unix)]
extern "C" {
    fn setsid() -> i32;
}

fn cli(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_opencode-mom-cli"));
    command
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("OPENCODE_CONFIG")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env_remove("OPENCODE_BIN")
        .env_remove("XDG_STATE_HOME");
    command
}

#[cfg(unix)]
fn run_detached(home: &Path, args: &[&str]) -> Output {
    use std::os::unix::process::CommandExt;

    let mut command = cli(home, args);
    // SAFETY: setsid is a plain syscall; the forked child is not a process
    // group leader, so it succeeds and drops the controlling terminal.
    unsafe {
        command.pre_exec(|| {
            if setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.output().unwrap()
}

#[cfg(unix)]
fn assert_validation_json(output: &Output) {
    assert_eq!(
        output.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let body: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(body["ok"], false);
    assert_eq!(body["error"]["code"], "validation_failed");
    assert_eq!(
        body["error"]["message"],
        "Private controlling terminal required for pairing"
    );
    assert!(body.get("data").is_none());
    assert!(
        output.stderr.is_empty(),
        "stderr must stay clean in --json mode"
    );
}

fn assert_untouched(home: &Path) {
    assert_eq!(
        std::fs::read_dir(home).unwrap().count(),
        0,
        "tty gate must reject before ConfigPaths initialization"
    );
}

#[cfg(unix)]
#[test]
fn web_json_without_controlling_terminal_exits_two_without_starting_listener() {
    let home = tempfile::tempdir().unwrap();
    let output = run_detached(home.path(), &["--json", "web"]);
    assert_validation_json(&output);
    assert_untouched(home.path());
}

#[cfg(unix)]
#[test]
fn web_with_explicit_port_without_controlling_terminal_binds_nothing() {
    let home = tempfile::tempdir().unwrap();
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let output = run_detached(home.path(), &["--json", "web", "--port", &port.to_string()]);
    assert_validation_json(&output);
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "port must be free: no listener was started"
    );
    assert_untouched(home.path());
}

#[cfg(unix)]
#[test]
fn web_plain_without_controlling_terminal_reports_error_on_stderr() {
    let home = tempfile::tempdir().unwrap();
    let output = run_detached(home.path(), &["web"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        output.stdout.is_empty(),
        "non-JSON mode prints nothing to stdout"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim(),
        "Private controlling terminal required for pairing"
    );
    assert_untouched(home.path());
}

#[test]
fn help_has_no_side_effects_with_inherited_terminal() {
    let home = tempfile::tempdir().unwrap();
    let output = cli(home.path(), &["--help"]).output().unwrap();
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let help = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        help.split("\n\n").next().unwrap(),
        "opencode-mom-cli [--json] web [--port N]\nopencode-mom-cli [--json] doctor"
    );
    assert!(output.stderr.is_empty());
    assert_untouched(home.path());
}

#[test]
fn removed_commands_are_rejected_before_initialization() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &["serve"][..],
        &["serve", "--port", "1234"],
        &["groups", "list"],
        &["groups", "current"],
        &["groups", "use", "Example"],
        &["status"],
        &["config", "inspect"],
        &["config", "check"],
        &["opencode", "reload", "--yes"],
    ] {
        let output = cli(home.path(), &["--json"]).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
            serde_json::json!({"ok":false,"error":{"code":"validation_failed","message":"Invalid command; use --help"}}),
            "{args:?}"
        );
        assert!(output.stderr.is_empty(), "{args:?}");
    }
    assert_untouched(home.path());
}

#[cfg(unix)]
mod pty {
    use std::ffi::{CStr, CString};
    use std::io::{self, Read, Write};
    use std::net::TcpListener;
    use std::os::raw::{c_char, c_int, c_ulong, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use serde_json::Value;

    use super::cli;

    const O_RDWR: c_int = 0x2;
    const SIGINT: c_int = 2;
    const SIGKILL: c_int = 9;
    const POLLIN: i16 = 0x0001;

    #[cfg(target_os = "macos")]
    const TIOCSCTTY: c_ulong = 0x2000_7461;
    #[cfg(target_os = "linux")]
    const TIOCSCTTY: c_ulong = 0x540E;

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }

    extern "C" {
        fn posix_openpt(flags: c_int) -> c_int;
        fn grantpt(fd: c_int) -> c_int;
        fn unlockpt(fd: c_int) -> c_int;
        fn ptsname(fd: c_int) -> *mut c_char;
        fn open(path: *const c_char, flags: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        fn setsid() -> c_int;
        fn kill(pid: c_int, sig: c_int) -> c_int;
        fn poll(fds: *mut PollFd, nfds: usize, timeout: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    }

    struct MasterFd(c_int);
    impl Drop for MasterFd {
        fn drop(&mut self) {
            // SAFETY: `self.0` is an owned fd from posix_openpt, closed once here.
            unsafe { close(self.0) };
        }
    }

    /// Kills and reaps a still-running child on scope exit, so a panic before
    /// the explicit SIGINT/wait path cannot leave a long-lived serve process.
    struct ReapOnDrop(Option<Child>);
    impl Drop for ReapOnDrop {
        fn drop(&mut self) {
            if let Some(child) = self.0.as_mut() {
                // SAFETY: pid is the spawned child's positive pid; SIGKILL is valid.
                unsafe { kill(child.id() as c_int, SIGKILL) };
                let _ = child.wait();
            }
        }
    }

    fn free_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    /// Seeds an isolated MCP HTTP port so `serve` never attempts the 18765
    /// default. File mode 0600 satisfies private_file's read contract.
    fn seed_http_port(home: &Path, port: u16) {
        let path = home.join(".config/opencode-mom/mom-http.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        let body = serde_json::json!({ "port": port, "allowLan": false });
        io::Write::write_all(&mut file, serde_json::to_vec(&body).unwrap().as_slice()).unwrap();
    }

    fn spawn_pty(home: &Path, args: &[&str]) -> (Child, MasterFd) {
        let master = unsafe { posix_openpt(O_RDWR) };
        assert!(master >= 0, "posix_openpt: {}", io::Error::last_os_error());
        // SAFETY: master is an open PTY master fd.
        assert_eq!(unsafe { grantpt(master) }, 0, "grantpt");
        // SAFETY: master is an open PTY master fd.
        assert_eq!(unsafe { unlockpt(master) }, 0, "unlockpt");
        // SAFETY: master is an open PTY master fd; ptsname returns a static C string.
        let name = unsafe { ptsname(master) };
        assert!(!name.is_null(), "ptsname");
        // SAFETY: name is a non-null NUL-terminated string owned by libc.
        let slave_path = CString::new(unsafe { CStr::from_ptr(name) }.to_bytes()).unwrap();

        let mut command: Command = cli(home, args);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let path_for_child = slave_path.clone();
        // SAFETY: pre_exec runs in the forked child before exec. `setsid`
        // detaches into a new session, opening the slave and TIOCSCTTY makes it
        // the controlling terminal only; stdio stays on the real pipes so a
        // pairing-code leak into stdout/stderr is provable.
        unsafe {
            command.pre_exec(move || {
                // The parent keeps reading the master; the child must not hold it.
                close(master);
                if setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                let slave = open(path_for_child.as_ptr(), O_RDWR);
                if slave == -1 {
                    return Err(io::Error::last_os_error());
                }
                if ioctl(slave, TIOCSCTTY, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                // The slave is the controlling terminal only: stdio stays on
                // the real pipes so pairing-code leakage into stdout/stderr is
                // provable. Keep the slave open for the child's lifetime so
                // `/dev/tty` remains resolvable after exec.
                Ok(())
            });
        }
        let child = command.spawn().unwrap();
        (child, MasterFd(master))
    }

    fn read_until(master: c_int, needle: &[u8], timeout: Duration) -> Vec<u8> {
        let deadline = Instant::now() + timeout;
        let mut all = Vec::new();
        while Instant::now() < deadline {
            let mut pfd = PollFd {
                fd: master,
                events: POLLIN,
                revents: 0,
            };
            // SAFETY: pfd points at one initialized PollFd; 100ms timeout.
            let ready = unsafe { poll(&mut pfd, 1, 100) };
            if ready <= 0 || pfd.revents & POLLIN == 0 {
                continue;
            }
            let mut buf = [0u8; 4096];
            // SAFETY: buf is writable for `buf.len()` bytes.
            let n = unsafe { read(master, buf.as_mut_ptr().cast::<c_void>(), buf.len()) };
            if n <= 0 {
                break;
            }
            all.extend_from_slice(&buf[..n as usize]);
            if all.windows(needle.len()).any(|window| window == needle) {
                break;
            }
        }
        all
    }

    fn wait_within(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return Some(status);
            }
            if Instant::now() >= deadline {
                // SAFETY: pid is the spawned child's positive pid.
                unsafe { kill(child.id() as c_int, SIGKILL) };
                return child.wait().ok();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    const PAIRING_MARKER: &[u8] = b"Pairing code (expires in 5 minutes): ";

    fn count_pairing_codes(bytes: &[u8]) -> usize {
        bytes
            .windows(PAIRING_MARKER.len())
            .filter(|window| *window == PAIRING_MARKER)
            .count()
    }

    /// Writes bytes into the PTY master; the CLI reads them from `/dev/tty`.
    fn write_to_pty(master: c_int, bytes: &[u8]) {
        // SAFETY: buf is readable for `bytes.len()` bytes; master is an open fd.
        let n = unsafe { write(master, bytes.as_ptr().cast::<c_void>(), bytes.len()) };
        assert_eq!(n as usize, bytes.len(), "PTY write failed");
    }

    fn pairing_codes(bytes: &[u8]) -> Vec<String> {
        let mut codes = Vec::new();
        let mut rest = bytes;
        while let Some(pos) = rest
            .windows(PAIRING_MARKER.len())
            .position(|window| window == PAIRING_MARKER)
        {
            let after = &rest[pos + PAIRING_MARKER.len()..];
            let code: Vec<u8> = after
                .iter()
                .take_while(|byte| byte.is_ascii_hexdigit())
                .copied()
                .collect();
            let len = code.len();
            if len == 32 {
                codes.push(String::from_utf8(code).unwrap());
            }
            rest = &after[len..];
        }
        codes
    }

    fn extract_url(pty: &[u8]) -> String {
        let line = pty
            .split(|byte| *byte == b'\n')
            .find_map(|line| {
                let text = String::from_utf8_lossy(line);
                text.contains("\"url\"").then(|| text.trim().to_owned())
            })
            .unwrap_or_else(|| {
                panic!(
                    "no --json URL in PTY output: {}",
                    String::from_utf8_lossy(pty)
                )
            });
        // PTY line endings are CRLF; the JSON value itself is ASCII.
        let body: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(body["ok"], true);
        body["data"]["url"]
            .as_str()
            .expect("credential-free URL string")
            .to_owned()
    }

    /// Raw GET with the exact Host authority the management boundary requires.
    /// Returns true only for a 200 text/html SPA response, so a TCP accept or
    /// a 400 invalid-authority reply cannot pass as real request acceptance.
    fn get_spa_ok(port: u16) -> bool {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let request = format!(
            "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: text/html\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        let head = String::from_utf8_lossy(&answer);
        let status_ok = head.starts_with("HTTP/1.1 200 ");
        let html_ok = head.lines().any(|line| {
            line.to_ascii_lowercase()
                .starts_with("content-type: text/html")
        });
        status_ok && html_ok
    }

    /// Exchanges a pairing code for an HttpOnly session cookie over real HTTP,
    /// then reads /api/v1/groups with that cookie. Fails on any non-2xx or bad body.
    fn pair_and_read_groups(url: &str, code: &str) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap();
            let origin = url.trim_end_matches('/');
            let paired = client
                .post(format!("{origin}/api/v1/pairing"))
                .header("x-mom-pairing", "1")
                .header("origin", origin)
                .json(&serde_json::json!({ "code": code }))
                .send()
                .await
                .unwrap();
            assert_eq!(paired.status(), 200, "pairing must succeed");
            assert_eq!(paired.headers()["cache-control"], "no-store");
            let cookie_header = paired.headers()["set-cookie"]
                .to_str()
                .expect("pairing must set a session cookie")
                .to_owned();
            assert!(
                cookie_header.contains("HttpOnly"),
                "cookie must be HttpOnly"
            );
            let cookie_pair = cookie_header.split(';').next().unwrap().trim().to_owned();
            let body: serde_json::Value = paired.json().await.unwrap();
            assert_eq!(
                body["data"],
                serde_json::json!({}),
                "pairing data must be empty"
            );

            let groups = client
                .get(format!("{origin}/api/v1/groups"))
                .header("cookie", cookie_pair)
                .header("x-mom-session", "1")
                .header("origin", origin)
                .send()
                .await
                .unwrap();
            assert_eq!(
                groups.status(),
                200,
                "token must authorize management reads"
            );
            let body: serde_json::Value = groups.json().await.unwrap();
            assert_eq!(body["ok"], true);
        });
    }

    /// A stale pairing code (replaced by a newer one) must be rejected with
    /// 401, proving Enter actually rotated the single-use pairing secret.
    fn assert_pairing_rejected(url: &str, code: &str) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap();
            let origin = url.trim_end_matches('/');
            let paired = client
                .post(format!("{origin}/api/v1/pairing"))
                .header("x-mom-pairing", "1")
                .header("origin", origin)
                .json(&serde_json::json!({ "code": code }))
                .send()
                .await
                .unwrap();
            assert_eq!(
                paired.status(),
                401,
                "a replaced pairing code must no longer authorize"
            );
        });
    }

    #[test]
    fn web_with_real_pty_keeps_code_on_tty_and_pipes_clean() {
        let home = tempfile::tempdir().unwrap();
        let mcp_port = free_port();
        seed_http_port(home.path(), mcp_port);

        let (child, master) = spawn_pty(home.path(), &["--json", "web"]);
        let mut guard = ReapOnDrop(Some(child));

        // Readiness URL comes from the real stdout pipe, not the PTY.
        let stdout_fd = guard
            .0
            .as_ref()
            .unwrap()
            .stdout
            .as_ref()
            .unwrap()
            .as_raw_fd();
        let stdout_ready = read_until(stdout_fd, b"\n", Duration::from_secs(12));
        let url = extract_url(&stdout_ready);
        assert!(
            url.starts_with("http://127.0.0.1:"),
            "URL must be loopback and credential-free: {url}"
        );
        assert!(
            !url.contains('@') && !url.contains("token"),
            "URL leaked credentials"
        );
        let mgmt_port: u16 = url
            .trim_start_matches("http://127.0.0.1:")
            .trim_end_matches('/')
            .parse()
            .unwrap();

        // The pairing code is written to /dev/tty (the PTY), never stdout.
        let pty = read_until(master.0, PAIRING_MARKER, Duration::from_secs(12));
        assert_eq!(
            count_pairing_codes(&pty),
            1,
            "exactly one pairing code must appear on the controlling terminal: {}",
            String::from_utf8_lossy(&pty)
        );

        // A real request must be accepted: exact Host authority, 200 HTML SPA.
        assert!(
            get_spa_ok(mgmt_port),
            "GET / with the correct Host must return 200 text/html"
        );

        // Pair with the boot code over real HTTP, then use the token to read.
        let codes = pairing_codes(&pty);
        assert_eq!(codes.len(), 1, "boot pairing code must be exactly one");
        pair_and_read_groups(&url, &codes[0]);

        // SAFETY: pid is the spawned child's positive pid; SIGINT is valid.
        let pid = guard.0.as_ref().unwrap().id() as c_int;
        unsafe { kill(pid, SIGINT) };
        let status = wait_within(guard.0.as_mut().unwrap(), Duration::from_secs(12)).unwrap();
        assert_eq!(status.code(), Some(130), "SIGINT must yield 130");

        let child = guard.0.as_mut().unwrap();
        let mut stdout = stdout_ready;
        let mut stderr = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut stdout)
            .unwrap();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_end(&mut stderr)
            .unwrap();
        // Already reaped by wait_within above; drop disarms the RAII guard.
        drop(guard);
        assert_eq!(
            count_pairing_codes(&stdout),
            0,
            "stdout must never carry the pairing code: {}",
            String::from_utf8_lossy(&stdout)
        );
        assert_eq!(
            count_pairing_codes(&stderr),
            0,
            "stderr must never carry the pairing code: {}",
            String::from_utf8_lossy(&stderr)
        );

        assert!(
            TcpListener::bind(("127.0.0.1", mgmt_port)).is_ok(),
            "management listener must release its port"
        );
        assert!(
            TcpListener::bind(("127.0.0.1", mcp_port)).is_ok(),
            "MCP HTTP listener must release its port"
        );
        assert_untouched_config(home.path());
    }

    #[test]
    fn terminal_enter_issues_a_fresh_pairing_code_then_sigint_exits_130() {
        let home = tempfile::tempdir().unwrap();
        let mcp_port = free_port();
        seed_http_port(home.path(), mcp_port);

        let (child, master) = spawn_pty(home.path(), &["--json", "web"]);
        let mut guard = ReapOnDrop(Some(child));

        // Readiness URL comes from the single stdout line, consumed exactly
        // once; the boot code comes from the PTY (/dev/tty).
        let stdout_fd = guard
            .0
            .as_ref()
            .unwrap()
            .stdout
            .as_ref()
            .unwrap()
            .as_raw_fd();
        let stdout_ready = read_until(stdout_fd, b"\n", Duration::from_secs(12));
        assert!(
            String::from_utf8_lossy(&stdout_ready).contains("\"url\""),
            "stdout must carry the readiness URL: {}",
            String::from_utf8_lossy(&stdout_ready)
        );
        let url = extract_url(&stdout_ready);
        let mgmt_port: u16 = url
            .trim_start_matches("http://127.0.0.1:")
            .trim_end_matches('/')
            .parse()
            .unwrap();

        let boot = read_until(master.0, PAIRING_MARKER, Duration::from_secs(12));
        let boot_codes = pairing_codes(&boot);
        assert_eq!(
            boot_codes.len(),
            1,
            "boot must issue one code: {}",
            String::from_utf8_lossy(&boot)
        );

        // Enter on the controlling terminal replaces the pairing code.
        write_to_pty(master.0, b"\r");
        let replacement = read_until(master.0, PAIRING_MARKER, Duration::from_secs(12));
        let all_codes = pairing_codes(&[boot.as_slice(), replacement.as_slice()].concat());
        assert!(
            all_codes.len() >= 2,
            "Enter must issue a fresh pairing code; got {:?} in {}",
            all_codes,
            String::from_utf8_lossy(&replacement)
        );
        assert_ne!(
            all_codes[0], all_codes[1],
            "replacement code must differ from the boot code"
        );

        // The stale boot code no longer pairs; the fresh code does pair and
        // authorize a management read over real HTTP.
        assert_pairing_rejected(&url, &all_codes[0]);
        pair_and_read_groups(&url, &all_codes[1]);

        // SIGINT still exits 130 after the terminal task has been active.
        let pid = guard.0.as_ref().unwrap().id() as c_int;
        unsafe { kill(pid, SIGINT) };
        let status = wait_within(guard.0.as_mut().unwrap(), Duration::from_secs(12)).unwrap();
        assert_eq!(status.code(), Some(130), "SIGINT must yield 130");

        let child = guard.0.as_mut().unwrap();
        let mut stdout = stdout_ready;
        let mut stderr = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut stdout)
            .unwrap();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_end(&mut stderr)
            .unwrap();
        drop(guard);
        assert_eq!(count_pairing_codes(&stdout), 0, "stdout leaked the code");
        assert_eq!(count_pairing_codes(&stderr), 0, "stderr leaked the code");

        assert!(
            TcpListener::bind(("127.0.0.1", mgmt_port)).is_ok(),
            "management listener must release its port"
        );
        assert!(
            TcpListener::bind(("127.0.0.1", mcp_port)).is_ok(),
            "MCP HTTP listener must release its port"
        );
        assert_untouched_config(home.path());
    }

    fn assert_untouched_config(home: &Path) {
        let entries: Vec<_> = std::fs::read_dir(home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1, "only .config from the seeded port file");
        assert_eq!(entries[0].as_bytes(), b".config");
    }
}
