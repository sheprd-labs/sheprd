"""Offline provider configuration and Messages framing for additional ACP agents."""

from http.server import BaseHTTPRequestHandler
import json
from pathlib import Path
import threading
from urllib.parse import urlsplit
import uuid

from bench_moltis_memory import MODEL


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


def setup(agent: str, home: Path, env: dict, url: str, *, responses=False) -> list[str]:
    """Point an agent with an empty sandbox home at the local provider."""
    model = MODEL if responses or agent == "fx" else MODELS[agent]
    port = urlsplit(url).port
    if not port or url != f"http://127.0.0.1:{port}/v1":
        raise ValueError("expected the loopback fixture URL")
    # The Messages clients for Claude and Pi append /v1 themselves.
    root = url.removesuffix("/v1")
    if agent == "fx":
        directory = home / ".fx"
        directory.mkdir(mode=0o700)
        metadata = dict(context_window=262144, max_output_tokens=8192, supports_tool_use=True)
        provider = dict(protocol="openai-responses", base_url=url, auth=dict(type="none"),
                        model_metadata={MODEL: metadata})
        config = dict(provider="local", auto_upgrade=False, permission_mode="ask",
                      providers=dict(local=provider), models=dict(local=MODEL))
        (directory / "settings.json").write_text(json.dumps(config))
        env.update(FX_AUTO_UPGRADE="0", FX_SOUND="0", NO_COLOR="1")
    elif agent == "claude":
        env.update(ANTHROPIC_BASE_URL=root, ANTHROPIC_MODEL=model,
                   ANTHROPIC_API_KEY="sk-ant-offline",
                   CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1")
    elif agent == "pi":
        directory = home / ".pi/agent"
        directory.mkdir(parents=True, exist_ok=True)
        provider = dict(baseUrl=url if responses else root,
                        api="openai-responses" if responses else "anthropic-messages", apiKey="offline",
                        models=[dict(id=model)])
        models = dict(providers=dict(fixture=provider))
        (directory / "models.json").write_text(json.dumps(models))
        settings = dict(defaultProvider="fixture", defaultModel=model)
        (directory / "settings.json").write_text(json.dumps(settings))
        env["PI_OFFLINE"] = "1"
    else:
        options = dict(baseURL=url, apiKey="offline")
        # Suppress background generations so one prompt owns one gate.
        name = "openai" if responses else "anthropic"
        config = dict(model=f"{name}/{model}", enabled_providers=[name],
                      provider={name: dict(options=options)},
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


def _finish(emit, reason, output_tokens=20):
    emit("content_block_stop", index=0)
    emit("message_delta", delta=dict(stop_reason=reason, stop_sequence=None),
         usage=dict(output_tokens=output_tokens))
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


def messages_adapter(handler, data):
    """Translate the scripted Responses events Claude needs, without a proxy process."""
    if not _generation(handler, data):
        raise ValueError("unexpected Messages request")
    send = None

    def emit(kind, **fields):
        nonlocal send
        if kind == "response.output_item.added":
            item = fields["item"]
            block = dict(type="text", text="")
            if item["type"] == "function_call":
                block = dict(type="tool_use", id=item["call_id"], name=item["name"], input={})
            send = _start(handler, data, block)
        elif kind == "response.output_text.delta":
            send("content_block_delta", index=0, delta=dict(type="text_delta", text=fields["delta"]))
        elif kind == "response.function_call_arguments.delta":
            send("content_block_delta", index=0,
                 delta=dict(type="input_json_delta", partial_json=fields["delta"]))
        elif kind == "response.completed":
            response = fields["response"]
            tool = response["output"][0]["type"] == "function_call"
            _finish(send, "tool_use" if tool else "end_turn", response["usage"]["output_tokens"])

    return emit
