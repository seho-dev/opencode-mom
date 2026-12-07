//! Real CLI `web` shutdown coverage under an isolated HOME.
//!
//! The publication barrier lives in `mom-core::models::save_config` behind the
//! `publication-test` Cargo feature and is reachable through the real
//! `PUT /api/v1/preferences` HTTP mutation. `mom-cli` forwards that feature as
//! an opt-in (release builds must not enable it), so the default binary cannot
//! hold the barrier.
//!
//! The barrier test is gated with `#[cfg(feature = "publication-test")]`: it is
//! compiled and run only under `--features publication-test`. There is no
//! runtime binary scan and no auto-skip. No core-only simulation is used.
//! Run with `--test-threads=1` because `pre_exec` runs async-signal-unsafe libc
//! calls (posix_openpt/grantpt/unlockpt/ptsname/ioctl/setsid) after fork in a
//! multi-threaded test harness.

#[cfg(unix)]
mod pty {
    use std::ffi::{CStr, CString};
    use std::io::{self, BufRead, Read, Write};
    use std::net::TcpListener;
    use std::os::raw::{c_char, c_int, c_ulong, c_void};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use serde_json::Value;

    const O_RDWR: c_int = 0x2;
    const SIGINT: c_int = 2;
    const SIGTERM: c_int = 15;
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

    struct Process(Child, Vec<JoinHandle<()>>);
    impl Drop for Process {
        fn drop(&mut self) {
            // Close stdin first so a child waiting on /dev/tty input sees EOF.
            drop(self.0.stdin.take());
            let pid = self.0.id() as c_int;
            if self.0.try_wait().ok().flatten().is_none() {
                // SAFETY: `setsid` in pre_exec made the child a process-group
                // leader; the negative pid targets that group so no descendant
                // is orphaned. SIGKILL cannot be ignored.
                unsafe { kill(-pid, SIGKILL) };
                let _ = self.0.wait();
            }
            // A blocking pipe read has no std join timeout. The test has already
            // consumed the log it needs; detach readers instead of joining so
            // teardown can never hang. They exit on EOF when the child dies.
            self.1.clear();
        }
    }

    type LineLog = Arc<Mutex<Vec<String>>>;

    fn bin_path() -> PathBuf {
        std::env::var_os("MOM_CLI_TEST_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_opencode-mom-cli")))
    }

    fn cli(home: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(bin_path());
        command
            .args(args)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env_remove("OPENCODE_CONFIG")
            .env_remove("OPENCODE_CONFIG_DIR")
            .env_remove("OPENCODE_BIN")
            .env_remove("XDG_STATE_HOME")
            .env_remove("MOM_PUBLICATION_TEST_STAGE");
        command
    }

    fn read_lines(
        stream: impl Read + Send + 'static,
        log: LineLog,
    ) -> (Receiver<String>, JoinHandle<()>) {
        let (sender, receiver) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in io::BufReader::new(stream).lines().map_while(Result::ok) {
                log.lock().unwrap().push(line.clone());
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        (receiver, reader)
    }

    fn until_line(receiver: &Receiver<String>, expected: &str, timeout: Duration) -> String {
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

    fn free_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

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
        Write::write_all(&mut file, serde_json::to_vec(&body).unwrap().as_slice()).unwrap();
    }

    struct Serve {
        process: Process,
        master: MasterFd,
        stdout: Receiver<String>,
        // Only the feature-gated barrier test consumes stderr directly; keep
        // the receiver alive in every lane so its reader thread can log lines.
        #[allow(dead_code)]
        stderr: Receiver<String>,
        log: LineLog,
    }

    fn spawn(home: &Path, stage: Option<&str>, peer: Option<&Path>) -> Serve {
        let mut command = cli(home, &["--json", "web"]);
        if let Some(stage) = stage {
            command.env("MOM_PUBLICATION_TEST_STAGE", stage);
        }
        if let Some(peer) = peer {
            command.env("MOM_PUBLICATION_TEST_PEER", peer);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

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

        let path_for_child = slave_path.clone();
        // SAFETY: pre_exec runs in the forked child before exec. `setsid`
        // detaches into a new session; opening the slave and TIOCSCTTY makes it
        // the controlling terminal only, while stdio stays on the real pipes.
        unsafe {
            command.pre_exec(move || {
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
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let (stdout, reader) = read_lines(child.stdout.take().unwrap(), log.clone());
        let mut process = Process(child, vec![reader]);
        let (stderr, reader) = read_lines(process.0.stderr.take().unwrap(), log.clone());
        process.1.push(reader);
        Serve {
            process,
            master: MasterFd(master),
            stdout,
            stderr,
            log,
        }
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

    fn extract_url(line: &str) -> String {
        let body: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(body["ok"], true);
        body["data"]["url"]
            .as_str()
            .expect("credential-free URL string")
            .to_owned()
    }

    fn pairing_code(master: c_int) -> String {
        let pty = read_until(master, PAIRING_MARKER, Duration::from_secs(12));
        let rest = pty
            .windows(PAIRING_MARKER.len())
            .position(|window| window == PAIRING_MARKER)
            .map(|pos| &pty[pos + PAIRING_MARKER.len()..])
            .unwrap_or_else(|| {
                panic!(
                    "no pairing code on /dev/tty: {}",
                    String::from_utf8_lossy(&pty)
                )
            });
        let code: Vec<u8> = rest
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit())
            .copied()
            .collect();
        assert_eq!(code.len(), 32, "pairing code must be 32 hex chars");
        String::from_utf8(code).unwrap()
    }

    fn readiness(stdout: &Receiver<String>) -> (String, u16) {
        let line = until_line(stdout, "\"url\"", Duration::from_secs(12));
        let url = extract_url(&line);
        let port: u16 = url
            .trim_start_matches("http://127.0.0.1:")
            .trim_end_matches('/')
            .parse()
            .unwrap();
        (url, port)
    }

    fn pairing_marker_count(text: &str) -> usize {
        text.matches("Pairing code (expires in 5 minutes): ")
            .count()
    }

    fn wait_within(child: &mut Child, timeout: Duration) -> std::process::ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            if Instant::now() >= deadline {
                // SAFETY: the child is a process-group leader; kill the whole
                // group so no descendant survives holding a port or the PTY.
                unsafe { kill(-(child.id() as c_int), SIGKILL) };
                return child.wait().unwrap();
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn sigint_closes_cleanly_and_releases_ports() {
        let home = tempfile::tempdir().unwrap();
        let mcp_port = free_port();
        seed_http_port(home.path(), mcp_port);
        let mut serve = spawn(home.path(), None, None);
        let (_, port) = readiness(&serve.stdout);
        // Drain /dev/tty so the pairing-code write cannot back-pressure the
        // child during shutdown.
        let _ = pairing_code(serve.master.0);

        // SAFETY: the PID belongs to the just-spawned child, owned until wait.
        assert_eq!(unsafe { kill(serve.process.0.id() as c_int, SIGINT) }, 0);
        let status = wait_within(&mut serve.process.0, Duration::from_secs(15));
        assert_eq!(status.code(), Some(130), "clean SIGINT must exit 130");

        let report = serve.log.lock().unwrap().join("\n");
        assert_eq!(
            pairing_marker_count(&report),
            0,
            "pairing code must never reach stdout/stderr: {report}"
        );
        assert!(
            TcpListener::bind(("127.0.0.1", port)).is_ok(),
            "management port must be released"
        );
        assert!(
            TcpListener::bind(("127.0.0.1", mcp_port)).is_ok(),
            "MCP HTTP port must be released"
        );
    }

    #[test]
    fn sigterm_closes_cleanly_and_releases_ports() {
        let home = tempfile::tempdir().unwrap();
        let mcp_port = free_port();
        seed_http_port(home.path(), mcp_port);
        let mut serve = spawn(home.path(), None, None);
        let (_, port) = readiness(&serve.stdout);
        let _ = pairing_code(serve.master.0);

        // SAFETY: the PID belongs to the just-spawned child, owned until wait.
        assert_eq!(unsafe { kill(serve.process.0.id() as c_int, SIGTERM) }, 0);
        let status = wait_within(&mut serve.process.0, Duration::from_secs(15));
        assert_eq!(status.code(), Some(0), "clean SIGTERM must exit 0");

        let report = serve.log.lock().unwrap().join("\n");
        assert_eq!(
            pairing_marker_count(&report),
            0,
            "pairing code must never reach stdout/stderr: {report}"
        );
        assert!(
            TcpListener::bind(("127.0.0.1", port)).is_ok(),
            "management port must be released"
        );
        assert!(
            TcpListener::bind(("127.0.0.1", mcp_port)).is_ok(),
            "MCP HTTP port must be released"
        );
    }

    #[cfg(feature = "publication-test")]
    mod peer {
        use super::*;

        /// Parsed `ps -o stat=` state. Any `ps` launch/parse failure is an
        /// error and never collapsed into `Gone` (which would be a false
        /// positive). `Zombie` is decided by the first state character so a
        /// modifier such as `Z+` is still a zombie, not a wait-loop timeout.
        #[derive(Debug)]
        enum PidState {
            Gone,
            Alive(String),
            Zombie,
        }

        /// Read-only PID observation; never signals the PID, so a recycled PID
        /// cannot be harmed. `Err` means the probe itself failed.
        fn query_pid_state(pid: u32) -> Result<PidState, String> {
            let output = Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .map_err(|error| format!("failed to run ps: {error}"))?;
            let stdout = String::from_utf8(output.stdout)
                .map_err(|error| format!("ps stdout not UTF-8: {error}"))?;
            let stderr = String::from_utf8_lossy(&output.stderr);
            let state = stdout.trim();
            let code = output.status.code();
            if code == Some(1) {
                // Darwin/Linux: ps exits 1 with both streams empty when the
                // PID does not exist. Any output alongside status 1 is an
                // error (e.g. "no such process" text) and must not be Gone.
                if state.is_empty() && stderr.is_empty() {
                    return Ok(PidState::Gone);
                }
                return Err(format!(
                    "ps exited 1 for pid {pid} with stdout {state:?}, stderr {stderr:?}"
                ));
            }
            if code != Some(0) {
                return Err(format!("ps exited {code:?} for pid {pid}: {stderr}"));
            }
            if state.is_empty() {
                return Err(format!("ps succeeded for pid {pid} but printed no state"));
            }
            if state.split_whitespace().count() != 1 {
                return Err(format!("unexpected ps output {state:?} for pid {pid}"));
            }
            let first = state.chars().next().expect("non-empty state");
            if !matches!(
                first,
                'R' | 'S' | 'D' | 'T' | 't' | 'Z' | 'X' | 'I' | 'W' | 'L'
            ) {
                return Err(format!("unrecognized ps state {state:?} for pid {pid}"));
            }
            if first == 'Z' {
                Ok(PidState::Zombie)
            } else {
                Ok(PidState::Alive(state.to_owned()))
            }
        }

        /// Wait until the PID is gone or a zombie (state starting with `Z`).
        /// Returns the final observation with its evidence boundary intact.
        fn wait_peer_exit(pid: u32, label: &str) -> PidState {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                let state = query_pid_state(pid)
                    .unwrap_or_else(|error| panic!("{label} pid {pid}: {error}"));
                match state {
                    PidState::Gone | PidState::Zombie => return state,
                    PidState::Alive(ref text) => {
                        assert!(
                            Instant::now() < deadline,
                            "{label} pid {pid} still running: {text}"
                        );
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }

        /// Abnormal-path cleanup for the owned peer. The peer runs in a
        /// *different* process group from the CLI, so `Process::Drop`'s group
        /// kill cannot stop it. The guard exclusively borrows the CLI `Child`
        /// for its whole life: while `armed`, that child is unreaped, so its
        /// PID cannot be recycled and is always safe to signal. Reaping happens
        /// inside `terminate_and_wait`/`Drop` and disarms in the same method,
        /// eliminating the gap between an external `wait()` and `disarm()`.
        /// Peer PIDs are never signalled.
        struct PeerGuard<'a> {
            child: &'a mut Child,
            armed: bool,
        }

        impl<'a> PeerGuard<'a> {
            fn new(child: &'a mut Child) -> Self {
                Self { child, armed: true }
            }

            /// SIGTERM the still-owned CLI so its owner path retires the peer
            /// group, then bounded-wait. Reap and disarm atomically here, before
            /// returning to the caller, so no later signal can hit a reused PID.
            fn terminate_and_wait(&mut self, timeout: Duration) -> std::process::ExitStatus {
                // SAFETY: `armed` + the exclusive `&mut Child` guarantee this
                // PID is unreaped and owned. SIGTERM drives the CLI's orderly
                // owner cleanup; it never targets peer PIDs.
                assert_eq!(unsafe { kill(self.child.id() as c_int, SIGTERM) }, 0);
                self.bounded_wait(timeout)
            }

            fn bounded_wait(&mut self, timeout: Duration) -> std::process::ExitStatus {
                let deadline = Instant::now() + timeout;
                loop {
                    match self.child.try_wait() {
                        Ok(Some(status)) => {
                            // Reaped: disarm in the same step so no later
                            // signal can reach this now-reusable PID.
                            self.armed = false;
                            return status;
                        }
                        Ok(None) => {}
                        Err(_) => {
                            // Never panic while armed; keep polling to deadline.
                        }
                    }
                    if Instant::now() >= deadline {
                        // SAFETY: the CLI is a process-group leader; kill the
                        // whole group so no descendant holds a port. The peer
                        // is in a different group and is bounded by `sleep 30`.
                        unsafe { kill(-(self.child.id() as c_int), SIGKILL) };
                        self.armed = false;
                        return self.child.wait().expect("wait after SIGKILL");
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }

        impl Drop for PeerGuard<'_> {
            fn drop(&mut self) {
                if !self.armed {
                    return;
                }
                // Abnormal path: the exclusive `&mut Child` proves the CLI is
                // still unreaped, hence its PID is not recycled. Ask its owner
                // path to retire the peer group, bounded-wait, then disarm.
                // Best-effort only — never panic during unwinding.
                // SAFETY: unreaped/owned as above; signal never targets peers.
                unsafe { kill(self.child.id() as c_int, SIGTERM) };
                let deadline = Instant::now() + Duration::from_secs(12);
                loop {
                    match self.child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        _ => {
                            // SAFETY: group leader; force-kill after grace.
                            unsafe { kill(-(self.child.id() as c_int), SIGKILL) };
                            let _ = self.child.wait();
                            break;
                        }
                    }
                }
                self.armed = false;
            }
        }

        #[test]
        fn sigterm_owned_peer_processes_terminate_and_ports_release() {
            let home = tempfile::tempdir().unwrap();
            let mcp_port = free_port();
            seed_http_port(home.path(), mcp_port);

            // The CLI feature seam spawns `/bin/sh <script>` as an owned
            // process-group leader. It records its own PID and a `sleep`
            // grandchild PID, then waits. Sleep is bounded so a production
            // cleanup failure self-heals instead of leaking past the test.
            let script = home.path().join("peer.sh");
            let child_pid = home.path().join("peer.pid");
            let grandchild_pid = home.path().join("grandchild.pid");
            std::fs::write(
                &script,
                format!(
                    "echo $$ > '{}'; sleep 30 & echo $! > '{}'; wait\n",
                    child_pid.display(),
                    grandchild_pid.display()
                ),
            )
            .unwrap();

            let mut serve = spawn(home.path(), None, Some(&script));
            // Abnormal-path cleanup: the peer runs in a different process group
            // from the CLI, so `Process::Drop`'s group kill cannot stop it.
            // Acquire the guard immediately after spawn so it covers readiness,
            // pairing and PID setup too. Declared after `serve`, it drops first
            // (before `Process::Drop`), and its exclusive borrow of `process.0`
            // ends at terminate_and_wait. It never signals peer PIDs.
            let mut guard = PeerGuard::new(&mut serve.process.0);
            let (_, port) = readiness(&serve.stdout);
            let _ = pairing_code(serve.master.0);

            // Both owned PIDs must exist and be alive before signalling. The
            // peer spawns during runtime start (before readiness), so this is
            // normally instant; 15s absorbs cold-build/load stalls but stays
            // bounded.
            let deadline = Instant::now() + Duration::from_secs(15);
            while !(child_pid.exists() && grandchild_pid.exists()) {
                if Instant::now() >= deadline {
                    let dirs = std::fs::read_dir(home.path())
                        .map(|entries| {
                            entries
                                .filter_map(Result::ok)
                                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join(",")
                        })
                        .unwrap_or_else(|error| format!("<read_dir: {error}>"));
                    panic!(
                        "owned peer did not start: files=[{dirs}] child_exists={} gc_exists={}",
                        child_pid.exists(),
                        grandchild_pid.exists()
                    );
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let read_pid = |path: &Path| -> u32 {
                std::fs::read_to_string(path)
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap()
            };
            let peer = read_pid(&child_pid);
            let grandchild = read_pid(&grandchild_pid);
            for (pid, label) in [(peer, "owned child"), (grandchild, "grandchild")] {
                // SAFETY: PIDs were written by the just-started, owned test
                // peer; signal 0 only probes existence, never modifies them.
                assert_eq!(
                    unsafe { kill(pid as c_int, 0) },
                    0,
                    "{label} {pid} not alive"
                );
            }

            // The peer sleeps and never reads stdin, so the graceful EOF
            // window cannot retire it: proxy shutdown exceeds the 8s reporting
            // deadline (shutdown_incomplete), then join_cleanup group-kills and
            // reaps. A normal exit is therefore 1, not 0.
            // Use the guard held since spawn: SIGTERM + bounded wait, disarming
            // in the same call, so no stale PID can be signalled.
            let status = guard.terminate_and_wait(Duration::from_secs(25));
            assert!(
                status.code().is_some(),
                "CLI must exit on its own, not via the watchdog SIGKILL fallback"
            );
            assert_eq!(
                status.code(),
                Some(1),
                "past-deadline owned-peer shutdown exits 1"
            );
            assert!(
                serve
                    .log
                    .lock()
                    .unwrap()
                    .join("\n")
                    .contains("shutdown_incomplete"),
                "past-deadline shutdown must report shutdown_incomplete"
            );

            // Evidence boundary: `Gone` proves only that no PID with that
            // number exists after CLI exit. It is consistent with the CLI
            // having waited/reaped the direct child, but init (PID 1) could
            // also have reaped it after the CLI exited. The owned-process
            // source and the CLI's orderly shutdown are what attribute the
            // termination to the CLI; `Gone` alone cannot prove wait/reap.
            // A `Zombie` here would be a stronger sign of an *unreaped* child.
            let peer_state = wait_peer_exit(peer, "owned child");
            assert!(
                matches!(peer_state, PidState::Gone),
                "direct owned child must be gone (not zombie) after CLI exit: {peer_state:?}"
            );
            let grandchild_state = wait_peer_exit(grandchild, "grandchild");
            assert!(
                matches!(grandchild_state, PidState::Gone | PidState::Zombie),
                "grandchild must exit: {grandchild_state:?}"
            );

            assert!(
                TcpListener::bind(("127.0.0.1", port)).is_ok(),
                "management port must be released"
            );
            assert!(
                TcpListener::bind(("127.0.0.1", mcp_port)).is_ok(),
                "MCP HTTP port must be released"
            );
            let report = serve.log.lock().unwrap().join("\n");
            assert_eq!(
                pairing_marker_count(&report),
                0,
                "pairing code must never reach stdout/stderr: {report}"
            );
        }
    }

    #[cfg(feature = "publication-test")]
    mod barrier {
        use std::time::Duration;

        use reqwest::StatusCode;
        use serde_json::Value;

        use super::*;

        /// Sends a real authenticated preference mutation on its own thread so the
        /// test can drive shutdown while the handler is parked at the barrier.
        /// Completion is observed through `Receiver::try_recv` without unstable
        /// `JoinHandle::is_finished`.
        fn spawn_preferences_put(
            url: &str,
            cookie: String,
        ) -> (JoinHandle<()>, Receiver<(StatusCode, Value)>) {
            let url = url.trim_end_matches('/').to_owned();
            let (sender, receiver) = mpsc::channel();
            let handle = std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let result = runtime.block_on(async {
                    let client = reqwest::Client::builder()
                        .no_proxy()
                        .timeout(Duration::from_secs(45))
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .unwrap();
                    let response = client
                        .put(format!("{url}/api/v1/preferences"))
                        .header("cookie", &cookie)
                        .header("x-mom-session", "1")
                        .header("origin", url.as_str())
                        .json(&serde_json::json!({
                            "theme": "dark",
                            "locale": "zh",
                            "defaultPlugin": "native"
                        }))
                        .send()
                        .await
                        .unwrap();
                    let status = response.status();
                    let body: Value = response.json().await.unwrap();
                    (status, body)
                });
                let _ = sender.send(result);
            });
            (handle, receiver)
        }

        /// A fresh authenticated mutation after shutdown began must not be served:
        /// a non-200 reply, a dropped connection, or a timeout all qualify.
        fn mutation_not_served(url: &str, cookie: &str) -> bool {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(2))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .unwrap();
                let origin = url.trim_end_matches('/');
                let request = client
                    .put(format!("{origin}/api/v1/preferences"))
                    .header("cookie", cookie)
                    .header("x-mom-session", "1")
                    .header("origin", origin)
                    .json(&serde_json::json!({
                        "theme": "light",
                        "locale": "en",
                        "defaultPlugin": "native"
                    }))
                    .send()
                    .await;
                match request {
                    Ok(response) => response.status() != StatusCode::OK,
                    Err(_) => true,
                }
            })
        }

        fn config_locale(home: &Path) -> Option<String> {
            let bytes = std::fs::read(home.join(".config/opencode-mom/config.json")).ok()?;
            let data: Value = serde_json::from_slice(&bytes).ok()?;
            data["state"]["preferences"]["locale"]
                .as_str()
                .map(str::to_owned)
        }

        /// Exchanges the one-time pairing code for the HttpOnly session cookie
        /// pair. `web` pairing never returns a bearer token in the body.
        fn pair(url: &str, code: &str) -> String {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(20))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .unwrap();
                let origin = url.trim_end_matches('/');
                let response = client
                    .post(format!("{origin}/api/v1/pairing"))
                    .header("x-mom-pairing", "1")
                    .header("origin", origin)
                    .json(&serde_json::json!({ "code": code }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), 200, "pairing must succeed");
                let header = response.headers()["set-cookie"]
                    .to_str()
                    .expect("pairing must set a session cookie")
                    .to_owned();
                assert!(header.contains("HttpOnly"), "cookie must be HttpOnly");
                let body: Value = response.json().await.unwrap();
                assert_eq!(body["data"], serde_json::json!({}), "body carries no token");
                header.split(';').next().unwrap().trim().to_owned()
            })
        }

        /// Drives one real authenticated mutation into a named barrier, signals
        /// the process, verifies admission closure and join past the 8s
        /// deadline, releases the barrier, then checks outcome/config/ports.
        /// `at_marker` is the config locale expected when the marker prints:
        /// `None` for `pre` (rename not done), `Some("zh")` for `post` (renamed).
        /// `repeat` are extra signals sent while parked to prove no early exit.
        fn drive_barrier(
            stage: &str,
            first_signal: c_int,
            label: &str,
            at_marker: Option<&str>,
            repeat: &[c_int],
        ) {
            let home = tempfile::tempdir().unwrap();
            let mcp_port = free_port();
            seed_http_port(home.path(), mcp_port);
            let mut serve = spawn(home.path(), Some(stage), None);
            let (url, port) = readiness(&serve.stdout);

            let code = pairing_code(serve.master.0);
            let cookie = pair(&url, &code);

            // Park a real mutation at the barrier.
            let (worker, completed) = spawn_preferences_put(&url, cookie.clone());
            until_line(
                &serve.stdout,
                &format!("MOM_PUBLICATION_TEST_{stage}"),
                Duration::from_secs(15),
            );
            assert_eq!(
                config_locale(home.path()).as_deref(),
                at_marker,
                "{stage}/{label}: config state at barrier marker"
            );
            assert!(
                completed.try_recv().is_err(),
                "{stage}/{label}: parked mutation must not complete before release"
            );

            // Signal while the accepted mutation is parked. Shutdown closes
            // admission then joins accepted work, so the process stays alive.
            // SAFETY: the PID belongs to the just-spawned child, owned until wait.
            assert_eq!(
                unsafe { kill(serve.process.0.id() as c_int, first_signal) },
                0
            );
            until_line(
                &serve.stderr,
                "shutdown_incomplete",
                Duration::from_secs(12),
            );
            assert!(
                serve.process.0.try_wait().unwrap().is_none(),
                "{stage}/{label}: process must still join accepted work past the 8s deadline"
            );

            // Repeated signals must not force an early exit: tokio registered
            // handlers replace the default disposition, and the select! has
            // already consumed the first signal.
            for signal in repeat {
                // SAFETY: the PID belongs to the just-spawned child.
                assert_eq!(unsafe { kill(serve.process.0.id() as c_int, *signal) }, 0);
            }
            if !repeat.is_empty() {
                std::thread::sleep(Duration::from_millis(400));
                assert!(
                    serve.process.0.try_wait().unwrap().is_none(),
                    "{stage}/{label}: repeated signals must not exit before barrier release"
                );
            }
            assert!(
                mutation_not_served(&url, &cookie),
                "{stage}/{label}: no fresh mutation may be served after shutdown began"
            );

            // Release the barrier through the child's stdin pipe.
            writeln!(serve.process.0.stdin.as_mut().unwrap(), "release").unwrap();
            let (status, body) = completed
                .recv_timeout(Duration::from_secs(15))
                .expect("released mutation must complete");
            worker.join().unwrap();
            assert_eq!(
                status, 200,
                "{stage}/{label}: released mutation must be applied"
            );
            assert_eq!(body["ok"], true);
            assert_eq!(
                body["outcome"]["disposition"], "applied",
                "{stage}/{label}: disposition must be truthful"
            );

            // Incomplete shutdown forces exit 1; the mutation is Applied, so
            // no partial/unknown disposition (exit 7) is involved.
            let exit = wait_within(&mut serve.process.0, Duration::from_secs(15));
            assert_eq!(
                exit.code(),
                Some(1),
                "{stage}/{label}: past-deadline shutdown must exit 1"
            );
            assert_eq!(
                config_locale(home.path()).as_deref(),
                Some("zh"),
                "{stage}/{label}: final config must contain the published preference"
            );
            assert!(
                TcpListener::bind(("127.0.0.1", port)).is_ok(),
                "{stage}/{label}: management port must be released after join"
            );
            assert!(
                TcpListener::bind(("127.0.0.1", mcp_port)).is_ok(),
                "{stage}/{label}: MCP HTTP port must be released after join"
            );
            assert!(
                mutation_not_served(&url, &cookie),
                "{stage}/{label}: admission must stay closed after exit"
            );

            let report = serve.log.lock().unwrap().join("\n");
            assert_eq!(
                pairing_marker_count(&report),
                0,
                "{stage}/{label}: pairing code must never reach stdout/stderr: {report}"
            );
        }

        #[test]
        fn publication_barrier_past_soft_deadline_joins_on_signal() {
            drive_barrier("pre", SIGINT, "SIGINT", None, &[]);
            drive_barrier("pre", SIGTERM, "SIGTERM", None, &[]);
        }

        #[test]
        fn post_publication_barrier_preserves_committed_config_on_shutdown() {
            // At the `post` marker `fs::rename` already committed locale=zh.
            // SIGTERM closes admission and the soft deadline elapses, but the
            // process joins the parked permit; release must report Applied,
            // never a rollback of the already-published config.
            drive_barrier("post", SIGTERM, "SIGTERM", Some("zh"), &[]);
        }

        #[test]
        fn repeated_signals_do_not_exit_before_barrier_release() {
            // Park at `pre`, then repeat SIGINT/SIGTERM while shutdown is
            // joining; the process must not exit until the barrier is released.
            drive_barrier("pre", SIGTERM, "repeat", None, &[SIGTERM, SIGINT, SIGTERM]);
        }
    }
}
