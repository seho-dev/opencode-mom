#!/usr/bin/env python3
"""Isolated Playwright acceptance harness for the real opencode-mom-cli.

No production file, repository build/, or shared Cargo target cache is touched. A
throwaway HOME/XDG/cwd is created, an MCP HTTP port is seeded, and the already
built CLI is launched with a private controlling PTY. The readiness URL comes
from the stdout pipe; the one-time pairing code comes only from /dev/tty. Both
are forwarded to the Node spec over a pipe on stdin -- never argv, env files,
logs, or the command line.

All CLI stdout/stderr and Node output are drained to completion (through CLI
termination) before any output is emitted. The captured pairing code is scanned
across every captured stream; a hit fails the run with a fixed message and no
secret is printed. Cleanup is bounded and runs in finally: SIGINT to the CLI,
wait, SIGKILL of its process group on timeout, Node/Chrome descendant evidence,
port rebind checks that FAIL the run, and temp removal that FAILS on error.

Usage:
    python3 scripts/browser-harness.py [--cli PATH] [--spec PATH] [--timeout N]

Defaults: CLI from $MOM_CLI_BIN or target/{debug,release}/opencode-mom-cli;
spec at scripts/browser.spec.mjs; timeout 150s. Override the Chrome/Chromium
binary with $PLAYWRIGHT_CHROMIUM_EXECUTABLE.
"""

import argparse
import errno
import fcntl
import json
import os
import pty
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import termios
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PAIRING_MARKER = b"Pairing code (expires in 5 minutes): "
CODE_RE = re.compile(rb"Pairing code \(expires in 5 minutes\): ([0-9a-fA-F]{32})")


def log(message):
    print(f"[browser-harness] {message}", flush=True)


def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def allocate_distinct_ports(count=2):
    ports = set()
    for _ in range(20):
        ports.add(free_port())
        if len(ports) >= count:
            break
    if len(ports) < count:
        raise RuntimeError("could not allocate distinct loopback ports")
    return sorted(ports)


def port_free(port):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        try:
            sock.bind(("127.0.0.1", port))
            return True
        except OSError:
            return False


def resolve_cli(explicit):
    if explicit:
        return os.path.abspath(explicit)
    env = os.environ.get("MOM_CLI_BIN")
    if env:
        return os.path.abspath(env)
    for candidate in (
        os.path.join(ROOT, "target", "debug", "opencode-mom-cli"),
        os.path.join(ROOT, "target", "release", "opencode-mom-cli"),
    ):
        if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
            return candidate
    raise SystemExit("no CLI binary; build it or set MOM_CLI_BIN")


def seed_http_port(home, port):
    path = os.path.join(home, ".config", "opencode-mom", "mom-http.json")
    os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as handle:
        json.dump({"port": port, "allowLan": False}, handle)


def _child_setup(slave):
    """Runs in the forked child before exec. Slave becomes /dev/tty only; stdio
    stays on the parent's pipes so the readiness URL is readable and any code
    leak into stdout/stderr is provable."""
    os.setsid()
    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)


class Drainer:
    """Drains a pipe into a byte sink; bounded join reports whether it stopped."""

    def __init__(self, stream, sink):
        self.stream = stream
        self.sink = sink
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def _run(self):
        fd = self.stream.fileno()
        try:
            while True:
                chunk = os.read(fd, 4096)
                if not chunk:
                    break
                self.sink.extend(chunk)
        except OSError:
            pass

    def stop(self, timeout, label, errors):
        self.thread.join(timeout)
        if self.thread.is_alive():
            errors.append(f"{label} drainer did not stop")


def process_rows():
    args = ["ps", "-eo", "pid=,pgid=,ppid="] if sys.platform != "darwin" else ["ps", "-axo", "pid=,pgid=,ppid="]
    result = subprocess.run(args, capture_output=True, text=True, timeout=5, check=True)
    rows = []
    for line in result.stdout.splitlines():
        parts = line.split()
        if len(parts) >= 3:
            try:
                rows.append((int(parts[0]), int(parts[1]), int(parts[2])))
            except ValueError:
                pass
    return rows


def group_members(pgid):
    """PIDs currently in process group pgid (node is its leader)."""
    return {pid for pid, group, _ in process_rows() if group == pgid}


def child_pids(ppid, rows):
    return {pid for pid, _, parent in rows if parent == ppid}


def code_leaked(code, captured):
    """Scan helper: a complete captured code must never appear in any stream."""
    return isinstance(code, str) and code.encode("ascii") in captured


class GroupMonitor:
    """Samples node's process group and PPID descendants while node lives. Never signals."""

    def __init__(self, pgid):
        self.pgid = pgid
        self.observed = set()  # descendants, excluding the node leader
        self.error = False
        self._stop = threading.Event()
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def _run(self):
        while not self._stop.is_set():
            try:
                rows = process_rows()
                frontier = {self.pgid}
                while frontier:
                    nxt = set()
                    for parent in frontier:
                        nxt |= child_pids(parent, rows)
                        nxt |= {p for p, group, _ in rows if group == parent and p != parent}
                    nxt -= self.observed
                    nxt.discard(self.pgid)
                    if not nxt:
                        break
                    self.observed |= nxt
                    frontier = nxt
            except Exception:
                self.error = True
            self._stop.wait(0.2)

    def stop(self, timeout, errors):
        self._stop.set()
        self.thread.join(timeout)
        if self.thread.is_alive():
            errors.append("process-group monitor did not stop")
        if self.error:
            errors.append("process-group observation failed")


class CliProcess:
    """Owns the CLI child and its PTY master; idempotent bounded teardown.

    The CLI is its own process-group leader (setsid in _child_setup), so only
    this harness's pgid is ever signaled -- never unrelated processes.
    """

    def __init__(self, master, proc, pgid, errors):
        self.master = master
        self.proc = proc
        self.pgid = pgid
        self.errors = errors
        self.closed = False
        self.exit_code = None
        self.stdout = bytearray()  # full stdout: every byte read + drained, scanned after cleanup
        self.stderr = bytearray()
        self._stderr_drainer = Drainer(proc.stderr, self.stderr)

    def start_stdout_drain(self, seed):
        self.stdout.extend(seed)
        self._stdout_drainer = Drainer(self.proc.stdout, self.stdout)

    def read_full_code(self, deadline):
        """Accumulate PTY bytes until the complete 32-hex pairing code is present.
        Never returns on the marker alone; a truncated code is not a code."""
        buf = bytearray()
        while time.monotonic() < deadline:
            ready, _, _ = select.select([self.master], [], [], 0.1)
            if ready:
                try:
                    chunk = os.read(self.master, 4096)
                except OSError as error:
                    if error.errno == errno.EIO:  # PTY slave closed
                        chunk = b""
                    else:
                        raise
                if not chunk:
                    break
                buf.extend(chunk)
            match = CODE_RE.search(buf)
            if match:
                return match.group(1).decode("ascii")
        raise RuntimeError("no complete pairing code on the controlling terminal")

    def terminate(self, timeout):
        """Graceful SIGINT -> wait -> SIGKILL if needed. Idempotent.

        Only signals when the child is still running; validates exit 130 when we
        delivered the signal. Never signals an already-reaped child. Drains both
        streams to EOF before returning so post-exit stderr/stdout is scanned.
        """
        if self.closed:
            return
        self.closed = True
        if self.proc.poll() is None:
            try:
                os.killpg(self.pgid, signal.SIGINT)
            except ProcessLookupError:
                pass
            try:
                self.proc.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                log("CLI did not exit on SIGINT; sending SIGKILL to its process group")
                try:
                    os.killpg(self.pgid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                try:
                    self.proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    log("CLI still alive after SIGKILL")
        self.exit_code = self.proc.returncode
        # Both pipes close when the whole CLI group is gone; join to EOF.
        self._stderr_drainer.stop(5, "CLI stderr", self.errors)
        if hasattr(self, "_stdout_drainer"):
            self._stdout_drainer.stop(5, "CLI stdout", self.errors)
        self._close_streams()

    def _close_streams(self):
        try:
            os.close(self.master)
        except OSError:
            pass


def reap_node(node, node_pgid, deadline, monitor, drainer, errors):
    """Wait for node to exit on its own (running its browser.close finally).
    Only if it is still alive past the budget do we signal its own live group;
    after node exit we never signal pgid (PID reuse). Chrome evidence is reported;
    unprovable cases are logged as limitations, never as verified clean."""
    killed = False
    if node is not None and node.poll() is None:
        remaining = max(1, int(deadline - time.monotonic()))
        try:
            node.wait(timeout=remaining)
        except subprocess.TimeoutExpired:
            log("node exceeded the time budget; killing its live process group")
            killed = True
            try:
                os.killpg(node_pgid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                node.wait(timeout=5)
            except subprocess.TimeoutExpired:
                errors.append("node process group still alive after SIGKILL")
    if monitor is not None:
        monitor.stop(3, errors)
    if drainer is not None:
        drainer.stop(5, "Node output", errors)

    if node is not None:
        descendants = (monitor.observed - {node_pgid}) if monitor else set()
        if killed:
            log("limitation: node was force-killed; browser.close completion not evidenced")
        else:
            try:
                live = {pid for pid, _, _ in process_rows()} & descendants
            except Exception:
                live = set(descendants)
                errors.append("post-exit descendant check failed")
            if live:
                errors.append(f"{len(live)} owned browser descendant(s) still alive after node exit")
            elif not descendants:
                log("limitation: no browser descendant observed; clean node exit is sole evidence")
            else:
                log(
                    f"browser cleanup evidence: {len(descendants)} owned process(es) observed, "
                    "0 alive after node exit"
                )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", default=None)
    parser.add_argument("--spec", default=os.path.join(ROOT, "scripts", "browser.spec.mjs"))
    parser.add_argument("--timeout", type=int, default=150)
    args = parser.parse_args()

    cli = resolve_cli(args.cli)
    spec = os.path.abspath(args.spec)
    if not os.path.isfile(spec):
        raise SystemExit(f"spec not found: {spec}")

    deadline = time.monotonic() + args.timeout
    temp = None
    cli_process = None
    node = None
    node_pgid = None
    node_output = None
    node_drainer = None
    monitor = None
    mgmt_port = None
    mcp_port = None
    cleanup_errors = []
    body_error = None
    code = None

    try:
        temp = tempfile.mkdtemp(prefix="mom-browser-harness-")
        home = os.path.join(temp, "home")
        cwd = os.path.join(temp, "cwd")
        os.makedirs(home, mode=0o700)
        os.makedirs(cwd, mode=0o700)
        mgmt_port, mcp_port = allocate_distinct_ports(2)
        seed_http_port(home, mcp_port)

        env = os.environ.copy()
        env.update(
            {
                "HOME": home,
                "USERPROFILE": home,
                "XDG_CONFIG_HOME": os.path.join(home, ".config"),
                "XDG_STATE_HOME": os.path.join(home, ".local", "state"),
                "XDG_CACHE_HOME": os.path.join(home, ".cache"),
                "TMPDIR": temp,
                "PLAYWRIGHT_BROWSERS_PATH": os.environ.get("PLAYWRIGHT_BROWSERS_PATH") or (
                    os.path.join(os.path.expanduser("~"), "Library", "Caches", "ms-playwright")
                    if sys.platform == "darwin"
                    else os.path.join(os.path.expanduser("~"), ".cache", "ms-playwright")
                ),
            }
        )
        for name in (
            "OPENCODE_CONFIG",
            "OPENCODE_CONFIG_DIR",
            "OPENCODE_BIN",
            "MOM_CLI_BIN",
        ):
            env.pop(name, None)

        master = slave = None
        master, slave = pty.openpty()
        try:
            proc = subprocess.Popen(
                [cli, "--json", "web", "--port", str(mgmt_port)],
                cwd=cwd,
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                start_new_session=False,
                preexec_fn=lambda: _child_setup(slave),
                pass_fds=(slave,),
            )
        except BaseException:
            os.close(master)
            raise
        finally:
            os.close(slave)
        cli_process = CliProcess(master, proc, proc.pid, cleanup_errors)

        # URL: readiness JSON line on stdout (never argv or environment). Seed
        # the scan sink with EVERY byte already read (first line + separator +
        # remainder) in a finally, so a parse/validation failure cannot drop
        # bytes: the post-cleanup scan always covers the full stdout stream.
        stdout_line = bytearray()
        try:
            while time.monotonic() < deadline and b"\n" not in stdout_line:
                ready, _, _ = select.select([proc.stdout], [], [], 0.1)
                if ready:
                    chunk = os.read(proc.stdout.fileno(), 4096)
                    if not chunk:
                        break
                    stdout_line.extend(chunk)
        finally:
            cli_process.start_stdout_drain(bytes(stdout_line))
        if b"\n" not in stdout_line:
            raise RuntimeError("CLI produced no readiness line in time")
        first, _, _ = bytes(stdout_line).partition(b"\n")
        ready_body = json.loads(first)
        if ready_body.get("ok") is not True or not str(
            ready_body.get("data", {}).get("url", "")
        ).startswith("http://127.0.0.1:"):
            raise RuntimeError("CLI readiness payload is not an expected loopback URL")
        url = ready_body["data"]["url"]
        if "@" in url or "token" in url.lower():
            raise RuntimeError("readiness URL carries credentials")

        # No printed output here: the full stdout sink is scanned after cleanup.

        # Code: only from the controlling terminal (/dev/tty via PTY master),
        # complete 32-hex value, never half a code.
        code = cli_process.read_full_code(deadline)

        # Forward both secrets on the child's stdin pipe. Nothing is printed.
        payload = (json.dumps({"url": url, "code": code}) + "\n").encode("utf-8")
        node = subprocess.Popen(
            ["node", spec],
            cwd=ROOT,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            start_new_session=True,  # node is its own process-group leader
        )
        node_pgid = node.pid
        node_output = bytearray()
        node_drainer = Drainer(node.stdout, node_output)
        monitor = GroupMonitor(node_pgid)
        node.stdin.write(payload)
        node.stdin.close()
        # Node is reaped in the shared finally path (browser.close runs in its
        # own finally); the body must not drain it here.
    except Exception:
        # Fixed message only: an exception may carry a secret in its text.
        body_error = "harness body failed"
    finally:
        reap_node(node, node_pgid, deadline, monitor, node_drainer, cleanup_errors)
        if cli_process is not None:
            cli_process.terminate(timeout=8)
            if cli_process.exit_code == 130:
                pass  # expected graceful exit
            elif cli_process.exit_code is not None:
                cleanup_errors.append(f"CLI exited {cli_process.exit_code}, expected 130")
            else:
                cleanup_errors.append("CLI did not terminate")
        # Full-stream leak scan only now: both CLI pipes are at EOF and node is
        # reaped, so nothing can append a code after the check.
        if cli_process is not None and node_output is not None:
            captured = bytes(cli_process.stdout) + bytes(cli_process.stderr) + bytes(node_output)
            if code_leaked(code, captured):
                body_error = "captured code detected in captured output"
            else:
                sys.stdout.write(node_output.decode("utf-8", "replace"))
                sys.stdout.flush()
        # Port release: failure must fail the run, never a mere warning.
        for port, label in ((mgmt_port, "management"), (mcp_port, "MCP HTTP")):
            if port is not None and not port_free(port):
                cleanup_errors.append(f"{label} port {port} still bound after cleanup")
        if temp is not None:
            try:
                shutil.rmtree(temp)
            except OSError:
                cleanup_errors.append("temporary directory removal failed")
        if node is not None and node.returncode not in (0, None):
            if body_error is None:
                body_error = "browser spec exited nonzero"
        # Always report cleanup state, including when the body raised.
        if not cleanup_errors:
            log("cleanup ok")
        else:
            for error in cleanup_errors:
                log(f"cleanup error: {error}")

    if cleanup_errors or body_error:
        if body_error:
            log(body_error)
        raise SystemExit(1)
    log("browser acceptance passed")


if __name__ == "__main__":
    main()
