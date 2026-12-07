#!/usr/bin/env python3
"""Unix-only self-containment check for the ALREADY-BUILT release CLI.

Verifies that `target/release/opencode-mom-cli --json web` is self-contained:
an empty temporary cwd and isolated HOME/XDG, a PATH with no Node, a real
controlling PTY, real HTTP GETs of the embedded SPA + a hashed JS asset,
pairing + an authenticated management read, then SIGINT exit 130 and release of
both the management and the seeded MCP HTTP port.

This does NOT modify production, build anything, or touch a real user config.
On non-Unix platforms this test FAILS (no silent skip).

Usage: python3 tests/release-cli-standalone.py [path/to/opencode-mom-cli]
Env override: MOM_CLI_BIN (same as the positional argument).
"""

import http.client
import json
import os
import re
import select
import signal
import socket
import subprocess
import sys
import tempfile
import time

MARKER_RE = re.compile(rb"Pairing code \(expires in 5 minutes\): ([0-9a-f]{32})")
READY_RE = re.compile(rb'"url":"http://127\.0\.0\.1:(\d+)/"')
JS_RE = re.compile(rb'(?:src|href)="/(_app/immutable/[A-Za-z0-9_./-]+\.js)"')
READ_TIMEOUT = 25.0
EXIT_WAIT = 15.0
SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))


def fail(message):
    print("FAIL:", message, file=sys.stderr)
    raise SystemExit(1)


def isolated_env(home, empty_path):
    """Minimal environment: no inherited secrets, no Node, isolated XDG roots."""
    return {
        "HOME": home,
        "XDG_CONFIG_HOME": os.path.join(home, ".config"),
        "XDG_STATE_HOME": os.path.join(home, ".state"),
        "XDG_CACHE_HOME": os.path.join(home, ".cache"),
        "PATH": empty_path,
        "LANG": "C.UTF-8",
    }


def read_until(master, done, timeout=READ_TIMEOUT):
    """Read the PTY master until `done(buffer)` or timeout. Never logged by caller."""
    buf = bytearray()
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        ready, _, _ = select.select([master], [], [], 0.1)
        if not ready:
            continue
        try:
            chunk = os.read(master, 4096)
        except OSError:
            break
        if not chunk:
            break
        buf.extend(chunk)
        if done(bytes(buf)):
            break
    return bytes(buf)


def http_request(port, method, path, headers=None, body=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        connection.request(method, path, body=body, headers=headers or {})
        response = connection.getresponse()
        return response.status, dict(response.getheaders()), response.read()
    finally:
        connection.close()


def header(headers, name):
    wanted = name.lower()
    for key, value in headers.items():
        if key.lower() == wanted:
            return value
    return ""


def free_port():
    """Bind an ephemeral loopback port, return it, then release it for seeding."""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def port_is_free(port):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            probe.bind(("127.0.0.1", port))
        except OSError:
            return False
    return True


def kill_own_group(pid, sig):
    """Signal only the child's own process group (setsid made it the leader)."""
    try:
        if os.getpgid(pid) == pid:
            os.killpg(pid, sig)
        else:
            os.kill(pid, sig)
    except ProcessLookupError:
        pass


def wait_process(pid, timeout=EXIT_WAIT):
    """Poll with WNOHANG; on deadline kill the child's group and reap."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done == pid:
            return status
        time.sleep(0.05)
    kill_own_group(pid, signal.SIGKILL)
    _, status = os.waitpid(pid, 0)
    return status


def app_version():
    """Read the canonical app version the release CLI embeds via build.rs."""
    manifest = os.path.abspath(os.path.join(SCRIPT_DIR, "..", "..", "..", "src-tauri", "Cargo.toml"))
    with open(manifest, "r", encoding="utf-8") as handle:
        for line in handle:
            if line.strip().startswith("version = "):
                return line.strip().split("=", 1)[1].strip().strip('"')
    fail("could not read app version from src-tauri/Cargo.toml")


def main():
    if not hasattr(os, "forkpty"):
        fail("Unix PTY support (os.forkpty) is required")

    binary = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("MOM_CLI_BIN")
    if not binary:
        binary = os.path.join(SCRIPT_DIR, "..", "..", "..", "target", "release", "opencode-mom-cli")
    binary = os.path.abspath(binary)
    if not os.path.isfile(binary) or not os.access(binary, os.X_OK):
        fail("release CLI not found or not executable")

    with tempfile.TemporaryDirectory(prefix="mom-release-cli-") as tmp:
        cwd = os.path.join(tmp, "cwd")
        home = os.path.join(tmp, "home")
        empty_path = os.path.join(tmp, "no-node-path")
        for directory in (cwd, home, empty_path):
            os.mkdir(directory)
        env = isolated_env(home, empty_path)

        # --version runs in the same isolated environment, and must equal the
        # app version from src-tauri/Cargo.toml (what the release build embeds).
        version = subprocess.run(
            [binary, "--version"], cwd=cwd, env=env, capture_output=True, text=True, timeout=10
        )
        want = "opencode-mom-cli " + app_version()
        if version.returncode != 0 or version.stdout.strip() != want:
            fail("--version output or exit status did not match the app version")

        # Pre-seed the MCP HTTP port in the isolated HOME with mode 0600 so
        # startup never probes or binds the real default 18765.
        mcp_port = free_port()
        seed_dir = os.path.join(home, ".config", "opencode-mom")
        os.makedirs(seed_dir, mode=0o700)
        seed_path = os.path.join(seed_dir, "mom-http.json")
        fd = os.open(seed_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            json.dump({"port": mcp_port, "allowLan": False}, handle)
        if os.stat(seed_path).st_mode & 0o777 != 0o600:
            fail("seeded mom-http.json is not mode 0600")

        pid, master = os.forkpty()
        if pid == 0:
            # Child: setsid + controlling terminal already established by
            # forkpty; replace process with the isolated CLI.
            os.chdir(cwd)
            os.execve(binary, [binary, "--json", "web"], env)

        child = {"waited": False}

        def cleanup():
            if not child["waited"]:
                kill_own_group(pid, signal.SIGKILL)
                try:
                    os.waitpid(pid, 0)
                except ChildProcessError:
                    pass
                child["waited"] = True

        try:
            def ready(buf):
                return READY_RE.search(buf) is not None and MARKER_RE.search(buf) is not None

            output = read_until(master, ready)
            ready_match = READY_RE.search(output)
            marker_match = MARKER_RE.search(output)
            if not ready_match or not marker_match:
                # Never echo the PTY: it carries the pairing code.
                fail("no readiness URL or pairing code within timeout")
            port = int(ready_match.group(1))
            code = marker_match.group(1).decode("ascii")
            origin = "http://127.0.0.1:" + str(port)
            host = "127.0.0.1:" + str(port)

            # Real embedded SPA over HTTP with the boundary's exact Host.
            status, headers, body = http_request(
                port, "GET", "/", {"Host": host, "Accept": "text/html", "Connection": "close"}
            )
            if status != 200 or "text/html" not in header(headers, "Content-Type"):
                fail("GET / did not serve the SPA (status %s)" % status)
            if b"<!doctype html>" not in body.lower():
                fail("SPA body missing html doctype")

            # Real hashed JS asset referenced by that SPA.
            js = JS_RE.search(body)
            if not js:
                fail("no hashed JS asset in the SPA HTML")
            asset = js.group(1).decode("ascii")
            status, headers, _ = http_request(
                port, "GET", "/" + asset, {"Host": host, "Connection": "close"}
            )
            if status != 200 or "javascript" not in header(headers, "Content-Type"):
                fail("hashed JS asset request failed (status %s)" % status)

            # Real pairing exchange + authenticated management read. Failures
            # never echo the token-bearing response bodies.
            paired = http_request(
                port, "POST", "/api/v1/pairing",
                {
                    "Host": host,
                    "Origin": origin,
                    "x-mom-pairing": "1",
                    "Content-Type": "application/json",
                },
                json.dumps({"code": code}).encode("ascii"),
            )
            if paired[0] != 200:
                fail("pairing failed (status %s)" % paired[0])
            # `web` pairing hands the session to the browser as an HttpOnly
            # cookie; the body never carries a token.
            cookie_header = header(paired[1], "Set-Cookie")
            if "HttpOnly" not in cookie_header:
                fail("pairing did not set an HttpOnly session cookie")
            cookie = cookie_header.split(";")[0].strip()
            if not cookie:
                fail("pairing returned an empty session cookie")
            if json.loads(paired[2]).get("data") != {}:
                fail("pairing body must not carry session material")
            groups = http_request(
                port, "GET", "/api/v1/groups",
                {
                    "Host": host,
                    "Cookie": cookie,
                    "Origin": origin,
                    "x-mom-session": "1",
                },
            )
            if groups[0] != 200 or json.loads(groups[2]).get("ok") is not True:
                fail("authenticated groups read failed (status %s)" % groups[0])

            # SIGINT exit (bounded wait) and release of BOTH ports.
            kill_own_group(pid, signal.SIGINT)
            status = wait_process(pid)
            child["waited"] = True
            if os.WIFSIGNALED(status) or os.WEXITSTATUS(status) != 130:
                fail("SIGINT exit was not 130 (wait status %s)" % status)
            if not port_is_free(port):
                fail("management port was not released after exit")
            if not port_is_free(mcp_port):
                fail("seeded MCP HTTP port was not released after exit")

            # Only the pre-seeded port file may exist in the isolated HOME.
            written = []
            for root, _, files in os.walk(home):
                for name in files:
                    written.append(os.path.relpath(os.path.join(root, name), home))
            expected_seed = os.path.join(".config", "opencode-mom", "mom-http.json")
            if [path for path in written if path != expected_seed]:
                fail("CLI wrote unexpected files into the isolated HOME")

            print("PASS: release CLI served SPA+JS, paired, read groups, exited 130, released ports")
            return 0
        finally:
            os.close(master)
            cleanup()


if __name__ == "__main__":
    sys.exit(main())
