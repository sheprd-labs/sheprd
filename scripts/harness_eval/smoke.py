"""Exercise live grading through a real Moltis helper, with no external network."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import socket
import subprocess
import sys
import threading
from types import SimpleNamespace

from bench_moltis_memory import manage
from . import isolation, live, runner, tasks


class Script(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"data":[{"id":"fixture-chat"}]}')

    def do_POST(self):
        self.server.requests += 1
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if not request.get("stream") or request["model"] != "fixture-chat" or not self.server.steps:
            self.send_error(400)
            return
        step = self.server.steps.pop(0)
        if isinstance(step, str):
            delta = dict(content=step)
            reason = "stop"
        else:
            fn = dict(name="edit_file", arguments=json.dumps(step))
            delta = dict(tool_calls=[dict(index=0, id=f"edit{len(self.server.steps)}",
                                          type="function", function=fn)])
            reason = "tool_calls"
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for change, stop in ((delta, None), ({}, reason)):
            chunk = dict(choices=[dict(index=0, delta=change, finish_reason=stop)])
            if stop:
                chunk["usage"] = dict(prompt_tokens=12, completion_tokens=3, total_tokens=15)
            self.wfile.write(b"data: " + json.dumps(chunk).encode() + b"\n\n")
        self.wfile.write(b"data: [DONE]\n\n")


def exercise(task, server):
    # Build a private profile on the private network, then use the same HOME
    # copying, selection checks, approvals and scoring as the paid path.
    template = Path("/tmp/profile")
    template.mkdir()
    live._TEMPLATE = template
    env = dict(PATH=runner.PATH, HOME=str(template), XDG_CONFIG_HOME=str(template / ".config"),
               XDG_STATE_HOME=str(template / ".local/state"))
    manage(env, op="save", revision=0, draft=dict(kind="custom", alias="Smoke",
           endpoint=f"http://127.0.0.1:{server.server_port}/v1"))
    spec = tasks._TASKS[task]
    steps = []
    if task == "fix":
        steps.append(dict(path="spans.py", old="a <= d and c <= b", new="max(a,c) < min(b,d)"))
    if task == "refactor":
        for name, original in spec.initial.items():
            if original != spec.expected[name]:
                steps.append(dict(path=name, old=original, new=spec.expected[name]))
    steps.extend(spec.answers)
    expected = len(steps)
    server.requests = 0
    server.steps = steps
    args = SimpleNamespace(live=True, live_home=True, live_env=False, allow_task_files=True,
                           timeout=15, model="fixture-chat", reasoning="default")
    result = runner.run(args, "moltis", task)
    calls = server.requests
    if (calls != expected or steps or result["status"] != "pass"
            or (result.get("tokens") or {}).get("total") != calls * 15):
        raise SystemExit(f"{task} failed: {calls}/{expected} requests, {result}")
    print(task, "passed,", calls, "provider requests")


def inside(task):
    if socket.if_nameindex() != [(1, "lo")]:
        raise SystemExit("private network required")
    with ThreadingHTTPServer(("127.0.0.1", 0), Script) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        exercise(task, server)


def main():
    if len(sys.argv) != 2:
        raise SystemExit("python3 -m harness_eval.smoke /path/to/sheprd-acp")
    helper = Path(sys.argv[1]).resolve(strict=True)
    for task in tasks.NAMES:
        cmd = isolation.sandbox([(helper, "/bench/bin/sheprd-acp")], False)
        cmd[-1] = "import sys; from harness_eval.smoke import inside; inside(sys.argv[1])"
        subprocess.run([*cmd, task], check=True, timeout=30, env={"PATH": runner.PATH})


if __name__ == "__main__":
    main()
