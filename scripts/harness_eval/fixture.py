"""One loopback provider per task. Never release a tail before an ACP text delta."""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import threading
import time

from bench_moltis_memory import MODEL

# Short cases run by default. Keep the soak explicit for local iteration.
SHORT = ("stream", "cancel", "tool", "resume")
NAMES = (*SHORT, "long", "startup")
CORE = ("moltis", "codex")
NOTE = "bench-read-7a92"
WORDS = 128


def prompts(name):
    if name == "tool":
        return ["Read the file note.txt once and report the marker."]
    count = {"stream": 1, "resume": 2, "cancel": 2, "long": 100}[name]
    return [f"Give sample {n}." for n in range(1, count + 1)]


def fragments(n):
    return f"FirstFragment{n}.", " sample" * WORDS + f" Finished{n}."


def responses(handler, data, first, tail, gate, tool):
    if handler.path != "/v1/responses" or not data.get("stream") or data.get("model") != MODEL:
        raise ValueError("unexpected Responses request")
    handler.send_response(200)
    handler.send_header("Content-Type", "text/event-stream")
    handler.end_headers()
    number = handler.server.count
    response = dict(id=f"resp_{number}", model=MODEL, status="in_progress", output=[])
    seq = 0

    def emit(kind, **fields):
        nonlocal seq
        frame = json.dumps(dict(type=kind, sequence_number=seq, **fields))
        handler.wfile.write(f"event: {kind}\ndata: {frame}\n\n".encode())
        handler.wfile.flush()
        seq += 1

    emit("response.created", response=response)
    if tool:
        offered = {t.get("name") for t in data.get("tools", [])}
        if "read_file" in offered:
            name, args = "read_file", {"path": "note.txt"}
        elif "exec_command" in offered:
            name, args = "exec_command", {"cmd": "cat note.txt"}
        else:
            raise ValueError("read capability unavailable")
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
                    usage=dict(input_tokens=100, output_tokens=20, total_tokens=120,
                               input_tokens_details=dict(cached_tokens=0),
                               output_tokens_details=dict(reasoning_tokens=0)))
    emit("response.completed", response=response)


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
            length = int(self.headers.get("Content-Length", "-1"))
            if not 0 < length <= 16 << 20:
                raise ValueError("invalid body size")
            body = self.rfile.read(length)
            data = json.loads(body)
            with s.lock:
                n = s.count + 1
                gate = s.gate
                s.count = n
                s.sizes.append(length)
                s.received = time.monotonic()
            tool = s.task == "tool"
            if tool and n == 2:
                s.read_ok = any(isinstance(i, dict) and i.get("type") == "function_call_output"
                                and i.get("call_id") == "call_read" and NOTE in str(i.get("output"))
                                for i in data.get("input", []))
                if s.agent not in CORE:
                    s.read_ok = any(
                        isinstance(part, dict) and part.get("type") == "tool_result"
                        and part.get("tool_use_id") == "call_read"
                        and not part.get("is_error") and NOTE in str(part.get("content"))
                        for message in data["messages"] if isinstance(message.get("content"), list)
                        for part in message["content"])
            if s.task == "resume" and n == 2:
                s.history_ok = fragments(1)[0].encode() in body
            first, tail = fragments(n)
            if s.agent in CORE:
                responses(self, data, first, tail, gate, tool and n == 1)
            else:
                from . import extra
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
def provider(agent, task, model):
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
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
