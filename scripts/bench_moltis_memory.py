#!/usr/bin/env python3
"""Compare complete Linux chat trees against one gated Responses fixture.

Run python3 scripts/bench_moltis_memory.py target/debug/sheprd-acp /path/to/codex
with a Lumen-enabled helper, native Codex executable and Bubblewrap. No accounts
or network access needed. Both arms use the same private copy of the helper.
Use --chats 3 to keep three sessions open and report the shared cost per chat.
Samples follow session startup, a visible delta with the tail withheld and
turn completion. Fail when Lumen median resident or anonymous PSS reaches
Codex in any of those phases. Use a quiet host with no swap pressure.
PSS includes resident executable pages. Fresh inodes avoid sharing those pages
with the user's other running chats. Anonymous PSS separates per-chat growth.
"""
import argparse
import contextlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import select
import signal
import socket
import statistics
import struct
import subprocess
import tempfile
import threading
import time
import uuid

WAIT = 20
MODEL = "gpt-5.4"
FIRST = "FirstFragmentHere"


def request_body(handler):
    length = int(handler.headers.get("Content-Length", "-1"))
    if not 0 < length <= 16 << 20:
        raise ValueError("invalid body size")
    body = handler.rfile.read(length)
    if len(body) != length:
        raise ValueError("incomplete request")
    return body


class Endpoint(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path != "/v1/models":
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps({"data": [{"id": MODEL}]}).encode())

    def do_POST(self):
        try:
            data = json.loads(request_body(self))
        except ValueError:
            self.send_error(400)
            return
        if self.path != "/v1/responses" or not data["stream"] or data["model"] != MODEL:
            self.send_error(400)
            return
        self.server.count += 1
        number = self.server.count
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        msg = dict(id=f"msg_{number}", type="message", role="assistant", content=[])
        response = dict(id=f"resp_{number}", model=MODEL, status="in_progress", output=[])
        seq = 0

        def emit(kind, **fields):
            nonlocal seq
            frame = json.dumps(dict(type=kind, sequence_number=seq, **fields))
            self.wfile.write(f"event: {kind}\ndata: {frame}\n\n".encode())
            self.wfile.flush()
            seq += 1

        emit("response.created", response=response)
        emit("response.output_item.added", output_index=0, item=msg)
        part = dict(type="output_text", text="", annotations=[])
        indices = dict(output_index=0, item_id=msg["id"], content_index=0)
        emit("response.content_part.added", part=part, **indices)
        first = f"{FIRST}{number}."
        emit("response.output_text.delta", delta=first, **indices)
        if not self.server.gate.wait(WAIT):
            return
        tail = " sample" * self.server.words + f" Finished{number}."
        emit("response.output_text.delta", delta=tail, **indices)
        part["text"] = first + tail
        emit("response.output_text.done", text=part["text"], **indices)
        emit("response.content_part.done", part=part, **indices)
        msg.update(content=[part], status="completed")
        emit("response.output_item.done", output_index=0, item=msg)
        response.update(status="completed", output=[msg])
        emit("response.completed", response=response)


def manage(env, **operation):
    with subprocess.Popen(["sheprd-acp", "providers", "--json"], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as proc:
        try:
            payload = dict(version=1, profile="sheprd", **operation)
            proc.stdin.write(json.dumps(payload).encode() + b"\n")
            proc.stdin.flush()
            deadline = time.monotonic() + WAIT
            while select.select([proc.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
                line = proc.stdout.readline()
                if not line:
                    break
                event = json.loads(line)
                if event["event"] == "result":
                    proc.wait(timeout=WAIT)
                    return event["snapshot"]
                if event["event"] != "progress":
                    raise RuntimeError(event)
            raise RuntimeError("Provider setup timed out or Lumen support is missing")
        finally:
            if proc.poll() is None:
                proc.kill()


def prepare(home, url, agent):
    env = dict(HOME=str(home), PATH="/bench:/usr/bin:/bin", LANG="C.UTF-8",
               HERDR_ACP_ENDPOINT=uuid.uuid4().hex, XDG_STATE_HOME=str(home / "s"),
               XDG_CONFIG_HOME=str(home / "cfg"), CODEX_HOME=str(home / ".codex"))
    if agent == "lumen":
        snapshot = manage(env, op="save", revision=0,
                          draft=dict(kind="custom", alias="Fixture", endpoint=url))
        manage(env, op="tune", revision=snapshot["revision"], choice=snapshot["default_choice"],
               tuning=dict(wire_api="responses", stream_transport="sse"))
    else:
        (home / ".codex").mkdir()
        (home / ".codex/config.toml").write_text(f"""
model = "{MODEL}"
model_provider = "fixture"
check_for_update_on_startup = false
[model_providers.fixture]
name = "Fixture"
base_url = "{url}"
wire_api = "responses"
requires_openai_auth = false
supports_websockets = false
""")
    return env


def sample(pid):
    # Children of the isolated chat only. No package builds or real tool calls.
    pending = [pid]
    seen = set()
    total = dict(pss=0, anon=0, swap=0)
    processes = 0
    while pending:
        child = pending.pop()
        if child in seen:
            continue
        seen.add(child)
        root = Path("/proc") / str(child)
        try:
            values = (root / "smaps_rollup").read_text()
            for path in (root / "task").glob("*/children"):
                pending.extend(map(int, path.read_text().split()))
        except (FileNotFoundError, ProcessLookupError):
            continue
        processes += 1
        for line in values.splitlines():
            key, value, *_ = line.split()
            field = {"Pss:": "pss", "Pss_Anon:": "anon", "SwapPss:": "swap"}.get(key)
            if field:
                total[field] += int(value)
    if processes < 2 or total["pss"] == 0:
        raise RuntimeError("Missing chat or agent process")
    if total["swap"]:
        raise RuntimeError("Chat memory swapped out. Rerun with less memory pressure.")
    return dict(processes=processes, pss=round(total["pss"] / 1024, 2),
                anon=round(total["anon"] / 1024, 2))


def send(sock, **frame):
    data = json.dumps(frame).encode()
    sock.sendall(struct.pack("<I", len(data)) + data)


def until(reader, target, required=None):
    observed = required is None
    deadline = time.monotonic() + WAIT
    while time.monotonic() < deadline:
        size, = struct.unpack("<I", reader.read(4))
        if not 0 < size <= 16 << 20:
            raise RuntimeError("Invalid frame")
        raw = reader.read(size)
        msg = json.loads(raw)
        if msg.get("rejected"):
            raise RuntimeError(msg["rejected"])
        change = msg.get("change", {})
        status = msg.get("transcript", {}).get("status") or change.get("status", {})
        state = status.get("state")
        if required is not None and required.encode() in raw:
            observed = True
        if target == state or (target.startswith(FIRST) and target.encode() in raw):
            if not observed:
                raise RuntimeError("Reply ended without the final text")
            return
        if state in ("exited", "failed") or (target.startswith(FIRST) and state == "idle"):
            raise RuntimeError((target, status))
    raise TimeoutError(target)


@contextlib.contextmanager
def chat(agent, home, server, turns):
    server.count = 0
    env = prepare(home, f"http://127.0.0.1:{server.server_port}/v1", agent)
    command = "moltis" if agent == "lumen" else agent
    with subprocess.Popen(["sheprd-acp", "--headless", "--no-gateway", command],
                          cwd=home, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                          start_new_session=True) as proc, socket.socket(socket.AF_UNIX) as sock:
        try:
            deadline = time.monotonic() + WAIT
            while True:
                path = next(home.rglob(env["HERDR_ACP_ENDPOINT"] + ".sock"), None)
                if path:
                    try:
                        sock.connect(str(path))
                        break
                    except ConnectionRefusedError:
                        pass
                if proc.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError("No chat socket")
                time.sleep(.02)
            sock.settimeout(WAIT)
            with sock.makefile("rb") as reader:
                send(sock, type="hello", client="gui", revision=22, version=1)
                until(reader, "idle")
                time.sleep(.5)
                result = {"ready": sample(proc.pid)}
                for i in range(turns):
                    server.gate.clear()
                    send(sock, type="command", id=str(uuid.uuid4()),
                         command=dict(command="prompt", text=f"Give sample {i}"))
                    until(reader, f"{FIRST}{i+1}.")
                    result[f"stream-{i+1}"] = sample(proc.pid)
                    server.gate.set()
                    until(reader, "idle", required=f"Finished{i+1}.")
                    time.sleep(.5)
                    result[f"idle-{i+1}"] = sample(proc.pid)
                if server.count != turns:
                    raise RuntimeError("Unexpected request count")
                yield proc.pid, result
        finally:
            server.gate.set()
            with contextlib.suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()


def measure(agent, server, args):
    # Launch one chat at a time and retain the other idle chats. With
    # concurrent chats, PSS apportions each executable's shared pages.
    with contextlib.ExitStack() as stack:
        pids = []
        for _ in range(args.chats):
            home = stack.enter_context(tempfile.TemporaryDirectory(dir="/tmp"))
            pid, result = stack.enter_context(chat(agent, Path(home), server, args.turns))
            if not pids:
                single = result
            pids.append(pid)
        if len(pids) > 1:
            samples = [sample(pid) for pid in pids]
            single["per-chat"] = {k: round(statistics.mean(x[k] for x in samples), 2)
                                  for k in samples[0]}
        return single


def run(agent, args):
    if socket.if_nameindex() != [(1, "lo")]:
        raise RuntimeError("Expected private loopback")
    with ThreadingHTTPServer(("127.0.0.1", 0), Endpoint) as server:
        server.gate = threading.Event()
        server.words = args.words
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            return measure(agent, server, args)
        finally:
            server.shutdown()


def compare(args, sandbox):
    results = {"lumen": [], "codex": []}
    for i in range(args.runs):
        for agent in reversed(results) if i % 2 else results:
            # Wait for the whole PID namespace to exit, including agents that
            # created their own process groups. Only concurrent chats share PSS.
            # Include setup, startup and both gated waits per turn. A partial
            # frame or provider line can otherwise stall a blocking read.
            timeout = WAIT * (1 + args.chats * (4 + 2 * args.turns))
            proc = subprocess.run([*sandbox, agent], env={"PATH": "/usr/bin:/bin"},
                                  stdout=subprocess.PIPE, check=True, timeout=timeout)
            sample_set = json.loads(proc.stdout)
            print(agent, json.dumps(sample_set), flush=True)
            results[agent].append(sample_set)
    phases = ["ready", f"stream-{args.turns}", f"idle-{args.turns}"]
    if args.chats > 1:
        phases.append("per-chat")
    for field in ("pss", "anon"):
        for phase in phases:
            med = {a: round(statistics.median(r[phase][field] for r in rows), 3)
                   for a, rows in results.items()}
            print(field, phase, med)
            if med["lumen"] >= med["codex"]:
                raise SystemExit("Lumen memory regression")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    inside = Path(__file__) == Path("/bench/run.py")
    if inside:
        p.add_argument("agent", choices=("lumen", "codex"))
    else:
        p.add_argument("helper", type=Path)
        p.add_argument("codex", type=Path)
    p.add_argument("--runs", type=int, default=3)
    p.add_argument("--turns", type=int, default=3)
    p.add_argument("--words", type=int, default=1024)
    p.add_argument("--chats", type=int, default=1)
    args = p.parse_args()
    if min(args.runs, args.turns, args.words, args.chats) < 1:
        p.error("positive counts required")
    if inside:
        print(json.dumps(run(args.agent, args)))
        return
    with tempfile.TemporaryDirectory() as tmp:
        files = [(args.helper, "sheprd-acp"), (args.codex, "codex"), (Path(__file__), "run.py")]
        for binary, name in files:
            shutil.copy(binary, Path(tmp) / name)
        compare(args, [
            "bwrap", "--die-with-parent", "--unshare-net", "--unshare-pid",
            "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
            "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
            "--ro-bind", "/etc/ssl", "/etc/ssl", "--ro-bind", "/etc/passwd", "/etc/passwd",
            "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp",
            "--ro-bind", tmp, "/bench", "--chdir", "/tmp",
            "/usr/bin/python3", "/bench/run.py", "--turns", str(args.turns),
            "--words", str(args.words), "--chats", str(args.chats),
        ])


if __name__ == "__main__":
    main()
