"""One loopback provider per task. Never release a tail before an ACP text delta."""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import threading
import time

from bench_moltis_memory import MODEL, request_body
from . import extra

# Short cases run by default. Keep the soak explicit for local iteration.
SHORT = ("stream", "cancel", "tool", "resume")
NAMES = (*SHORT, "long", "startup")
CORE = ("lumen", "codex")
NOTE = "bench-read-7a92"
WORDS = 128
TOKENS_PER_GENERATION = 120


def configuration(agent, openai):
    if agent in (*CORE, "fx") or (openai and agent in ("pi", "opencode")):
        return dict(model=MODEL, wire="responses")
    if openai and agent == "claude":
        return dict(model=extra.MODELS[agent], wire="messages-adapter")
    return dict(model=extra.MODELS[agent], wire="messages")


def prompts(name):
    if name == "tool":
        return ["Read the file note.txt once and report the marker."]
    count = {"stream": 1, "resume": 2, "cancel": 2, "long": 100}[name]
    return [f"Give sample {n}." for n in range(1, count + 1)]


def fragments(n):
    return f"FirstFragment{n}.", " sample" * WORDS + f" Finished{n}."


def responses(handler, data, first, tail, gate, tool):
    if handler.server.wire == "messages-adapter":
        emit = extra.messages_adapter(handler, data)
    else:
        if (handler.path != "/v1/responses" or data.get("stream") is not True
                or data.get("model") != MODEL):
            raise ValueError("unexpected Responses request")
        emit = responses_writer(handler)
    read = read_call(handler.server.agent, data.get("tools", [])) if tool else None
    generate(emit, handler.server.count, first, tail, gate, read)


def responses_writer(handler):
    handler.send_response(200)
    handler.send_header("Content-Type", "text/event-stream")
    handler.end_headers()
    seq = 0

    def emit(kind, **fields):
        nonlocal seq
        frame = json.dumps(dict(type=kind, sequence_number=seq, **fields))
        handler.wfile.write(f"event: {kind}\ndata: {frame}\n\n".encode())
        handler.wfile.flush()
        seq += 1

    return emit


def read_call(agent, tools):
    name, args = {
        "fx": ("read_file", {"path": "note.txt"}),
        "lumen": ("read_file", {"path": "note.txt"}),
        "codex": ("exec_command", {"cmd": "cat note.txt"}),
        "claude": ("Read", {"file_path": "note.txt"}),
    }.get(agent, ("read", {"path": "note.txt"}))
    if not any(t.get("name") == name for t in tools):
        raise ValueError("read capability unavailable")
    return name, args


def generate(emit, number, first, tail, gate, read):
    """Same Responses events and first-delta gate for direct and adapted clients."""
    response = dict(id=f"resp_{number}", model=MODEL, status="in_progress", output=[])
    emit("response.created", response=response)
    if read:
        name, args = read
        item = dict(id="fc_eval", type="function_call", name=name,
                    call_id="call_read", arguments="", status="in_progress")
        emit("response.output_item.added", output_index=0, item=item)
        item.update(arguments=json.dumps(args), status="completed")
        emit("response.function_call_arguments.delta", output_index=0, item_id=item["id"],
             delta=item["arguments"])
        emit("response.function_call_arguments.done", output_index=0, item_id=item["id"],
             arguments=item["arguments"])
    else:
        item = dict(id=f"msg_{number}", type="message", role="assistant", content=[])
        emit("response.output_item.added", output_index=0, item=item)
        part = dict(type="output_text", text="", annotations=[])
        indices = dict(output_index=0, item_id=item["id"], content_index=0)
        emit("response.content_part.added", part=part, **indices)
        emit("response.output_text.delta", delta=first, **indices)
        if not gate.wait(30):
            return
        emit("response.output_text.delta", delta=tail, **indices)
        part["text"] = first + tail
        emit("response.output_text.done", text=part["text"], **indices)
        emit("response.content_part.done", part=part, **indices)
        item.update(content=[part], status="completed")
    emit("response.output_item.done", output_index=0, item=item)
    response.update(status="completed", output=[item],
                    usage=dict(input_tokens=100, output_tokens=20, total_tokens=TOKENS_PER_GENERATION,
                               input_tokens_details=dict(cached_tokens=0),
                               output_tokens_details=dict(reasoning_tokens=0)))
    emit("response.completed", response=response)


def has_prior_answer(data, wire):
    """Match the visible assistant message, excluding prompts, metadata and tools."""
    responses_wire = wire == "responses"
    messages = data.get("input" if responses_wire else "messages")
    if not isinstance(messages, list):
        return False
    expected = "".join(fragments(1))
    for message in messages:
        if (not isinstance(message, dict) or message.get("role") != "assistant"
                or message.get("type", "message") != "message"):
            continue
        content = message.get("content")
        if isinstance(content, list):
            kind = "output_text" if responses_wire else "text"
            content = "".join(part["text"] for part in content if isinstance(part, dict)
                              and part.get("type") == kind and isinstance(part.get("text"), str))
        if content == expected:
            return True
    return False


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path != "/v1/models":
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps({"data": [{"id": self.server.model}]}).encode())

    def do_POST(self):
        s = self.server
        try:
            body = request_body(self)
            data = json.loads(body)
            with s.lock:
                n = s.count + 1
                gate = s.gate
                s.count = n
                s.sizes.append(len(body))
                s.received = time.monotonic()
            tool = s.task == "tool"
            if tool and n == 2:
                s.read_ok = any(isinstance(i, dict) and i.get("type") == "function_call_output"
                                and i.get("call_id") == "call_read" and NOTE in str(i.get("output"))
                                for i in data.get("input", []))
                if s.wire != "responses":
                    s.read_ok = any(
                        isinstance(part, dict) and part.get("type") == "tool_result"
                        and part.get("tool_use_id") == "call_read"
                        and not part.get("is_error") and NOTE in str(part.get("content"))
                        for message in data["messages"] if isinstance(message.get("content"), list)
                        for part in message["content"])
            if s.task == "resume" and n == 2:
                s.history_ok = has_prior_answer(data, s.wire)
            first, tail = fragments(n)
            if s.wire in ("responses", "messages-adapter"):
                responses(self, data, first, tail, gate, tool and n == 1)
            else:
                handled = (extra.read_tool(self, data, s.agent) if tool and n == 1
                           else extra.respond(self, data, first, tail, gate))
                if not handled:
                    s.invalid = True
        except (BrokenPipeError, ConnectionResetError):
            pass  # cancellation
        except Exception:
            s.invalid = True
            self.close_connection = True


@contextmanager
def provider(agent, task, model, wire=None):
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.wire = wire or configuration(agent, False)["wire"]
        server.agent, server.task, server.model = agent, task, model
        server.count, server.sizes = 0, []
        server.invalid = server.history_ok = server.read_ok = False
        server.gate = threading.Event()
        server.lock = threading.Lock()
        server.url = f"http://127.0.0.1:{server.server_port}/v1"
        thread = threading.Thread(target=server.serve_forever, args=(.05,), daemon=True)
        thread.start()
        try:
            yield server
        finally:
            server.gate.set()
            server.shutdown()
            thread.join()
