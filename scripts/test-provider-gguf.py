#!/usr/bin/env python3
"""Opt-in Unix smoke test for a helper built with --features lumen-local.

python3 scripts/test-provider-gguf.py target/debug/sheprd-acp --synthetic --exhaust-context

The offline mode copies just the executable into a bundle-style tree. It
generates tiny one-layer GGUF files and seeds independent private settings.
One model requests a file and uses attention to detect its approved contents.
It uses no model hub, adjacent source, external agent, API key or tool search path.

python3 scripts/test-provider-gguf.py target/debug/sheprd-acp --download

Fetches ggml-org's public 1.2 MB TinyStories test fixture via the real
provider service. Checks the pinned file digest before loading. The model
is a text completer without a reliable chat stop sequence, so cancel the
stream as soon as several text fragments arrive. With --exhaust-context,
run a second worker until the fixture fills its context. No weights are retained.
"""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import ctypes
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
from threading import Barrier, Timer
import time
import uuid


TIMEOUT = 120
DEADLINE = time.monotonic() + TIMEOUT
PROFILE = "simple"
MODEL = dict(backend="GGUF", id="ggml-org/models", filename="tinyllamas/stories260K.gguf")
DIGEST = "270cba1bd5109f42d03350f60406024560464db173c0e387d91f0426d3bd256d"
TOOL_CONTEXT = 7680  # Smaller than the custom GGUF default of 8192.
TOOL_PIECES = ["Before", "```tool_call", '\n{"tool":"read_file",',
               '"arguments":{"path":"fixture.txt"}}', "\n```"]


@contextmanager
def process(binary, env, *args):
    with subprocess.Popen([binary, *args], env=env, cwd=env["HOME"], text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        # SIGALRM only interrupts the main thread. Unblock reads in pool
        # workers too, so executor shutdown can reach the private host cleanup.
        expired = False

        def expire():
            nonlocal expired
            if proc.poll() is None:
                expired = True
                proc.kill()

        timer = Timer(max(0, DEADLINE - time.monotonic()), expire)
        timer.start()
        try:
            yield proc
            proc.stdin.close()
            if args[0] == "moltis-local-host":
                proc.terminate()
            proc.wait(timeout=3)
        finally:
            timer.cancel()
            timer.join()
            if proc.poll() is None:
                proc.kill()
            if expired:
                raise TimeoutError(f"{args[0]} exceeded the GGUF deadline")


def send(proc, frame):
    proc.stdin.write(json.dumps(frame) + "\n")
    proc.stdin.flush()


def stream(agent, home, *, exhaust, marker=None):
    def rpc(number, method, **params):
        send(agent, dict(jsonrpc="2.0", id=number, method=method, params=params))
        parts = []
        for line in agent.stdout:
            frame = json.loads(line)
            if frame.get("id") == number:
                if method == "session/prompt":
                    assert len(parts) >= 8 and "".join(parts).strip()
                    if marker:
                        assert set("".join(parts)) == {marker}, "wrong profile's weights"
                    if exhaust:
                        message = frame["error"]["message"]
                        assert "context window" in message and "incomplete" in message, message
                        return None
                if "error" in frame:
                    raise RuntimeError(frame["error"])
                return frame["result"]
            update = frame.get("params", {}).get("update", {})
            if update.get("sessionUpdate") == "agent_message_chunk":
                parts.append(update["content"]["text"])
                if not exhaust and len(parts) == 8:
                    send(agent, dict(jsonrpc="2.0", method="session/cancel",
                                     params=dict(sessionId=params["sessionId"])))
        raise RuntimeError("Worker closed before returning a response")

    rpc(1, "initialize", protocolVersion=1, clientCapabilities={})
    session = rpc(2, "session/new", cwd=str(home), mcpServers=[])["sessionId"]
    rpc(3, "session/set_config_option", sessionId=session, configId="tools", value="off")
    result = rpc(4, "session/prompt", sessionId=session,
                 prompt=[dict(type="text", text="Once upon a time")])
    if not exhaust:
        assert result["stopReason"] == "cancelled"


def tool_turn(agent, workspace, mode, cancel):
    chunks = []
    context_used = []
    requested = False

    def check_text(suffix=""):
        text = "".join(chunks)
        if mode == "text" and text == "".join(TOOL_PIECES) + suffix:
            if suffix:
                print("Text mode forwarded the literal fenced request to ACP")
            return
        assert text == "Before" + suffix, chunks

    def rpc(number, method, **params):
        nonlocal requested
        send(agent, dict(jsonrpc="2.0", id=number, method=method, params=params))
        for line in agent.stdout:
            frame = json.loads(line)
            if frame.get("method") == "session/request_permission":
                assert mode != "off", "a disabled tool requested permission"
                request = frame["params"]
                call = request["toolCall"]
                assert not requested and request["sessionId"] == params["sessionId"]
                requested = True
                check_text()
                assert call["title"] == "read_file fixture.txt", call
                assert call["rawInput"] == {"path": "fixture.txt"}, call
                if cancel:
                    send(agent, dict(jsonrpc="2.0", method="session/cancel",
                                     params=dict(sessionId=params["sessionId"])))
                    continue
                [allow] = [opt for opt in request["options"] if opt["kind"] == "allow_once"]
                outcome = dict(outcome="selected", optionId=allow["optionId"])
                # The sentinel is absent from both the prompt and workspace
                # until this exact call has reached the approval boundary.
                with (workspace / "fixture.txt").open("x") as fixture:
                    fixture.write("~" * 128)
                send(agent, dict(jsonrpc="2.0", id=frame["id"], result=dict(outcome=outcome)))
            elif frame.get("id") == number:
                assert "result" in frame, frame
                return frame["result"]
            else:
                update = frame.get("params", {}).get("update", {})
                if update.get("sessionUpdate") == "agent_message_chunk":
                    chunks.append(update["content"]["text"])
                if update.get("sessionUpdate") == "usage_update":
                    assert update["size"] == TOOL_CONTEXT and 0 < update["used"] <= TOOL_CONTEXT
                    context_used.append(update["used"])
        raise RuntimeError("Worker closed during tool turn")

    rpc(1, "initialize", protocolVersion=1, clientCapabilities={})
    session = rpc(2, "session/new", cwd=str(workspace), mcpServers=[])["sessionId"]
    rpc(3, "session/set_config_option", sessionId=session, configId="tools", value=mode)
    result = rpc(4, "session/prompt", sessionId=session,
                 prompt=[dict(type="text", text="Read fixture.txt")])
    if mode == "off":
        assert not requested and result["stopReason"] == "end_turn", result
        assert "".join(chunks) == "".join(TOOL_PIECES), chunks
        assert context_used == [result["usage"]["totalTokens"]]
        assert result["usage"]["outputTokens"] == len(TOOL_PIECES)
        print("Verified a fenced call stays plain text with tools off")
        return
    assert requested, result
    if cancel:
        assert result["stopReason"] == "cancelled", result
        assert len(context_used) == 1
        check_text()
        print("Verified cancellation at tool approval before any result-conditioned text")
        return
    assert result["stopReason"] == "end_turn", result
    check_text("After")
    usage = result["usage"]
    assert usage["outputTokens"] == len(TOOL_PIECES) + 1 and usage["inputTokens"] > 0, usage
    assert usage["totalTokens"] == usage["inputTokens"] + usage["outputTokens"]
    before, after = context_used
    assert after > before and before + after == usage["totalTokens"], (context_used, usage)
    print(f"Verified {mode} tool approval and result-conditioned text, "
          f"per-call context {context_used} of {TOOL_CONTEXT}, usage {usage}")


def manage(binary, env, profile, revision, kind, **args):
    with process(binary, env, "providers", "--json") as helper:
        send(helper, dict(version=1, profile=profile, op="local", revision=revision,
                          action=dict(kind=kind, **args)))
        for line in helper.stdout:
            event = json.loads(line)
            if event["event"] == "progress":
                continue
            if event["event"] != "result":
                raise RuntimeError(event)
            return event["snapshot"]
        raise RuntimeError("Provider helper closed before returning a result")


def exercise(binary, home, exhaust_context):
    env = dict(HOME=str(home), XDG_CONFIG_HOME=str(home / "c"), XDG_STATE_HOME=str(home / "s"),
               PATH="/usr/bin:/bin")
    revision = 0

    def local(kind, **args):
        nonlocal revision
        snapshot = manage(binary, env, PROFILE, revision, kind, **args)
        revision = snapshot["revision"]
        return snapshot

    with process(binary, env, "moltis-local-host") as host:
        host.stdin.write(PROFILE)
        host.stdin.close()
        if host.stdout.read(1) != "\x01":
            raise RuntimeError("Expected a local host built with --features lumen-local")
        snapshot = local("download", consent=True, **MODEL)
        [target] = (home / "s").rglob("stories260K.gguf")
        if target.stat().st_size != 1185376 or hashlib.sha256(target.read_bytes()).hexdigest() != DIGEST:
            raise RuntimeError("The downloaded fixture has changed")
        [entry] = snapshot["local"]["models"]
        model = entry["id"]
        assert snapshot["default_choice"]
        loaded = local("load", id=model)["local"]["models"][0]
        assert loaded["state"] == "idle" and loaded["bytes"] > 0 and not loaded.get("gpu_layers")
        with process(binary, dict(env, SHEPRD_PROVIDER_PROFILE=PROFILE), "moltis-worker") as agent:
            stream(agent, home, exhaust=False)
        deadline = time.monotonic() + 5
        while local("status")["local"]["models"][0]["state"] == "active":
            if time.monotonic() >= deadline:
                raise RuntimeError("Model still active after cancellation")
            time.sleep(0.05)
        if exhaust_context:
            with process(binary, dict(env, SHEPRD_PROVIDER_PROFILE=PROFILE), "moltis-worker") as agent:
                stream(agent, home, exhaust=True)
            print("Verified incomplete reply after context exhaustion")
        unloaded = local("unload", id=model)
        assert unloaded["local"]["models"][0]["state"] == "unloaded"
        removed = local("remove", id=model, consent=True)
        assert removed["providers"] == [] and target.is_file()


def synthetic_gguf(marker=None):
    """One-layer Llama with local little-endian F32 tensors. Either repeat
    the requested marker until interrupted, or request a workspace tool.
    """
    pack = struct.pack
    width = 32
    pieces = [marker] if marker else TOOL_PIECES + ["After"]
    vocab = ["<unk>", "<s>", "</s>"] + [f"<0x{n:02X}>" for n in range(256)]
    first = len(vocab)
    vocab.extend(pieces)
    fields, tensors, data = [], [], bytearray()

    def string(text):
        raw = text.encode()
        return pack("<Q", len(raw)) + raw

    def field(name, kind, raw):
        fields.append(string(name) + pack("<I", kind) + raw)

    def array(name, kind, values):
        field("tokenizer.ggml." + name, 9, pack("<IQ", kind, len(vocab)) + b"".join(values))

    field("general.architecture", 8, string("llama"))
    field("tokenizer.ggml.model", 8, string("llama"))
    context = 2048 if marker else TOOL_CONTEXT
    for key, n in {"context_length": context, "embedding_length": width, "block_count": 1,
                   "feed_forward_length": width, "attention.head_count": 1,
                   "attention.head_count_kv": 1}.items():
        field("llama." + key, 4, pack("<I", n))
    field("llama.attention.layer_norm_rms_epsilon", 6, pack("<f", 1e-5))
    array("tokens", 8, map(string, vocab))
    array("scores", 6, [pack("<f", 0.)] * len(vocab))
    array("token_type", 5, (pack("<I", k) for k in [2, 3, 3] + [6] * 256 + [1] * len(pieces)))

    def tensor(name, rows, values):
        dims = (width,) if rows == 1 else (width, rows)
        tensors.append(string(name + ".weight") + pack("<I", len(dims))
                       + b"".join(pack("<Q", d) for d in dims) + pack("<IQ", 0, len(data)))
        data.extend(pack(f"<{width * rows}f", *values))

    # Each generated token selects the next via a separate residual dimension.
    embedding = [0.] * (width * len(vocab))
    output = embedding.copy()
    value = [0.] * (width * width)
    projection = value.copy()
    for i in range(len(vocab)):
        embedding[i * width + max(0, i - first + 1)] = 1.
    for i in range(1 if marker else len(TOOL_PIECES)):
        output[(first + i) * width + i] = 32.
    if marker:
        output[first * width + 1] = 32.
    else:
        # Zero query/key gives uniform attention. Only a run of '~' bytes
        # from the tool result can outweigh the normal first token. After
        # either branch ends, EOS wins even with the marker still in scope.
        channel = width - 1
        embedding[(3 + ord("~")) * width + channel] = 1.
        value[channel * width + channel] = 1.
        projection[channel * width + channel] = 64.
        output[(len(vocab) - 1) * width + channel] = 32.
        output[2 * width + len(TOOL_PIECES)] = 1024.
        output[2 * width + len(pieces)] = 1024.
    tensor("token_embd", len(vocab), embedding)
    tensor("output", len(vocab), output)
    tensor("blk.0.attn_v", width, value)
    tensor("blk.0.attn_output", width, projection)
    for name in ["output_norm", "blk.0.attn_norm", "blk.0.ffn_norm"]:
        tensor(name, 1, [1.] * width)
    for name in ["attn_q", "attn_k", "ffn_gate", "ffn_up", "ffn_down"]:
        tensor("blk.0." + name, width, [0.] * (width * width))
    header = pack("<4sIQQ", b"GGUF", 3, len(tensors), len(fields)) + b"".join(fields + tensors)
    return header + bytes(-len(header) % 32) + data


def seed(home, profile, marker):
    """Pre-seed only the disposable profile. Never invoke search or download."""
    def encode(s):
        return base64.urlsafe_b64encode(s.encode()).decode().rstrip("=")

    repo, name = "synthetic/tiny", "repeat.gguf"
    [lock] = (home / "s").rglob(f"local-models/{profile}/*/cache.lock")
    weights = lock.parent / "custom" / repo / name
    weights.parent.mkdir(parents=True)
    weights.write_bytes(synthetic_gguf(marker))
    model_id = f"custom-gguf-{encode(repo)}.{encode(name)}"
    choice = str(uuid.uuid4())
    model = dict(id=model_id, choice=choice, status="untested", enabled=True)
    provider = dict(id=str(uuid.uuid4()), kind="local-llm", alias="Offline fixture",
                    endpoint="local://gguf", enabled=True, ready=True, has_key=False, models=[model])
    local = dict(model_id=model_id, hf_repo=repo, hf_filename=name, backend="GGUF")
    account = dict(provider=provider, local=local, slot=None, oauth=False)
    settings = home / "c/sheprd/providers" / profile / "settings.json"
    with settings.open("x") as f:
        json.dump(dict(version=1, revision=1, accounts=[account], default_choice=choice), f)
    return model_id, weights


def endpoint(home, profile):
    [path] = (home / "c/sheprd/providers" / profile).glob("native-*/v1.sock")
    assert path.is_socket() and path.stat().st_mode & 0o777 == 0o600
    return path


def peer(path, binary):
    # Only operate on a process serving a private test socket whose executable
    # is the unique copy in this run's bundle. Never discover by process name.
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(4)
        client.connect(str(path))
        if sys.platform == "linux":
            cred = client.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12)
            pid, uid, _ = struct.unpack("iII", cred)
            assert uid == os.getuid()
            executable = Path(f"/proc/{pid}/exe")
        else:
            pid = client.getsockopt(0, 2)  # Darwin SOL_LOCAL, LOCAL_PEERPID
            buf = ctypes.create_string_buffer(4096)
            if ctypes.CDLL("/usr/lib/libproc.dylib").proc_pidpath(pid, buf, len(buf)) <= 0:
                raise RuntimeError("Cannot identify private host")
            executable = Path(os.fsdecode(buf.value))
        if pid <= 1 or not executable.samefile(binary):
            raise RuntimeError("Unexpected local host executable")
        return pid


def stop_host(path, binary):
    import fcntl

    pid = peer(path, binary)
    os.kill(pid, signal.SIGTERM)
    # The service lease releases on process exit. Leave the stale socket for
    # the next cold start. The smoke test has an overall alarm.
    with (path.parent / "service.lock").open("r+b") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
    if sys.platform == "linux":
        os.waitpid(pid, 0)
    return pid


def relocated(helper, home, exhaust_context):
    # Avoid /tmp fallback sockets outside the test directory. The short
    # private root may be chosen with TMPDIR, including on macOS.
    longest = home / "c/sheprd/providers/sheprd/native-0123456789ab/v1.sock"
    if len(os.fsencode(longest)) >= 104:
        raise RuntimeError("Set TMPDIR to a short private path for Unix sockets")
    if sys.platform == "linux" and ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) != 0:
        raise RuntimeError("Cannot reap detached test hosts")
    binary = home / "Demo App/Contents/MacOS/sheprd-acp"
    binary.parent.mkdir(parents=True)
    shutil.copy2(helper, binary)
    empty = home / "empty"
    empty.mkdir()
    env = dict(HOME=str(home), XDG_CONFIG_HOME=str(home / "c"),
               XDG_STATE_HOME=str(home / "s"), PATH=str(empty))
    profiles = {"simple": "X", "sheprd": "Y"}

    def cold(profile, gate):
        gate.wait(timeout=10)
        snap = manage(binary, env, profile, 0, "status")
        assert not snap["providers"] and not snap["local"]["models"]
        assert "GGUF" in snap["local"]["backends"]
        if sys.platform == "linux":
            assert "MLX" not in snap["local"]["backends"]
        return peer(endpoint(home, profile), binary)

    def turn(profile, exhaust=False):
        with process(binary, dict(env, SHEPRD_PROVIDER_PROFILE=profile), "moltis-worker") as proc:
            stream(proc, home, exhaust=exhaust, marker=profiles[profile])

    def status(profile, action="status", **args):
        return manage(binary, env, profile, 1, action, **args)["local"]["models"][0]

    def idle(profile):
        deadline = time.monotonic() + 10
        while (item := status(profile))["state"] == "active":
            if time.monotonic() >= deadline:
                raise TimeoutError("cancelled model did not become idle")
            time.sleep(0.05)
        assert item["state"] == "idle" and item["bytes"] > 0

    try:
        jobs = list(profiles) * 3
        gate = Barrier(len(jobs))
        with ThreadPoolExecutor(max_workers=len(jobs)) as pool:
            pids = list(pool.map(lambda p: cold(p, gate), jobs))
        assert len(set(pids)) == len(profiles)
        for profile in profiles:
            assert len({pid for p, pid in zip(jobs, pids) if p == profile}) == 1
        print("Six simultaneous cold launches shared one host per profile")
        models = {p: seed(home, p, marker) for p, marker in profiles.items()}
        assert models["simple"][0] == models["sheprd"][0]
        with ThreadPoolExecutor(max_workers=2) as pool:
            list(pool.map(turn, profiles))
        for profile in profiles:
            idle(profile)
        print("Distinct text for identical model IDs, both cancelled and idle")
        path = endpoint(home, PROFILE)
        previous = stop_host(path, binary)
        assert status(PROFILE)["state"] == "unloaded"
        assert peer(path, binary) != previous
        assert peer(endpoint(home, "sheprd"), binary) == pids[1]
        assert status("sheprd")["state"] == "idle"
        model, weights = models[PROFILE]
        assert status(PROFILE, "load", id=model)["state"] == "idle"
        turn(PROFILE, exhaust=exhaust_context)
        if exhaust_context:
            print("Verified incomplete reply at the native context limit after restart")
        idle(PROFILE)
        # Same registration and same model ID, different state root. This
        # must discover an empty cache and a different private endpoint.
        alternate = dict(env, XDG_STATE_HOME=str(home / "separate"))
        isolated = manage(binary, alternate, PROFILE, 1, "status")
        [entry] = isolated["local"]["models"]
        assert entry["id"] == model and entry["state"] == "missing"
        [other] = [p for p in path.parent.parent.glob("native-*/v1.sock") if p != path]
        assert peer(other, binary) != peer(path, binary)
        assert status(PROFILE)["state"] == "idle"
        print("Separate state root saw a cache miss without touching the live model")
        assert status(PROFILE, "unload", id=model)["state"] == "unloaded"
        removed = manage(binary, env, PROFILE, 1, "remove", id=model, consent=True)
        assert not removed["providers"] and weights.read_bytes() == synthetic_gguf("X")
        assert status("sheprd")["state"] == "idle"
        print("Stale socket recovery, cached reload and per-profile unload and removal")
        model, weights = models["sheprd"]
        assert status("sheprd", "unload", id=model)["state"] == "unloaded"
        weights.write_bytes(synthetic_gguf())
        cases = [("native", True), ("native", False), ("auto", False), ("text", False), ("off", False)]
        for mode, cancel in cases:
            workspace = home / f"workspace-{mode}-{'cancel' if cancel else 'finish'}"
            workspace.mkdir()
            with process(binary, dict(env, SHEPRD_PROVIDER_PROFILE="sheprd"), "moltis-worker") as proc:
                tool_turn(proc, workspace, mode, cancel)
            idle("sheprd")
        assert status("sheprd", "unload", id=model)["state"] == "unloaded"
    finally:
        for path in (home / "c/sheprd/providers").glob("*/native-*/v1.sock"):
            try:
                stop_host(path, binary)
            except (FileNotFoundError, ConnectionRefusedError, ProcessLookupError):
                pass


def deadline_expired(*_):
    raise TimeoutError("GGUF smoke test timed out")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("helper", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--synthetic", action="store_true",
                      help="offline relocation, concurrent launch, restart and isolation (Linux/macOS)")
    mode.add_argument("--download", action="store_true",
                      help="allow a public Hugging Face download")
    parser.add_argument("--exhaust-context", action="store_true",
                        help="check the incomplete reply error at the native model limit")
    options = parser.parse_args()
    if not __debug__:
        parser.error("Python assertions must be enabled")
    if os.name != "posix":
        parser.error("local inference services require Unix")
    os.umask(0o077)
    signal.signal(signal.SIGALRM, deadline_expired)
    signal.alarm(TIMEOUT)
    if options.synthetic:
        if sys.platform not in ("linux", "darwin"):
            parser.error("offline service process checks require Linux or macOS")
        # Darwin's default per-user temporary directory is commonly too
        # long for a nested sun_path. Keep generated sockets inside the run.
        parent = tempfile.gettempdir()
        if len(os.fsencode(parent)) > 35:
            parent = "/tmp"
        with tempfile.TemporaryDirectory(dir=parent) as temporary:
            relocated(options.helper.resolve(strict=True), Path(temporary), options.exhaust_context)
        print("Passed relocated GGUF launch, profile isolation, cancellation, cache restart and unload")
    else:
        with tempfile.TemporaryDirectory(dir="/tmp") as temporary:
            exercise(options.helper.resolve(strict=True), Path(temporary), options.exhaust_context)
        print("Passed GGUF download, checksum, CPU streaming, cancellation, unload and removal")
