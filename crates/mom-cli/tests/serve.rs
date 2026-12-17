//! Focused CLI coverage for `web`: the command starts without a controlling
//! terminal, reports its loopback URL in `--json` mode, serves the local
//! browser session over the `x-mom-local` boundary, and exits 130 on SIGINT.
//! `--help` returns before any startup and has no side effects.
//!
//! The human (non-`--json`) mode only prints the loopback URL; it never
//! launches a browser, so both modes stay free of interactive side effects.

#[cfg(unix)]
use std::io;
use std::path::Path;
use std::process::Command;

#[cfg(unix)]
extern "C" {
    fn setsid() -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
}

#[cfg(unix)]
const SIGINT: i32 = 2;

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

/// The isolated HOME may only contain the seeded MCP HTTP port file: the
/// management listener never writes user configuration.
#[cfg(unix)]
fn assert_only_seeded_files(home: &Path) {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push(path.strip_prefix(root).unwrap().to_path_buf());
            }
        }
    }
    let mut written = Vec::new();
    walk(home, home, &mut written);
    assert_eq!(
        written,
        vec![std::path::PathBuf::from(
            ".config/opencode-mom/mom-http.json"
        )],
        "CLI wrote unexpected files into the isolated HOME"
    );
}

/// Spawn `web` without a controlling terminal and return its stdout lines.
#[cfg(unix)]
fn spawn_web(
    home: &Path,
    args: &[&str],
) -> (std::process::Child, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::sync::mpsc;

    let mut command = cli(home, args);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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
    let mut child = command.spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    (child, receiver)
}

/// The `--json` readiness line: a credential-free loopback URL.
#[cfg(unix)]
fn readiness_url(lines: &std::sync::mpsc::Receiver<String>) -> String {
    let line = lines
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("the CLI must report its readiness URL");
    let body: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(body["ok"], true, "{line}");
    body["data"]["url"]
        .as_str()
        .expect("credential-free URL string")
        .to_owned()
}

/// A real local-browser read: the `x-mom-local` marker plus the exact served
/// origin. Fails on any non-2xx or bad body.
#[cfg(unix)]
fn read_groups(url: &str) {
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
        let groups = client
            .get(format!("{origin}/api/v1/groups"))
            .header("x-mom-local", "1")
            .header("origin", origin)
            .send()
            .await
            .unwrap();
        assert_eq!(
            groups.status(),
            200,
            "the local marker must authorize management reads"
        );
        let body: serde_json::Value = groups.json().await.unwrap();
        assert_eq!(body["ok"], true);
    });
}

#[cfg(unix)]
fn seed_http_port(home: &Path, port: u16) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let path = home.join(".config/opencode-mom/mom-http.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    let body = serde_json::json!({ "port": port, "allowLan": false });
    file.write_all(&serde_json::to_vec(&body).unwrap()).unwrap();
}

#[cfg(unix)]
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[cfg(unix)]
#[test]
fn web_json_starts_without_a_controlling_terminal_and_serves_the_local_browser_session() {
    let home = tempfile::tempdir().unwrap();
    let mcp_port = free_port();
    seed_http_port(home.path(), mcp_port);

    let (mut child, lines) = spawn_web(home.path(), &["--json", "web"]);
    let url = readiness_url(&lines);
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

    read_groups(&url);

    // SAFETY: the pid belongs to the just-spawned child, owned until wait.
    unsafe { kill(child.id() as i32, SIGINT) };
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(130), "SIGINT must yield 130");

    assert!(
        std::net::TcpListener::bind(("127.0.0.1", mgmt_port)).is_ok(),
        "management listener must release its port"
    );
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", mcp_port)).is_ok(),
        "MCP HTTP listener must release its port"
    );
    assert_only_seeded_files(home.path());
}

#[cfg(unix)]
#[test]
fn web_json_honors_an_explicit_port() {
    let home = tempfile::tempdir().unwrap();
    let mcp_port = free_port();
    seed_http_port(home.path(), mcp_port);
    let port = free_port();

    let (mut child, lines) =
        spawn_web(home.path(), &["--json", "web", "--port", &port.to_string()]);
    let url = readiness_url(&lines);
    assert_eq!(
        url,
        format!("http://127.0.0.1:{port}/"),
        "the explicit port must be the served port"
    );

    read_groups(&url);

    // SAFETY: the pid belongs to the just-spawned child, owned until wait.
    unsafe { kill(child.id() as i32, SIGINT) };
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(130), "SIGINT must yield 130");
    assert_only_seeded_files(home.path());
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
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "help must not touch the isolated HOME"
    );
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
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "an invalid command must not touch the isolated HOME"
    );
}

#[cfg(unix)]
mod pty {
    use std::ffi::{CStr, CString};
    use std::io::{self, Read, Write};
    use std::net::TcpListener;
    use std::os::raw::{c_char, c_int, c_ulong, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use serde_json::Value;

    use super::{cli, read_groups, seed_http_port, SIGINT};

    const O_RDWR: c_int = 0x2;
    const SIGKILL: c_int = 9;
    const POLLIN: i16 = 0x0001;
    const PAIRING_MARKER: &[u8] = b"Pairing code (expires in 5 minutes): ";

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
        // credential leak into stdout/stderr is provable.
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
                // the real pipes. Keep the slave open for the child's lifetime
                // so `/dev/tty` remains resolvable after exec.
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
    /// a rejected boundary reply cannot pass as real request acceptance.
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

    #[test]
    fn web_with_real_pty_reports_only_the_url_and_exits_130() {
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

        // The controlling terminal never receives a pairing code.
        let terminal = read_until(master.0, PAIRING_MARKER, Duration::from_millis(500));
        assert!(
            !terminal
                .windows(PAIRING_MARKER.len())
                .any(|window| window == PAIRING_MARKER),
            "the terminal must never carry a pairing code: {}",
            String::from_utf8_lossy(&terminal)
        );

        // A real request must be accepted: exact Host authority, 200 HTML SPA.
        assert!(
            get_spa_ok(mgmt_port),
            "GET / with the correct Host must return 200 text/html"
        );
        read_groups(&url);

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
            stdout
                .windows(PAIRING_MARKER.len())
                .filter(|window| *window == PAIRING_MARKER)
                .count(),
            0,
            "stdout must never carry a pairing code: {}",
            String::from_utf8_lossy(&stdout)
        );
        assert_eq!(
            stderr
                .windows(PAIRING_MARKER.len())
                .filter(|window| *window == PAIRING_MARKER)
                .count(),
            0,
            "stderr must never carry a pairing code: {}",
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

    fn assert_untouched_config(home: &Path) {
        let entries: Vec<_> = std::fs::read_dir(home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1, "only .config from the seeded port file");
        assert_eq!(entries[0].as_bytes(), b".config");
    }
}
