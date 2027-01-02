#!/usr/bin/env python3
"""Black-box Linux reboot test for daemon-managed Lumen chats.

Run python3 scripts/test-moltis-reboot.py /path/to/sheprd-acp with a
--features lumen build, Bubblewrap and Python 3.11+. Only the private
fixture database is edited. No host boot changes, accounts or inference.
"""

import argparse
from contextlib import closing, contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import select
import shutil
import signal
import socket
import sqlite3
import struct
import subprocess
import tempfile
import threading
import time
import uuid

WAIT = 14
BINARY = Path("/fixture/sheprd-acp")
HOME = Path("/tmp/box")
STATE = HOME / "state/sheprd"
DAEMON = STATE / "daemon"
CWD = HOME / "project"
# Deliberate conflicting default. The daemon owns the desktop profile.
ENV = dict(PATH="/fixture:/usr/bin:/bin", HOME=str(HOME), XDG_STATE_HOME=str(HOME / "state"),
           XDG_CONFIG_HOME=str(HOME / "config"), SHEPRD_PROVIDER_PROFILE="simple")
MODEL = "fixture-chat"


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        assert self.path == "/v1/models"
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps({"data": [{"id": MODEL}]}).encode())

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.requests.append(body)
        assert self.path == "/v1/chat/completions"
        assert "Authorization" not in self.headers
        assert body["stream"] and body["model"] == MODEL
        prompt = json.dumps(body["messages"][-1])
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()

        def chunk(delta, reason=None):
            frame = {"choices": [{"index": 0, "delta": delta, "finish_reason": reason}]}
            self.wfile.write(b"data: " + json.dumps(frame).encode() + b"\n\n")

        if "ask-write" in prompt:
            args = dict(path="unexpected.txt", content="must not run")
            fn = dict(name="write_file", arguments=json.dumps(args))
            chunk(dict(tool_calls=[dict(index=0, id="test-write", type="function", function=fn)]))
            chunk({}, "tool_calls")
        elif "mid-stream" in prompt:
            chunk(dict(content="Unfinished text"))
            self.server.connection = self.connection
            self.server.stream.set()
            self.connection.settimeout(WAIT)
            try:
                assert not self.connection.recv(1)
            except ConnectionResetError:
                pass
            self.server.closed.set()
            return
        else:
            chunk(dict(content="Completed response"))
            chunk({}, "stop")
        self.wfile.write(b"data: [DONE]\n\n")


def configure(server):
    url = f"http://127.0.0.1:{server.server_port}/v1"
    draft = dict(kind="custom", alias="Reboot", endpoint=url)
    op = dict(version=1, profile="sheprd", revision=0, op="save", draft=draft)
    with subprocess.Popen([BINARY, "providers", "--json"], cwd=CWD, env=ENV,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            proc.stdin.write(json.dumps(op).encode() + b"\n")
            proc.stdin.flush()
            for line in proc.stdout:
                event = json.loads(line)
                if event["event"] == "result":
                    assert event["snapshot"]["profile"] == "sheprd"
                    assert proc.wait(timeout=WAIT) == 0
                    return
                assert event["event"] == "progress", event
            raise RuntimeError("no settings result")
        finally:
            if proc.poll() is None:
                proc.kill()


class Channel:
    def __init__(self, sock, revision):
        self.sock = sock
        self.reader = sock.makefile("rb")
        capabilities = {"drafts": True} if revision == 22 else {}
        self.send(type="hello", version=1, revision=revision, client="gui", **capabilities)
        self.welcome = self.read()
        assert self.welcome["type"] == "welcome", self.welcome

    def send(self, **frame):
        payload = json.dumps(frame).encode()
        self.sock.sendall(struct.pack("<I", len(payload)) + payload)

    def read(self):
        head = self.reader.read(4)
        if not head:
            raise EOFError("helper disconnected")
        size, = struct.unpack("<I", head)
        if not 0 < size <= 16 << 20:
            raise ValueError("bad frame length")
        return json.loads(self.reader.read(size))

    def until(self, predicate):
        deadline = time.monotonic() + WAIT
        while time.monotonic() < deadline:
            frame = self.read()
            if predicate(frame):
                return frame
        raise TimeoutError("waiting for response")

    def rpc(self, name, *, expect_error=False, on_event=None, **fields):
        token = str(uuid.uuid4())
        self.send(type="request", id=token, op=dict(op=name, **fields))

        def reply(frame):
            if on_event and frame["type"] == "event":
                on_event(frame)
            return frame.get("id") == token

        result = self.until(reply)["result"]
        if expect_error:
            assert "Err" in result, (name, "expected error", result)
            return result["Err"]
        assert "Ok" in result, (name, result)
        return result["Ok"]

    def state(self, thread, condition):
        # The observer can deliver a newer event before the snapshot reply.
        # Retain only the latest update for this thread while the RPC runs.
        latest = None

        def observe(frame):
            nonlocal latest
            if frame["kind"].get("thread_id") == thread and (
                latest is None or frame["seq"] > latest["seq"]
            ):
                latest = frame

        snapshot = self.rpc("list_state", on_event=observe)
        seq = snapshot["seq"]
        if latest and latest["seq"] > seq:
            seq = latest["seq"]
            record = latest["kind"]
        else:
            record = next((c for c in snapshot["chats"] if c["thread_id"] == thread), None)
        if record and record.get("event") != "chat_removed" and condition(record):
            return record

        def updated(frame):
            if frame["type"] != "event" or frame["seq"] <= seq:
                return False
            chat = frame["kind"]
            return (chat.get("thread_id") == thread and chat.get("event") != "chat_removed"
                    and condition(chat))

        return self.until(updated)["kind"]

    def command(self, name, token=None, **fields):
        token = token or str(uuid.uuid4())
        self.send(type="command", id=token, command=dict(command=name, **fields))
        ack = self.until(lambda f: f.get("id") == token)
        assert ack["type"] == "ack"
        return ack.get("rejected")

    def turn(self, text):
        assert not self.command("prompt", text=text)
        self.until(lambda f: "Completed response" in str(f))
        self.until(lambda f: f.get("change", {}).get("status", {}).get("state") == "idle")


@contextmanager
def daemon():
    with subprocess.Popen([BINARY, "daemon", "serve", "--state-dir", DAEMON], cwd=CWD, env=ENV,
                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL) as proc:
        try:
            deadline = time.monotonic() + WAIT
            with socket.socket(socket.AF_UNIX) as sock:
                sock.settimeout(WAIT)
                while True:
                    try:
                        sock.connect(str(DAEMON / "daemon.sock"))
                        break
                    except (ConnectionRefusedError, FileNotFoundError):
                        if proc.poll() is not None or time.monotonic() > deadline:
                            raise
                        time.sleep(.02)
                channel = Channel(sock, 1)
                with channel.reader:
                    yield channel
        finally:
            # Simulate power loss before a worker disconnect event can be recorded.
            proc.kill()
            proc.wait(timeout=WAIT)


@contextmanager
def attach(chat):
    address = STATE / "chats" / (chat["endpoint_id"] + ".sock")
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(WAIT)
        sock.connect(str(address))
        worker = Channel(sock, 22)
        with worker.reader:
            snapshot = worker.until(lambda f: f["type"] == "snapshot")["transcript"]
            yield worker, snapshot


def snapshot(chat):
    with attach(chat) as (_, transcript):
        return transcript


def stop_workers(pid):
    # Only processes running the private copy in this PID namespace.
    # Pin identities before signaling so a reused PID cannot be targeted.
    handles = {}
    try:
        for directory in Path("/proc").glob("[0-9]*"):
            child = int(directory.name)
            try:
                if not (directory / "exe").samefile(BINARY):
                    continue
                fd = os.pidfd_open(child)
                handles[child] = fd
                assert (directory / "exe").samefile(BINARY)
            except (FileNotFoundError, ProcessLookupError):
                continue
        assert pid in handles
        # Freeze the entire private helper tree before tearing it down so
        # that closing a pipe cannot trigger a graceful checkpoint.
        for sig in (signal.SIGSTOP, signal.SIGKILL):
            for fd in handles.values():
                signal.pidfd_send_signal(fd, sig)
        for fd in handles.values():
            assert select.select([fd], [], [], WAIT)[0]
    finally:
        for fd in handles.values():
            os.close(fd)


def simulate_boot(chat):
    stop_workers(chat["worker_pid"])
    prior = str(uuid.uuid4())
    with closing(sqlite3.connect(DAEMON / "state.db")) as db, db:
        assert db.execute("UPDATE meta SET value=? WHERE key='boot_id'", (prior,)).rowcount == 1
        assert db.execute("UPDATE chats SET last_boot_id=? WHERE thread_id=? AND run_state=?",
                          (prior, chat["thread_id"], chat["run_state"])).rowcount == 1


def assert_held(transcript, expected):
    rows = transcript["queued"]
    assert [(row["id"], row["text"]) for row in rows] == expected, rows
    assert all(row.get("held") for row in rows), rows


def exercise(server):
    configure(server)
    with daemon() as control:
        chat = control.rpc("create_chat", cwd=str(CWD), agent="moltis",
                           prompt="First complete turn")
        thread = chat["thread_id"]
        chat = control.state(thread, lambda c: c["run_state"] == "idle" and c.get("session_id"))
        sid = chat["session_id"]
        assert len(server.requests) == 1
        assert "Completed response" in str(snapshot(chat)["entries"])
        assert (STATE / "app/moltis/sheprd" / f"{sid}.json").exists()
        assert not (STATE / "app/moltis/simple" / f"{sid}.json").exists()
        print("Created desktop-profile chat and completed a turn", flush=True)

    with daemon() as control:
        # A reconnect must work without the client issuing WakeChat.
        same = control.state(thread, lambda c: c.get("worker_pid") and c["run_state"] == "idle")
        assert same["worker_pid"] == chat["worker_pid"]
        assert same["endpoint_id"] == chat["endpoint_id"] and same["session_id"] == sid
        with attach(same) as (client, transcript):
            assert "Completed response" in str(transcript)
            blocked_id = str(uuid.uuid4())
            assert not client.command("prompt", token=blocked_id, text="ask-write")
            blocked = control.state(thread, lambda c: c["run_state"] == "blocked")
            permission = snapshot(blocked)["permissions"][0]
            allow = next(o["id"] for o in permission["options"] if o["kind"] == "other")
        print("Same boot retained the live worker and accepted a new prompt", flush=True)

    simulate_boot(blocked)
    with daemon() as control:
        paused = control.state(thread, lambda c: c.get("last_boot_id") == control.welcome["boot_id"])
        assert not paused.get("worker_pid") and "approval" in paused["blocked_reason"]
        # A temporarily unavailable checkpoint must not silently replace
        # this chat with a blank session or send the old prompt as handoff.
        saved = STATE / "app/moltis/sheprd" / f"{sid}.json"
        away = saved.with_suffix(".fixture")
        saved.rename(away)
        try:
            control.rpc("wake_chat", thread_id=thread, expect_error=True)
            still = control.rpc("list_state")["chats"][0]
            assert still["session_id"] == sid and not still.get("worker_pid")
            assert not saved.exists() and len(server.requests) == 2
        finally:
            away.rename(saved)
        resumed = control.rpc("wake_chat", thread_id=thread)
        current = control.state(thread, lambda c: c["run_state"] == "idle" and c.get("worker_pid"))
        assert resumed["worker_pid"] != same["worker_pid"] and current["session_id"] == sid
        assert current["endpoint_id"] == chat["endpoint_id"]
        with attach(current) as (client, transcript):
            assert "Completed response" in str(transcript), transcript.keys()
            assert not transcript.get("permissions")
            rejected = client.command("answer", permission=permission["id"], option=allow)
            assert rejected in ("unknown_permission", "unknown_option"), rejected
            assert len(server.requests) == 2 and not (CWD / "unexpected.txt").exists()
            client.turn("Follow up after reboot")
            assert len(server.requests) == 3
            messages = str(server.requests[-1]["messages"])
            assert "First complete turn" in messages and "Follow up after reboot" in messages
            assert "ask-write" not in messages
        print("Missing checkpoint refused, then cross-boot session reopened safely", flush=True)
        with attach(current) as (client, _):
            active_id, queued_id = str(uuid.uuid4()), str(uuid.uuid4())
            expected = [(active_id, "mid-stream"), (blocked_id, "ask-write"),
                        (queued_id, "behind stream")]
            assert not client.command("prompt", token=active_id, text="mid-stream")
            client.until(lambda f: "Unfinished text" in str(f))
            assert server.stream.wait(WAIT)
            assert not client.command("prompt", token=queued_id, text="behind stream")
            draft = {"editor": str(uuid.uuid4()), "text": "Private unsent draft ☀"}
            assert not client.command("set_draft", **draft)
            active = control.state(thread, lambda c: c["run_state"] == "working"
                                   and "behind stream" in c.get("queued_prompts", []))
            if Path("/fixture/provider-first").exists():
                # On a normal OS reboot the model server can stop before
                # the ACP worker. The next prompt must not replace the
                # interrupted turn, even if the daemon is still running.
                server.connection.shutdown(socket.SHUT_RDWR)
                active = control.state(thread, lambda c: c["run_state"] == "idle"
                                       and "mid-stream" in c.get("queued_prompts", []))
                assert_held(snapshot(active), expected)
                assert len(server.requests) == 4
                print("Provider stopped first, queue held without another request", flush=True)
    simulate_boot(active)
    assert server.closed.wait(WAIT)
    with daemon() as control:
        # Startup itself must restore the native session offline, even when
        # there is no network for the generic reboot continuation.
        current = control.state(thread, lambda c: c.get("last_boot_id") == control.welcome["boot_id"]
                                and c["run_state"] == "idle")
        assert current["worker_pid"] != active["worker_pid"] and current["session_id"] == sid
        assert current["endpoint_id"] == chat["endpoint_id"]
        assert current["agent"] == "moltis" and current["cwd"] == str(CWD)
        assert len(server.requests) == 4
        with attach(current) as (client, transcript):
            assert not transcript.get("permissions")
            assert "Completed response" in str(transcript)
            # Display the partial answer exactly once, without feeding it
            # to the next request as completed model history.
            assert str(transcript["entries"]).count("Unfinished text") == 1
            assert transcript.get("draft") == draft
            assert draft["text"] not in str(transcript["entries"])
            assert_held(transcript, expected)
            client.turn("New work after interruption")
            assert len(server.requests) == 5
            messages = str(server.requests[-1]["messages"])
            for absent in ["ask-write", "mid-stream", "behind stream", "Unfinished text", draft["text"]]:
                assert absent not in messages, absent
            for present in ["First complete turn", "Follow up after reboot", "New work after interruption"]:
                assert present in messages
        print("Draft restored, partial reply displayed once, prompts held without replay", flush=True)
        with attach(current) as (client, _):
            assert not client.command("prompt", text="ask-write again")
            fresh = control.state(thread, lambda c: c["run_state"] == "blocked")
            question = snapshot(fresh)["permissions"][0]
            # A new worker can reuse the numeric permission index. The option
            # token must still bind the action to this specific request.
            assert question["id"] != permission["id"] or all(
                option["id"] != allow for option in question["options"]
            )
            rejected = client.command("answer", permission=permission["id"], option=allow)
            assert rejected in ("unknown_permission", "unknown_option"), rejected
            assert snapshot(fresh)["permissions"][0]["id"] == question["id"]
            assert not (CWD / "unexpected.txt").exists()
            assert len(server.requests) == 6
            assert not client.command("cancel")
            control.state(thread, lambda c: c["run_state"] == "idle")
            assert not (CWD / "unexpected.txt").exists() and len(server.requests) == 6
        print("Stale tool grant could not approve the new request", flush=True)


def run():
    if socket.if_nameindex() != [(1, "lo")] or os.getpid() > 2:
        raise RuntimeError("expected a fresh private PID and network namespace")
    CWD.mkdir(parents=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        server.requests = []
        server.stream = threading.Event()
        server.closed = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(server)
        finally:
            server.shutdown()


def main():
    if Path(__file__) == Path("/fixture/run.py"):
        run()
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    parser.add_argument("--provider-first", action="store_true",
                        help="disconnect the streaming provider before stopping the worker")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        shutil.copy(args.helper, Path(temp) / "sheprd-acp")
        shutil.copy(__file__, Path(temp) / "run.py")
        if args.provider_first:
            (Path(temp) / "provider-first").touch()
        status = subprocess.run([
            "/usr/bin/bwrap", "--die-with-parent", "--unshare-all", "--new-session",
            "--unshare-user", "--disable-userns",
            "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
            "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
            "--ro-bind", "/etc/ssl/certs", "/etc/ssl/certs",
            "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp",
            "--ro-bind", temp, "/fixture", "--chdir", "/tmp",
            "/usr/bin/python3", "-B", "/fixture/run.py",
        ], env={"PATH": "/usr/bin:/bin"}, timeout=90)
        raise SystemExit(status.returncode)


if __name__ == "__main__":
    main()
