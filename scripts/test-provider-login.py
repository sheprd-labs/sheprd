#!/usr/bin/env python3
"""Check Codex callback handling in a packaged Lumen helper on Linux.

Run python3 scripts/test-provider-login.py /path/to/sheprd-acp. Bubblewrap
gives the callback listener a private network and the helper an empty home.
The fixture never opens a browser or exchanges an authorization code.
"""

import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import select
import socket
import subprocess
import tempfile
from urllib.parse import parse_qs, urlparse


def send(proc, **fields):
    proc.stdin.write(json.dumps(fields).encode() + b"\n")
    proc.stdin.flush()


def read(proc):
    if not select.select([proc.stdout], [], [], 8)[0]:
        raise TimeoutError("No event from provider helper")
    frame = json.loads(proc.stdout.readline())
    assert frame["version"] == 1
    return frame


def exited(proc):
    assert proc.wait(timeout=5) == 0
    assert not proc.stdout.read() and not proc.stderr.read()


def exercise(helper, root, stack):
    states = set()

    def start(profile, op):
        env = dict(HOME=root, PATH="/usr/bin:/bin", XDG_CONFIG_HOME=root,
                   XDG_STATE_HOME=root, XDG_RUNTIME_DIR=root, XDG_CACHE_HOME=root)
        proc = stack.enter_context(subprocess.Popen(
            [helper, "providers", "--json"], cwd=root, env=env, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        ))
        stack.callback(lambda: proc.kill() if proc.poll() is None else None)
        request = dict(version=1, profile=profile, op=op)
        if op != "snapshot":
            request.update(revision=0, draft=dict(kind="openai-codex", alias="Fixture"))
        send(proc, **request)
        return proc

    def login(profile, op="oauth_manual"):
        proc = start(profile, op)
        event = read(proc)
        assert event["event"] == "login" and event["code"] == "" and 0 < event["expires_in"] <= 600
        url = urlparse(event["url"])
        assert (url.scheme, url.netloc, url.path) == ("https", "auth.openai.com", "/oauth/authorize")
        params = parse_qs(url.query)
        assert params["code_challenge_method"] == ["S256"] and "code_verifier" not in params
        assert params["redirect_uri"] == ["http://localhost:1455/auth/callback"]
        state, = params["state"]
        assert state and state not in states
        states.add(state)
        return proc, state

    def public(frame):
        text = json.dumps(frame)
        assert not any(part in text for part in states)
        assert not any(part in text for part in (
            "code_challenge", "auth.openai.com", "fixture-private", "auth/callback"
        ))

    def finish(proc, code, *, denied=False):
        event = read(proc)
        public(event)
        assert event["event"] == "error" and event["code"] == code
        if code == "setup":
            expected = "Authorization was denied" if denied else "Invalid authorization code or state"
            assert event["message"] == expected
        exited(proc)

    simple, _ = login("simple")
    desktop, other = login("sheprd")
    send(simple, op="callback", input=f"error=access_denied&state={other}&error_description=fixture-private")
    finish(simple, "setup")
    send(desktop, op="cancel")
    finish(desktop, "cancelled")

    closed, _ = login("simple")
    closed.stdin.close()
    finish(closed, "cancelled")

    automatic, state = login("sheprd", "oauth")
    manual, pasted = login("simple")

    def callback(value, expected):
        with socket.create_connection(("127.0.0.1", 1455), timeout=5) as conn:
            path = f"/auth/callback?error=access_denied&state={value}"
            conn.sendall(f"GET {path} HTTP/1.1\r\nHost: localhost:1455\r\n\r\n".encode())
            with conn.makefile("rb") as reply_file:
                response = reply_file.read().lower()
        assert response.startswith(f"http/1.1 {expected} ".encode())
        assert all(token.lower().encode() not in response for token in states)
        assert b"cache-control: no-store" in response and b"referrer-policy: no-referrer" in response

    callback(pasted, 400)
    # Simple accepts pasted responses longer than the desktop's 16 KiB limit.
    reply = f"http://localhost:1455/auth/callback?error=access_denied&state={pasted}&padding="
    send(manual, op="callback", input=reply + "x" * 17000)
    finish(manual, "setup", denied=True)
    callback(state, 200)
    finish(automatic, "setup", denied=True)
    again, _ = login("simple", "oauth")
    send(again, op="cancel")
    finish(again, "cancelled")

    for profile in ("simple", "sheprd"):
        proc = start(profile, "snapshot")
        event = read(proc)
        public(event)
        assert event["event"] == "result"
        snapshot = event["snapshot"]
        assert snapshot["profile"] == profile and snapshot["revision"] == 0
        assert not snapshot["providers"]
        exited(proc)
    assert not list(Path(root).rglob("settings.json"))
    print("Both profiles passed denial, cancellation, EOF, listener reuse and callback isolation")


def main():
    if not __debug__:
        raise RuntimeError("Python assertions must be enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    helper = parser.parse_args().helper.resolve(strict=True)
    if Path(__file__) == Path("/login-test.py"):
        assert socket.if_nameindex() == [(1, "lo")]
        with tempfile.TemporaryDirectory() as home, ExitStack() as stack:
            exercise(helper, home, stack)
        return
    subprocess.run([
        "bwrap", "--die-with-parent", "--unshare-net", "--unshare-pid",
        "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
        "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
        "--ro-bind", "/etc/ssl", "/etc/ssl", "--ro-bind", "/etc/hosts", "/etc/hosts",
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--chdir", "/tmp",
        "--ro-bind", helper, "/sheprd-acp", "--ro-bind", Path(__file__).resolve(), "/login-test.py",
        "/usr/bin/python3", "-B", "/login-test.py", "/sheprd-acp",
    ], env={"PATH": "/usr/bin:/bin"}, timeout=45, check=True)


if __name__ == "__main__":
    main()
