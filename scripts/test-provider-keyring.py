#!/usr/bin/env python3
"""Exercise sheprd-acp providers with a disposable Linux Secret Service.

Run python3 scripts/test-provider-keyring.py /path/to/sheprd-acp built with
--features lumen. Requires dbus-daemon, gnome-keyring-daemon and gdbus.
Only the ephemeral session bus, home and loopback server are used.
"""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import threading


@contextmanager
def daemon(args, env):
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          env=env, text=True) as proc:
        try:
            yield proc
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()


@contextmanager
def keyring(home):
    env = {"HOME": str(home), "PATH": "/usr/bin:/bin"}
    for name in ("config", "data", "state", "cache", "runtime"):
        folder = home / name
        folder.mkdir(mode=0o700)
        key = "XDG_RUNTIME_DIR" if name == "runtime" else f"XDG_{name.upper()}_HOME"
        env[key] = str(folder)
    with daemon(["dbus-daemon", "--session", "--nofork", "--print-address=1"], env) as bus:
        address = bus.stdout.readline().strip()
        if not address.startswith("unix:"):
            raise RuntimeError("Expected a private Unix session bus")
        env["DBUS_SESSION_BUS_ADDRESS"] = address
        with daemon(["gnome-keyring-daemon", "--foreground", "--unlock",
                     "--components=secrets", "--control-directory", str(home / "control")], env) as service:
            service.stdin.write(secrets.token_hex())
            service.stdin.close()
            subprocess.run(["gdbus", "wait", "--session", "--timeout", "5",
                            "org.freedesktop.secrets"], env=env, check=True, timeout=8)
            owner = subprocess.check_output([
                "gdbus", "call", "--session", "--dest", "org.freedesktop.DBus",
                "--object-path", "/org/freedesktop/DBus", "--method",
                "org.freedesktop.DBus.GetConnectionUnixProcessID", "org.freedesktop.secrets",
            ], env=env, text=True, timeout=5)
            if owner.strip() != f"(uint32 {service.pid},)":
                raise RuntimeError("The disposable keyring does not own the service")
            yield env


def entries(env):
    result = subprocess.check_output([
        "gdbus", "call", "--session", "--dest", "org.freedesktop.secrets",
        "--object-path", "/org/freedesktop/secrets", "--method",
        "org.freedesktop.Secret.Service.SearchItems",
        "{'service': 'org.sheprd.moltis.provider'}",
    ], env=env, timeout=5)
    return result.count(b"/org/freedesktop/secrets/collection/")


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path != "/v1/models" or self.headers.get("Authorization") != self.server.expected:
            self.send_error(401)
            return
        self.server.accepted += 1
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"data":[{"id":"fixture-chat"}]}')


def exercise(binary, home, env, server):
    keys = [secrets.token_hex() for _ in range(3)]
    url = f"http://127.0.0.1:{server.server_port}/v1"
    draft = {"kind": "custom", "alias": "Fixture", "endpoint": url}

    def request(profile, op, revision, *, missing_bus=False, **fields):
        body = dict(version=1, profile=profile, op=op, revision=revision, **fields)
        child_env = env
        if missing_bus:
            child_env = dict(env, DBUS_SESSION_BUS_ADDRESS=f"unix:path={home}/missing")
        with subprocess.Popen([binary, "providers", "--json"], cwd=home, env=child_env,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, text=True) as proc:
            try:
                # communicate drains both pipes while waiting. Hold a duplicate
                # writer open because the helper treats stdin EOF as cancellation.
                with os.fdopen(os.dup(proc.stdin.fileno()), "wb"):
                    output, diagnostics = proc.communicate(json.dumps(body) + "\n", timeout=8)
            except BaseException:
                proc.kill()
                raise
            for key in keys:
                assert key not in output and key not in diagnostics
                assert all(key.encode() not in path.read_bytes()
                           for path in (home / "config").rglob("*") if path.is_file())
            assert proc.returncode == 0
            event = json.loads(output.splitlines()[-1])
            if missing_bus:
                assert event["event"] == "error" and event["code"] == "credential"
                return None
            assert event["event"] == "result", event.get("code")
            return event["snapshot"]

    def authenticated(profile, key, op, revision, **fields):
        server.expected = f"Bearer {key}"
        before = server.accepted
        result = request(profile, op, revision, **fields)
        assert server.accepted > before
        return result["providers"][0]["id"]

    assert entries(env) == 0
    server.expected = f"Bearer {keys[0]}"
    request("simple", "save", 0, missing_bus=True, draft=dict(draft, key=keys[0]))
    assert server.accepted == 1
    assert entries(env) == 0
    assert not list((home / "config").rglob("settings.json"))
    assert not list((home / "config").rglob("*.secret"))
    print("Missing keyring rejects the save without persisting credentials or settings")
    simple = authenticated("simple", keys[0], "save", 0, draft=dict(draft, key=keys[0]))
    assert entries(env) == 1
    desktop = authenticated("sheprd", keys[1], "save", 0, draft=dict(draft, key=keys[1]))
    assert entries(env) == 2
    for profile, provider in (("simple", simple), ("sheprd", desktop)):
        disabled = dict(env, SHEPRD_DISABLE_MOLTIS="1", SHEPRD_PROVIDER_PROFILE=profile)
        body = dict(version=1, profile=profile, op="sign_out", revision=1, id=provider)
        result = subprocess.run([binary, "providers", "--json"], cwd=home, env=disabled,
                                input=json.dumps(body) + "\n", capture_output=True,
                                text=True, timeout=8)
        assert result.returncode != 0 and not result.stdout
        assert "disabled on this host" in result.stderr
        assert all(key not in result.stderr for key in keys)
        assert entries(env) == 2
    print("Host rollback refused sign-out and preserved both credentials")
    authenticated("simple", keys[0], "refresh", 1, id=simple)
    authenticated("simple", keys[2], "save", 2, draft=dict(draft, key=keys[2], id=simple))
    assert entries(env) == 2
    authenticated("simple", keys[2], "refresh", 3, id=simple)
    request("simple", "sign_out", 4, id=simple)
    assert entries(env) == 1
    authenticated("sheprd", keys[1], "refresh", 1, id=desktop)
    request("sheprd", "remove", 2, id=desktop)
    assert entries(env) == 0
    print("Provider keyring save, reload, replacement, isolation, redaction and removal passed")


def main():
    if not __debug__:
        raise RuntimeError("Run without Python optimization so assertions are checked")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    binary = parser.parse_args().helper.resolve(strict=True)
    with tempfile.TemporaryDirectory() as tmp, HTTPServer(("127.0.0.1", 0), Provider) as server:
        server.accepted = 0
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with keyring(Path(tmp)) as env:
                exercise(binary, Path(tmp), env, server)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main()
