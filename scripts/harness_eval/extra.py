"""Offline Anthropic Messages fixtures for the native ACP agent binaries."""

from http.server import BaseHTTPRequestHandler
import json
from pathlib import Path
import threading
from urllib.parse import urlsplit
import uuid


AGENTS = (
    # keep-sorted start
    "claude",
    "opencode",
    "pi",
    # keep-sorted end
)
READ_AGENTS = AGENTS
MODELS = dict.fromkeys(AGENTS, "claude-sonnet-4-6")


def mounts(agent: str, executable: Path) -> list[tuple[Path, str]]:
    """Resolve mise's OpenCode npm shim without exposing the package tree."""
    if agent not in AGENTS:
        raise ValueError("unknown agent")
    binary = executable.resolve(strict=True)
    if agent == "opencode" and binary.parent.name == ".bin":
        native = binary.parent.parent / "@opencode/cli/bin/opencode.exe"
        if native.is_file():
            binary = native.resolve(strict=True)
    return [(binary, f"/bench/bin/{agent}")]


def setup(agent: str, home: Path, env: dict, url: str) -> list[str]:
    """Point an agent with an empty sandbox home at the local provider."""
    model = MODELS[agent]
    port = urlsplit(url).port
    if not port or url != f"http://127.0.0.1:{port}/v1":
        raise ValueError("expected the loopback fixture URL")
    # Claude and Pi append /v1 themselves. OpenCode takes the versioned URL.
    root = url.removesuffix("/v1")
    if agent == "claude":
        env.update(ANTHROPIC_BASE_URL=root, ANTHROPIC_MODEL=model,
                   ANTHROPIC_API_KEY="sk-ant-offline",
                   CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1")
    elif agent == "pi":
        directory = home / ".pi/agent"
        directory.mkdir(parents=True, exist_ok=True)
        provider = dict(baseUrl=root, api="anthropic-messages", apiKey="offline",
                        models=[dict(id=model)])
        models = dict(providers=dict(fixture=provider))
        (directory / "models.json").write_text(json.dumps(models))
        settings = dict(defaultProvider="fixture", defaultModel=model)
        (directory / "settings.json").write_text(json.dumps(settings))
        env["PI_OFFLINE"] = "1"
    else:
        options = dict(baseURL=url, apiKey="offline")
        # Suppress background generations so one prompt owns one gate.
        config = dict(model=f"anthropic/{model}", enabled_providers=["anthropic"],
                      provider=dict(anthropic=dict(options=options)),
                      agent=dict(title=dict(disable=True), summary=dict(disable=True)),
                      autoupdate=False)
        env.update(OPENCODE_CONFIG_CONTENT=json.dumps(config),
                   OPENCODE_DISABLE_MODELS_FETCH="1",
                   OPENCODE_DISABLE_DEFAULT_PLUGINS="1")
    return []


def _generation(handler, data):
    if handler.path.partition("?")[0] != "/v1/messages" or data.get("stream") is not True:
        return False
    messages = data.get("messages")
    return data.get("model") in MODELS.values() and isinstance(messages, list) and bool(messages)


def _start(handler, data, block):
    handler.send_response(200)
    handler.send_header("Content-Type", "text/event-stream")
    handler.end_headers()

    def emit(kind, **fields):
        payload = json.dumps(dict(type=kind, **fields))
        handler.wfile.write(f"event: {kind}\ndata: {payload}\n\n".encode())
        handler.wfile.flush()

    message = dict(id="msg_" + uuid.uuid4().hex, type="message", model=data["model"],
                   role="assistant", content=[], stop_reason=None, stop_sequence=None,
                   usage=dict(input_tokens=100, output_tokens=1))
    emit("message_start", message=message)
    emit("content_block_start", index=0, content_block=block)
    return emit


def _finish(emit, reason):
    emit("content_block_stop", index=0)
    emit("message_delta", delta=dict(stop_reason=reason, stop_sequence=None),
         usage=dict(output_tokens=20))
    emit("message_stop")


def respond(handler: BaseHTTPRequestHandler, data: dict, first: str, tail: str,
            gate: threading.Event) -> bool:
    """Stream a text-only Messages reply in two independently flushed fragments."""
    if not _generation(handler, data):
        return False
    emit = _start(handler, data, dict(type="text", text=""))
    emit("content_block_delta", index=0, delta=dict(type="text_delta", text=first))
    if not gate.wait(30):
        return True
    emit("content_block_delta", index=0, delta=dict(type="text_delta", text=tail))
    _finish(emit, "end_turn")
    return True


def read_tool(handler: BaseHTTPRequestHandler, data: dict, agent: str) -> bool:
    """Request only the sandbox note, using the agent's own read tool."""
    if agent not in READ_AGENTS or not _generation(handler, data):
        return False
    name, key = ("Read", "file_path") if agent == "claude" else ("read", "path")
    tools = data.get("tools")
    if not isinstance(tools, list) or not any(
        isinstance(tool, dict) and tool.get("name") == name for tool in tools
    ):
        return False
    block = dict(type="tool_use", id="call_read", name=name, input={})
    emit = _start(handler, data, block)
    args = json.dumps({key: "note.txt"})
    emit("content_block_delta", index=0, delta=dict(type="input_json_delta", partial_json=args))
    _finish(emit, "tool_use")
    return True
