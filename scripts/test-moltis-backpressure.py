#!/usr/bin/env python3
"""Exercise a real Lumen worker against a slow ACP reader, offline on Linux.

Run python3 scripts/test-moltis-backpressure.py /path/to/sheprd-acp with
a private --features lumen build. Test both normal completion and a
cancellation while the worker's stdout pipe is full. No model is needed.
"""

import argparse
from contextlib import contextmanager
import fcntl
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import signal
import struct
import subprocess
import tempfile
import termios
import threading
import time

WAIT = 12
TEXT = "agent_message_chunk"
THOUGHT = "agent_thought_chunk"
FIRST = (TEXT, "first")
# Alternate channels so adjacent deltas cannot be joined into a single update.
BURST = [(THOUGHT if i % 2 == 0 else TEXT, f" {i:04d}λ") for i in range(4096)]
DONE = (b'data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],'
        b'"usage":{"prompt_tokens":7,"completion_tokens":2,"total_tokens":9}}\n\n'
        b'data: [DONE]\n\n')


def delta(kind, text):
    name = "content" if kind == TEXT else "reasoning_content"
    payload = {"choices": [{"index": 0, "delta": {name: text}}]}
    return b"data: " + json.dumps(payload).encode() + b"\n\n"


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        assert self.path == "/v1/models"
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"data":[{"id":"fixture-chat"}]}')

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert self.path == "/v1/chat/completions" and body["stream"] is True
        assert body["model"] == "fixture-chat"
        self.server.requests += 1
        turn = self.server.requests
        assert turn <= 3, "unexpected replay"
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if turn == 3:
            self.wfile.write(delta(TEXT, "recovered") + DONE)
            return
        self.wfile.write(delta(*FIRST))
        assert self.server.release.wait(WAIT), "first fragment was buffered"
        self.wfile.write(self.server.burst)
        if turn == 1:
            self.wfile.write(DONE)
        self.server.sent.set()
        if turn == 2:
            # Withhold the tail. Cancellation must reach the provider even
            # when the caller has not resumed reading the worker's stdout.
            self.connection.settimeout(WAIT)
            try:
                assert not self.connection.recv(1)
            except ConnectionResetError:
                pass
            self.server.closed.set()


@contextmanager
def process(binary, home, *args):
    env = dict(HOME=str(home), XDG_CONFIG_HOME=str(home / "config"),
               XDG_STATE_HOME=str(home / "state"), SHEPRD_PROVIDER_PROFILE="simple",
               PATH="/usr/bin:/bin")
    with subprocess.Popen([binary, *args], cwd=home, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as proc:
        try:
            yield proc
            proc.stdin.close()
            assert proc.wait(timeout=WAIT) == 0
        finally:
            if proc.poll() is None:
                proc.kill()


def send(proc, frame):
    proc.stdin.write(json.dumps(frame).encode() + b"\n")
    proc.stdin.flush()


def configure(binary, home, server):
    with process(binary, home, "providers", "--json") as proc:
        draft = dict(kind="custom", alias="Fixture", endpoint=f"http://127.0.0.1:{server.server_port}/v1")
        send(proc, dict(version=1, profile="simple", revision=0, op="save", draft=draft))
        for line in proc.stdout:
            event = json.loads(line)["event"]
            if event == "result":
                return
            assert event == "progress", event
        raise RuntimeError("Provider setup ended without a result")


def exercise(worker, home, server):
    # Minimize the bytes a paused reader can absorb before the writer blocks.
    capacity = fcntl.fcntl(worker.stdout, fcntl.F_SETPIPE_SZ, 4096)

    def rpc(number, method, on_chunk=None, **params):
        send(worker, dict(jsonrpc="2.0", id=number, method=method, params=params))
        for line in worker.stdout:
            frame = json.loads(line)
            if "id" in frame:
                assert frame["id"] == number and "result" in frame, frame.get("error")
                return frame["result"]
            update = frame.get("params", {}).get("update", {})
            kind = update.get("sessionUpdate")
            if kind in (TEXT, THOUGHT):
                on_chunk((kind, update["content"]["text"]), len(line))
        raise RuntimeError(f"worker closed during request {number} after {len(seen)} chunks")

    seen = []
    rpc(1, "initialize", protocolVersion=1, clientCapabilities={})
    session = rpc(2, "session/new", cwd=str(home), mcpServers=[])["sessionId"]

    def prompt(number, handler):
        return rpc(number, "session/prompt", handler, sessionId=session,
                   prompt=[dict(type="text", text=f"turn {number}")])["stopReason"]

    def stall(chunk, frame_size):
        seen.append(chunk)
        if len(seen) != 1:
            return
        assert chunk == FIRST
        server.release.set()
        assert server.sent.wait(WAIT), "provider could not send the burst"
        # All burst frames are at least as long as the first chunk. Observe
        # backpressure without consuming any bytes from the worker.
        deadline = time.monotonic() + WAIT
        while True:
            queued, = struct.unpack("i", fcntl.ioctl(worker.stdout, termios.FIONREAD, bytes(4)))
            if capacity - queued < frame_size:
                break
            if time.monotonic() >= deadline:
                raise TimeoutError(f"stdout never stalled ({queued}/{capacity} bytes queued)")
            time.sleep(0.005)
        if server.requests == 2:
            assert not server.closed.is_set(), "stream terminated before cancellation"
            send(worker, dict(jsonrpc="2.0", method="session/cancel", params=dict(sessionId=session)))
            assert server.closed.wait(WAIT), "blocked writer prevented cancellation"

    assert prompt(3, stall) == "end_turn"
    assert seen == [FIRST, *BURST], f"lost or reordered chunks ({len(seen)} received)"
    print(f"Received all {len(seen)} ordered text and reasoning chunks before completion")
    server.release.clear()
    server.sent.clear()
    seen.clear()
    assert prompt(4, stall) == "cancelled"
    assert seen and seen == [FIRST, *BURST][:len(seen)]
    seen.clear()
    assert prompt(5, lambda chunk, _: seen.append(chunk)) == "end_turn"
    assert seen == [(TEXT, "recovered")] and server.requests == 3
    print("Cancelled with stdout stalled, provider closed, same session recovered without replay")


def timeout(*_):
    raise TimeoutError("Worker did not finish the slow-reader fixture")


def main():
    if not __debug__:
        raise RuntimeError("Python assertions must be enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    binary = parser.parse_args().helper.resolve(strict=True)
    signal.signal(signal.SIGALRM, timeout)
    signal.alarm(WAIT * 4)
    with tempfile.TemporaryDirectory() as folder, ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        server.release = threading.Event()
        server.sent = threading.Event()
        server.closed = threading.Event()
        server.burst = b"".join(delta(*chunk) for chunk in BURST)
        server.requests = 0
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            home = Path(folder).resolve()
            configure(binary, home, server)
            with process(binary, home, "moltis-worker") as worker:
                exercise(worker, home, server)
        finally:
            server.release.set()
            server.shutdown()
    signal.alarm(0)


if __name__ == "__main__":
    main()
