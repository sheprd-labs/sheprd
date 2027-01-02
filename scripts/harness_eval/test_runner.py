"""Exercise the driver with private sockets and deterministic Responses framing."""
from contextlib import contextmanager
import json
from pathlib import Path
import socket
import struct
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch
import urllib.request

import bench_moltis_memory as memory
from bench_moltis_memory import send
import eval_harness as cli
from . import fixture, isolation, runner


@contextmanager
def pair():
    left, right = socket.socketpair()
    with left, right:
        right.settimeout(2)
        yield runner.Client(left, time.monotonic() + 2), right


def entry(peer, i, typ, **fields):
    send(peer, change=dict(change="push", entry=dict(id=i, kind=dict(type=typ, **fields))))


def idle(peer):
    send(peer, change=dict(change="status", status=dict(state="idle")))


def read(peer):
    n, = struct.unpack("<I", peer.recv(4))
    return json.loads(peer.recv(n))["command"]


def fake_server():
    return SimpleNamespace(task="stream", count=1, invalid=False, received=time.monotonic())


def empty_row():
    return dict(tool_calls=0, turns=0, output_bytes=0, samples=[])


class DriverTests(unittest.TestCase):
    def test_fragments_are_graded_only_from_assistant_text(self):
        with pair() as (client, peer):
            entry(peer, 1, "user", text="prompt")
            entry(peer, 2, "thought", text="private")
            entry(peer, 3, "tool", call_id="read")
            send(peer, change=dict(change="replace", entry=dict(
                id=3, kind=dict(type="tool", call_id="read"))))
            entry(peer, 4, "agent", text="first")
            send(peer, change=dict(change="append", id=2, text="reasoning"))
            send(peer, change=dict(change="append", id=4, text="last"))
            entry(peer, 5, "turn", end="done", tokens={"total": 9})
            idle(peer)
            row, server = empty_row(), fake_server()
            usage = []
            result = client.prompt("hi", row, server, Mock(), False, usage)
            self.assertEqual(result, "firstlast")
            self.assertEqual(usage, [{"total": 9}])
            self.assertTrue(server.gate.is_set())
            self.assertEqual(row["tool_calls"], 1)
            self.assertNotIn("private", json.dumps(row))

    def test_failed_live_turns_keep_work_and_require_complete_usage(self):
        args = SimpleNamespace(live=True, model="test", reasoning="low", timeout=2)
        for outcome in ("done", "failed", "disconnect"):
            with (
                self.subTest(outcome=outcome),
                pair() as (client, peer),
                tempfile.TemporaryDirectory() as tmp,
                patch.object(runner, "HOME", Path(tmp) / "home"),
                patch.object(runner, "WORK", Path(tmp) / "task"),
                patch("harness_eval.live.setup", return_value=[]),
                patch.object(runner, "chat") as chat,
            ):
                chat.return_value.__enter__.return_value = client, Mock()
                entry(peer, 1, "agent", text="READY")
                entry(peer, 2, "turn", end="done", tokens={"total": 4})
                idle(peer)
                entry(peer, 3, "tool", call_id="read")
                entry(peer, 4, "agent", text="é")
                if outcome == "disconnect":
                    peer.shutdown(socket.SHUT_WR)
                else:
                    entry(peer, 5, "turn", end=outcome, tokens={"total": 6})
                    idle(peer)
                row = runner.run(args, "codex", "correction")
                self.assertEqual(row["status"], "fail")
                self.assertEqual(row["tool_calls"], 1)
                self.assertEqual(row["output_bytes"], 7)
                self.assertGreaterEqual(row["elapsed_ms"], row["samples"][0]["elapsed_ms"])
                if outcome == "disconnect":
                    self.assertEqual(row["reason"], "chat disconnected")
                    self.assertIsNone(row["tokens"])
                else:
                    self.assertIn("text-only" if outcome == "done" else "outcome", row["reason"])
                    self.assertEqual(row["tokens"]["total"], 10)
                    self.assertIsNone(row["tokens"]["output"])

    def test_memory_fixture_rejects_unbounded_or_partial_requests(self):
        handler = Mock(headers={"Content-Length": str((16 << 20) + 1)})
        with self.assertRaises(ValueError):
            memory.request_body(handler)
        handler.rfile.read.assert_not_called()
        handler.headers["Content-Length"] = "4"
        handler.rfile.read.return_value = b"{}"
        with self.assertRaises(ValueError):
            memory.request_body(handler)

    def test_memory_measurements_use_separate_pid_namespaces(self):
        def measure(cmd, **kwargs):
            self.assertGreater(kwargs["timeout"], 0)
            self.assertEqual(cmd[0], "bwrap")
            self.assertIn("--unshare-pid", cmd)
            self.assertEqual(cmd[cmd.index("--chats") + 1], "3")
            size = 1 if cmd[-1] == "lumen" else 2
            phases = ("ready", "stream-1", "idle-1", "per-chat")
            return Mock(stdout=json.dumps({p: dict(pss=size, anon=size) for p in phases}))

        argv = ["bench", __file__, __file__, "--runs", "2", "--turns", "1", "--chats", "3"]
        with patch("sys.argv", argv), patch("builtins.print"), patch.object(
                memory.subprocess, "run", side_effect=measure) as launch:
            memory.main()
        self.assertEqual([call.args[0][-1] for call in launch.call_args_list],
                         ["lumen", "codex", "codex", "lumen"])

    def test_thought_alone_never_opens_the_gate(self):
        with pair() as (client, peer):
            entry(peer, 1, "thought", text="token")
            idle(peer)
            server = fake_server()
            row = empty_row()
            with self.assertRaisesRegex(runner.Failure, "no visible"):
                client.prompt("hi", row, server, Mock(), False, [])
            self.assertNotIn("first_ms", row)
            self.assertFalse(server.gate.is_set())

    def test_cancellation_requires_cancelled_end(self):
        with pair() as (client, peer):
            entry(peer, 2, "agent", text="partial")
            entry(peer, 3, "turn", end="done")
            idle(peer)
            with self.assertRaisesRegex(runner.Failure, "outcome"):
                client.prompt("hi", empty_row(), fake_server(), Mock(), True, [])
            self.assertEqual(read(peer)["text"], "hi")
            self.assertEqual(read(peer)["command"], "cancel")

    def test_unsafe_live_permissions_never_accepted(self):
        with pair() as (client, peer):
            request = dict(id=1, title="edit_file spans.py",
                           options=[dict(kind="other", name="Allow once", id="ok")])
            with self.assertRaises(runner.Failure):
                client.approve(request, False)
            client.task_files = {"spans.py"}
            for title in ("read_file ../spans.py", "run_command cat spans.py",
                          "edit_file /tmp/spans.py", "edit_file spans.py\n"):
                with self.assertRaises(runner.Failure):
                    client.approve(dict(request, title=title), False)
            client.approve(request, False)
            self.assertEqual(read(peer), dict(command="answer", permission=1, option="ok"))

    def test_initial_stale_prompt_and_replaced_session_are_rejected(self):
        for extra in (dict(permissions=[{}]), dict(session=dict(id="new")), dict(auto_accept=True)):
            with pair() as (client, peer):
                send(peer, transcript=dict(status=dict(state="idle"), **extra))
                with self.assertRaises(runner.Failure):
                    client.start("previous")

    def test_malformed_frames_fail_without_echoing_response(self):
        with pair() as (client, peer):
            peer.sendall(struct.pack("<I", (16 << 20) + 1))
            with self.assertRaisesRegex(runner.Failure, "length"):
                list(client.changes())
            send(peer, rejected="sensitive text")
            with self.assertRaisesRegex(runner.Failure, "^command rejected$"):
                list(client.changes())

    def test_live_selection_mismatch_fails_before_prompt(self):
        options = [dict(category="model", kind=dict(current="a", choices=[
            dict(id="a", name="Provider · fast"), dict(id="b", name="slow")]))]
        self.assertTrue(runner.check_setting(options, "model", "fast"))
        self.assertFalse(runner.check_setting(options, "thought_level", "medium"))
        with self.assertRaises(runner.Failure):
            runner.check_setting(options, "model", "slow")

    def test_offline_only_without_explicit_live_inputs(self):
        parser = cli.parser(isolation.catalog())
        for flags in (["--task", "fix"], ["--live"], ["--allow-task-files"],
                      ["--model", "m"], ["--timeout", "nan"], ["--runs", "0"]):
            with self.assertRaises(ValueError):
                cli.validate(parser.parse_args(["--helper", "/bin/true", *flags]))
        cmd = isolation.sandbox([], False)
        self.assertIn("--unshare-all", cmd)
        self.assertNotIn("--share-net", cmd)
        self.assertNotIn(str(Path.home()), cmd)

    def test_private_disk_runs_have_separate_baselines(self):
        with tempfile.TemporaryDirectory() as scratch:
            cmd = isolation.sandbox([], False, scratch)
            self.assertNotIn("--share-net", cmd)
            self.assertIn(scratch, cmd)
            self.assertNotIn("--tmpfs", cmd)
            path = Path(scratch) / "old.json"
            path.write_text(json.dumps(dict(schema=cli.SCHEMA, platform=cli.platform.machine(),
                                            rows=[dict(storage="disk")])))
            self.assertEqual(cli.baseline_rows(path, True), [dict(storage="disk")])
            with self.assertRaises(ValueError):
                cli.baseline_rows(path, False)

    def test_fx_is_an_explicit_offline_custom_command(self):
        self.assertIsNone(cli.skip_reason("fx", set(), Path("/bin/fx"), "stream", False))
        self.assertIn("missing", cli.skip_reason("fx", set(), None, "long", False))
        self.assertEqual(fixture.configuration("fx", False)["wire"], "responses")
        args = cli.parser(["fx"]).parse_args(["--helper", "/bin/true", "--agent", "fx", "--live"])
        with self.assertRaisesRegex(ValueError, "offline benchmark"):
            cli.validate(args)
        with patch.object(isolation, "snapshot", return_value=(args.helper, "id")), \
                patch.object(isolation, "executable") as resolve:
            args.agent = None
            args.live = False
            self.assertEqual(list(cli.matrix(args, {"fx": ["fx"]}, set(), ".")), [])
            resolve.assert_not_called()

    def test_catalog_and_skips(self):
        catalog = isolation.catalog()
        self.assertTrue(set(fixture.CORE + cli.extra.AGENTS) <= catalog.keys())
        self.assertFalse(any("npx" in items for items in catalog.values()))
        self.assertEqual(catalog["antigravity"], ["agy"])
        self.assertEqual(catalog["lumen"], [])
        self.assertNotIn("moltis", catalog)
        self.assertEqual(isolation.canonical_agent("moltis"), "lumen")
        self.assertEqual(catalog["codex"], ["codex", "codex-acp"])
        self.assertEqual(catalog["omp"], ["omp"])
        for agent in catalog:
            self.assertTrue(cli.skip_reason(agent, set(), None, "stream", False))
            exe = Path("/bin") / agent
            self.assertIsNone(cli.skip_reason(agent, {agent}, exe, "startup", False))
            self.assertIsNone(cli.skip_reason(agent, {agent}, exe, "exact", True))

    def test_no_double_charging_cache_or_thought(self):
        tokens = dict(input=100, cached=50, output=20, thought=10)
        self.assertEqual(cli.estimate(tokens, (2, 1, 4)), 0.00033)
        self.assertIsNone(cli.estimate(dict(tokens, cached=None), (2, 1, 4)))

    def test_response_gate_and_token_contract(self):
        with fixture.provider("lumen", "stream", fixture.MODEL) as server:
            request = urllib.request.Request(server.url + "/responses", data=json.dumps(
                dict(model=fixture.MODEL, stream=True)).encode())
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with opener.open(request, timeout=3) as response:
                for line in response:
                    if line.startswith(b"data: ") and b"FirstFragment1." in line:
                        break
                else:
                    self.fail("no first delta")
                self.assertFalse(server.gate.is_set())
                server.gate.set()
                rest = response.read()
            self.assertIn(b"Finished1.", rest)
            self.assertIn(b'"total_tokens": 120', rest)
            self.assertEqual(server.count, 1)

    def test_bad_token_total_fails_even_after_successful_answer(self):
        def complete(args, agent, task, row, server, usage):
            server.count = 2
            row["expected"] = 1
            usage.append({"total": 120})

        with tempfile.TemporaryDirectory() as tmp, patch.object(
            runner, "HOME", Path(tmp) / "home"
        ), patch.object(runner, "WORK", Path(tmp) / "task"), patch.object(
            socket, "if_nameindex", return_value=[(1, "lo")]
        ), patch.object(runner, "exercise", complete):
            row = runner.run(SimpleNamespace(live=False), "codex", "tool")
        self.assertEqual(row["status"], "fail")
        self.assertEqual(row["expected_fixture_tokens"], 240)

    def test_text_only_grades_all_visible_prose_but_file_tasks_allow_progress(self):
        for files, expected in ((False, "extra proseKESTREL-731"), (True, "KESTREL-731")):
            with pair() as (client, peer):
                client.task_allows_tools = files
                entry(peer, 1, "agent", text="extra prose")
                entry(peer, 2, "thought", text="private")
                entry(peer, 3, "agent", text="KESTREL-731")
                entry(peer, 4, "turn", end="done")
                idle(peer)
                answer = client.prompt("hi", empty_row(), None, Mock(), False, [])
                self.assertEqual(answer, expected)

    def test_prompt_bounds_accumulated_bytes_and_calls(self):
        with pair() as (client, peer), patch.object(runner, "MAX_REPLY_BYTES", 3):
            entry(peer, 1, "agent", text="é")
            send(peer, change=dict(change="append", id=1, text="é"))
            with self.assertRaisesRegex(runner.Failure, "reply too large"):
                client.prompt("hi", empty_row(), None, Mock(), False, [])
        with pair() as (client, peer), patch.object(runner, "MAX_ENTRIES", 1):
            entry(peer, 1, "tool", call_id="one")
            entry(peer, 2, "tool", call_id="two")
            with self.assertRaisesRegex(runner.Failure, "tool calls"):
                client.prompt("hi", empty_row(), None, Mock(), False, [])

    def test_ranged_reads_require_exact_path_and_supported_arguments(self):
        with pair() as (client, peer):
            client.task_files = {"spans.py"}
            request = dict(id=1, options=[dict(kind="allow_once", id="ok")])
            for title in ('read_file {"limit":5,"path":"spans.py"}',
                          'read_file {"path":"spans.py","offset":1,"limit":2}'):
                client.approve(dict(request, title=title), False)
                self.assertEqual(read(peer)["option"], "ok")
            for title in ('read_file {"path":"../spans.py","limit":5}',
                          'read_file {"path":"other","offset":1}',
                          'read_file {"path":"other","path":"spans.py","limit":1}',
                          'read_file {"path":"spans.py","limit":true}',
                          'read_file {"path":"spans.py","limit":2001}',
                          'read_file {"path":"spans.py","offset":0}',
                          'read_file {"path":"spans.py","other":2}',
                          'edit_file {"path":"spans.py","offset":1}', 'read_file {'):
                with self.assertRaises(runner.Failure):
                    client.approve(dict(request, title=title), False)

    def test_usage_is_calibrated_per_prompt_before_aggregation(self):
        for task, totals, status in (("resume", [60, 180], "fail"), ("resume", [240, None], "fail"),
                                     ("resume", [120, None], "pass"), ("resume", [120, 120], "pass"),
                                     ("tool", [240], "pass"), ("cancel", [0, 120], "pass")):
            def complete(args, agent, task, row, server, usage):
                server.count = 2
                row["expected"] = len(totals)
                usage.extend(None if n is None else dict(total=n) for n in totals)

            with (
                self.subTest(task=task, totals=totals),
                tempfile.TemporaryDirectory() as tmp,
                patch.object(runner, "HOME", Path(tmp) / "home"),
                patch.object(runner, "WORK", Path(tmp) / "task"),
                patch.object(socket, "if_nameindex", return_value=[(1, "lo")]),
                patch.object(runner, "exercise", complete),
            ):
                row = runner.run(SimpleNamespace(live=False), "codex", task)
                self.assertEqual(row["status"], status)
                if None in totals:
                    self.assertIsNone(row["fixture_tokens"])

    def test_live_launch_identifies_external_adapters_for_pricing(self):
        args = cli.parser(["codex"]).parse_args(["--live", "--helper", "/bin/true", "--task", "exact",
                                                 "--agent", "codex", "--model", "m", "--reasoning", "low"])
        for program, adapter in (("codex", False), ("codex-acp", True)):
            with (
                patch.object(isolation, "executable", return_value=Path("/bin") / program),
                patch.object(isolation, "snapshot", return_value=(args.helper, "id")),
                patch.object(cli.live, "mounts", return_value=[]),
                patch("sys.stderr"),
                patch.object(isolation, "attempt", return_value={}) as launch,
            ):
                list(cli.matrix(args, {"codex": [program]}, {"codex"}, "."))
                self.assertIs(launch.call_args.kwargs["adapter"], adapter)
