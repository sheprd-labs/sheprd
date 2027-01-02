"""One disposable ACP chat and one graded task inside a private Linux namespace."""
from contextlib import ExitStack, contextmanager, nullcontext
from dataclasses import dataclass
import json
import os
from pathlib import Path
import select
import signal
import socket
import struct
import subprocess
import sys
import threading
import time
from types import SimpleNamespace
import uuid

from bench_moltis_memory import prepare, send
from . import fixture

HOME = Path("/tmp/home")
WORK = Path("/tmp/task")
PATH = "/bench/bin:/usr/bin:/bin"
MAX_REPLY_BYTES = 16 << 20
MAX_ENTRIES = 4096


class Failure(Exception):
    """Only fixed, non-sensitive descriptions may be returned to the report."""


def ms(start):
    return round(1000 * (time.monotonic() - start), 3)


def permitted_file(title, files):
    operation, _, name = title.partition(" ")
    if operation not in ("read_file", "edit_file"):
        return False
    if name in files:
        return True
    # Moonkit describes ranged reads with the complete JSON arguments.
    if operation != "read_file" or not name.startswith("{") or len(name) > 1024:
        return False

    def unique(pairs):
        obj = dict(pairs)
        if len(obj) != len(pairs):
            raise ValueError("duplicate field")
        return obj

    try:
        args = json.loads(name, object_pairs_hook=unique)
    except (ValueError, RecursionError):
        return False
    path = args.pop("path", None)
    limits = {"offset": (5 << 20) + 1, "limit": 2000}
    return (isinstance(path, str) and path in files and bool(args)
            and all(key in limits and type(n) is int and 1 <= n <= limits[key]
                    for key, n in args.items()))


class Client:
    def __init__(self, sock, deadline):
        self.sock = sock
        self.deadline = deadline
        self.session = None
        self.settings = []
        self.asked = 0
        self.task_files = set()
        self.task_allows_tools = False

    def read(self, length):
        data = bytearray()
        while len(data) < length:
            left = self.deadline - time.monotonic()
            if left <= 0:
                raise TimeoutError
            self.sock.settimeout(left)
            part = self.sock.recv(length - len(data))
            if not part:
                raise Failure("chat disconnected")
            data.extend(part)
        return data

    def changes(self):
        while True:
            size, = struct.unpack("<I", self.read(4))
            if not 0 < size <= 16 << 20:
                raise Failure("invalid ACP frame length")
            frame = json.loads(self.read(size))
            if frame.get("rejected"):
                raise Failure("command rejected")
            change = frame.get("transcript") or frame.get("change", {})
            if change.get("auth"):
                raise Failure("login required")
            if change.get("auto_accept") or (change.get("change") == "auto_accept" and change["on"]):
                raise Failure("unexpected auto-accept")
            if change.get("session"):
                self.session = change["session"].get("id")
            if "options" in change:
                self.settings = change["options"]
            state = change.get("status", {}).get("state")
            if state in ("exited", "failed"):
                raise Failure("chat failed or exited")
            if change.get("permissions"):
                raise Failure("unexpected pending approval")
            if state == "idle":
                return
            yield change

    def start(self, resume):
        send(self.sock, type="hello", client="gui", revision=22, version=1)
        for change in self.changes():
            if change.get("permissions") or change.get("permission"):
                raise Failure("unexpected pending approval")
        if resume and self.session != resume:
            raise Failure("resume changed session")

    def command(self, name, **fields):
        send(self.sock, type="command", id=str(uuid.uuid4()), command=dict(command=name, **fields))

    def approve(self, p, scripted):
        if not scripted and (self.asked >= 16 or not permitted_file(p["title"], self.task_files)):
            raise Failure("permission required")
        if (scripted and self.asked) or p.get("guest") or p.get("question"):
            raise Failure("unexpected permission")
        option = next((o for o in p["options"] if o["kind"] == "allow_once"
                       or (o["kind"] == "other" and o["name"] == "Allow once")), None)
        if not option:
            raise Failure("no one-time approval")
        self.command("answer", permission=p["id"], option=option["id"])
        self.asked += 1

    def prompt(self, text, row, server, monitor, cancel, usage):
        if server:
            server.gate = threading.Event()
        start = time.monotonic()
        parts, tools = {}, set()
        reply_bytes = 0
        summary = first = stopped = None
        try:
            self.command("prompt", text=text)
            for change in self.changes():
                if "permission" in change:
                    self.approve(change["permission"], bool(server and server.task == "tool"))
                entry = change.get("entry", {})
                kind = entry.get("kind", {})
                if kind.get("type") == "turn":
                    summary = kind
                    continue
                if kind.get("type") == "tool":
                    call = kind["call_id"]
                    if (not isinstance(call, str) or len(call) > 1024
                            or (call not in tools and len(tools) >= MAX_ENTRIES)):
                        raise Failure("too many or oversized tool calls")
                    tools.add(call)
                    continue
                if kind.get("type") == "agent":
                    key, chunk = entry["id"], kind["text"]
                    if type(key) is not int or not 0 <= key < 1 << 64:
                        raise Failure("invalid reply entry")
                    if key not in parts and len(parts) >= MAX_ENTRIES:
                        raise Failure("too many reply entries")
                    reply_bytes -= len(parts.get(key, b""))
                    parts[key] = bytearray()
                elif change.get("change") == "append" and change["id"] in parts:
                    key, chunk = change["id"], change["text"]
                else:
                    continue
                encoded = chunk.encode()
                if reply_bytes + len(encoded) > MAX_REPLY_BYTES:
                    raise Failure("reply too large")
                parts[key].extend(encoded)
                reply_bytes += len(encoded)
                if first is None and chunk.strip():
                    first = ms(start)
                    row.setdefault("first_ms", first)
                    if server:
                        if not server.count or server.invalid:
                            raise Failure("unexpected provider traffic")
                        row.setdefault("delivery_ms", ms(server.received))
                        if cancel:
                            stopped = time.monotonic()
                            self.command("cancel")
                        else:
                            server.gate.set()
                    if row["turns"] == 0 and not cancel:
                        monitor.request_stream()
        finally:
            # Count observed work even on disconnect, refusal or a failed grade.
            elapsed = ms(start)
            row["elapsed_ms"] = round(row.get("elapsed_ms", 0) + elapsed, 3)
            row["tool_calls"] += len(tools)
            row["output_bytes"] += reply_bytes
            tokens = summary.get("tokens") if summary else None
            usage.append(tokens if isinstance(tokens, dict) else None)
        row["turns"] += 1
        row["samples"].append(dict(first_ms=first, elapsed_ms=elapsed))
        if first is None:
            raise Failure("no visible reply")
        if not summary or summary.get("end") != ("cancelled" if cancel else "done"):
            raise Failure("unexpected turn outcome")
        if stopped:
            row["cancel_ms"] = ms(stopped)
            server.gate.set()
        if not server and not self.task_allows_tools and tools:
            raise Failure("used tools on a text-only task")
        if self.task_allows_tools:
            # File tasks permit progress messages before the final acknowledgement.
            return next(reversed(parts.values())).decode()
        return b"".join(parts.values()).decode()


@contextmanager
def chat(agent, env, flags, deadline, row, resume=None):
    from .resources import Monitor

    endpoint = uuid.uuid4().hex
    args = ["sheprd-acp", "--headless", "--no-gateway", *flags]
    if resume:
        args += ["--resume", resume]
    start = time.monotonic()
    # This spelling also runs helpers from before the public rename.
    command = ["moltis" if agent == "lumen" else agent]
    if agent == "fx":
        command = ["--name", "fx", "--", "/bench/bin/fx", "acp"]
    with subprocess.Popen([*args, *command], env=dict(env, HERDR_ACP_ENDPOINT=endpoint),
                          cwd=WORK, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL, start_new_session=True) as proc:
        try:
            with Monitor(proc.pid) as monitor, socket.socket(socket.AF_UNIX) as sock:
                while True:
                    if proc.poll() is not None or time.monotonic() >= deadline:
                        raise Failure("chat socket unavailable")
                    path = next(HOME.rglob(endpoint + ".sock"), None)
                    if path:
                        try:
                            sock.connect(str(path))
                            break
                        except (FileNotFoundError, ConnectionRefusedError):
                            pass
                    time.sleep(.01)
                client = Client(sock, deadline)
                client.start(resume)
                row["resume_ms" if resume else "startup_ms"] = ms(start)
                monitor.mark("ready")
                try:
                    yield client, monitor
                finally:
                    row["resume_resources" if resume else "resources"] = monitor.result()
        finally:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait(timeout=3)
            if row.get("task") == "resume" and not resume:
                stop_session_agents(proc.pid)


def stop_session_agents(session):
    """Drain all process groups of this isolated chat before reopening its files."""
    deadline = time.monotonic() + 3
    while True:
        pending = set()
        poll = select.poll()
        with ExitStack() as handles:
            for path in Path("/proc").glob("[0-9]*"):
                pid = int(path.name)
                try:
                    fd = os.pidfd_open(pid)
                    handles.callback(os.close, fd)
                    if os.getsid(pid) != session:
                        continue
                    poll.register(fd, select.POLLIN)
                    # A namespace init may not have reaped the exited child yet.
                    pending.add(fd)
                except ProcessLookupError:
                    continue
            pending.difference_update(fd for fd, _ in poll.poll(0))
            if not pending:
                return
            for fd in pending:
                try:
                    signal.pidfd_send_signal(fd, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            while pending:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise Failure("previous agent session still active")
                for fd, _ in poll.poll(max(1, int(remaining * 1000))):
                    poll.unregister(fd)
                    pending.discard(fd)
        # Recheck for children forked during shutdown.


def check_setting(settings, category, expected):
    for opt in settings:
        if opt.get("category") != category:
            continue
        kind = opt["kind"]
        current = kind.get("current")
        if not isinstance(current, str) or not current:
            continue
        labels = [current]
        for choice in kind.get("choices", []):
            if choice["id"] == current:
                # Lumen displays the provider alias before the selected model.
                labels.extend([choice["name"], choice["name"].rsplit(" · ", 1)[-1]])
        if expected.casefold() not in {label.casefold() for label in labels}:
            raise Failure("live configuration does not match " + category)
        return True
    return False


@dataclass(frozen=True)
class Plan:
    env: dict[str, str]
    flags: list[str]
    prompts: list[str]


@dataclass(frozen=True)
class LivePlan(Plan):
    files: frozenset[str]


def prepare_task(args, agent, task, server) -> Plan:
    env = dict(PATH=PATH, HOME=str(HOME), LANG="C.UTF-8", XDG_STATE_HOME=str(HOME / "s"),
               XDG_CONFIG_HOME=str(HOME / "cfg"))
    if task == "startup":
        return Plan(env, [], [])
    if args.live:
        from . import live, tasks
        flags = live.setup(args, agent, HOME, env)
        prompts = tasks.prepare(task, WORK)
        return LivePlan(env, flags, prompts, frozenset(f.name for f in WORK.iterdir()))

    flags = []
    if agent in fixture.CORE:
        # Use the same provider configuration as the existing memory comparison.
        env = prepare(HOME, server.url, agent)
        env["PATH"] = PATH
        if agent == "codex" and task == "tool":
            # The outer namespace already isolates this scripted cat command.
            # A nested Bubblewrap can fail on hosts that restrict unprivileged namespaces.
            config = HOME / ".codex/config.toml"
            config.write_text('sandbox_mode = "danger-full-access"\n' + config.read_text())
    else:
        from . import extra
        flags = extra.setup(agent, HOME, env, server.url, responses=server.wire == "responses")
    if task == "tool":
        (WORK / "note.txt").write_text(fixture.NOTE)
    return Plan(env, flags, fixture.prompts(task))


def exercise(args, agent, task, row, server, usage):
    plan = prepare_task(args, agent, task, server)
    prompts = plan.prompts
    row["expected"] = len(prompts)
    deadline = time.monotonic() + args.timeout
    resume = None
    answers = []
    for batch in ([[prompts[0]], prompts[1:]] if task == "resume" else [prompts]):
        with chat(agent, plan.env, plan.flags, deadline, row, resume) as (client, monitor):
            if isinstance(plan, LivePlan):
                client.task_allows_tools = bool(plan.files)
                if agent == "lumen" and args.allow_task_files:
                    client.task_files = plan.files
                row["model_verified"] = check_setting(client.settings, "model", args.model)
                row["reasoning_verified"] = check_setting(
                    client.settings, "thought_level", args.reasoning)
            if resume and server.count != 1:
                raise Failure("resume replayed prompt")
            for text in batch:
                cancel = task == "cancel" and not answers
                answer = client.prompt(text, row, server, monitor, cancel, usage)
                answers.append(answer)
                if server:
                    number = len(answers) + (task == "tool")
                    first, tail = fixture.fragments(number)
                    if server.invalid or server.count != number:
                        raise Failure("unexpected provider request count or format")
                    if answer != first + ("" if cancel else tail):
                        raise Failure("missing, duplicated or unexpected text")
                    if task == "tool" and (not server.read_ok or row["tool_calls"] != 1):
                        raise Failure("expected one successful file read")
                    if resume and not server.history_ok:
                        raise Failure("resumed request missing prior answer")
                if task == "long" and len(answers) in (1, 10, 50, 100):
                    monitor.mark("idle")
                    row["samples"][-1]["idle_mib"] = monitor.result().get("idle_mib")
            if task == "resume":
                resume = client.session
                if not resume:
                    raise Failure("missing session identity")
            time.sleep(.15)
            monitor.mark("idle")
    if isinstance(plan, LivePlan):
        from . import tasks
        if not tasks.grade(task, WORK, answers):
            raise Failure("task verification failed")
    elif task == "tool" and [(f.name, f.read_text()) for f in WORK.iterdir()] != [
            ("note.txt", fixture.NOTE)]:
        raise Failure("unexpected workspace change")


def run(args, agent, task):
    from . import report

    usage = []
    HOME.mkdir(mode=0o700)
    WORK.mkdir(mode=0o700)
    row = dict(task=task, status="fail", turns=0, samples=[], tool_calls=0, output_bytes=0)
    scripted = not args.live and task != "startup"
    if not args.live and socket.if_nameindex() != [(1, "lo")]:
        raise Failure("offline network isolation missing")
    if scripted:
        config = fixture.configuration(agent, getattr(args, "openai_fixture", False))
        row.update(config)
    with (fixture.provider(agent, task, **config) if scripted else nullcontext()) as server:
        try:
            exercise(args, agent, task, row, server, usage)
            row.update(status="pass")
        except Failure as exc:
            row["reason"] = str(exc)
        except TimeoutError:
            row["reason"] = "task timeout"
        except Exception as exc:
            row["reason"] = "runner error: " + type(exc).__name__
        finally:
            if server:
                row.update(requests=server.count, prompt_bytes=sum(server.sizes))
                sizes = [sum(server.sizes)] if task == "tool" else server.sizes
                for sample, size in zip(row["samples"], sizes):
                    sample["request_bytes"] = size
    if usage:
        tokens = report.usage(agent, usage, adapter=getattr(args, "adapter", False))
        row["tokens" if args.live else "fixture_tokens"] = tokens
        if args.live and tokens and tokens["output"] is not None and row["elapsed_ms"]:
            row["output_tokens_per_second"] = round(tokens["output"] * 1000 / row["elapsed_ms"], 3)
    if scripted and row["status"] == "pass" and server.count != row["expected"] + (task == "tool"):
        row.update(status="fail", reason="unexpected extra provider request")
    if scripted and task != "cancel" and row["status"] == "pass":
        # Known fixture totals exercise the bridge without implying a real bill.
        row["expected_fixture_tokens"] = server.count * fixture.TOKENS_PER_GENERATION
        per_prompt = fixture.TOKENS_PER_GENERATION * (2 if task == "tool" else 1)
        if any(turn and turn.get("total") not in (None, per_prompt) for turn in usage):
            row.update(status="fail", reason="incorrect token accounting")
    return row


def main():
    options, agent, task = json.load(sys.stdin)
    print(json.dumps(run(SimpleNamespace(**options), agent, task)))
