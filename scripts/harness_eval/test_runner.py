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
            result = client.prompt("hi", row, server, Mock(), False)
            self.assertEqual(result, ("firstlast", {"total": 9}))
            self.assertTrue(server.gate.is_set())
            self.assertEqual(row["tool_calls"], 1)
            self.assertNotIn("private", json.dumps(row))

    def test_thought_alone_never_opens_the_gate(self):
        with pair() as (client, peer):
            entry(peer, 1, "thought", text="token")
            idle(peer)
            server = fake_server()
            row = empty_row()
            with self.assertRaisesRegex(runner.Failure, "no visible"):
                client.prompt("hi", row, server, Mock(), False)
            self.assertNotIn("first_ms", row)
            self.assertFalse(server.gate.is_set())

    def test_cancellation_requires_cancelled_end(self):
        with pair() as (client, peer):
            entry(peer, 2, "agent", text="partial")
            entry(peer, 3, "turn", end="done")
            idle(peer)
            with self.assertRaisesRegex(runner.Failure, "outcome"):
                client.prompt("hi", empty_row(), fake_server(), Mock(), True)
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
        def complete(args, agent, task, row, server):
            server.count = 2
            row["expected"] = 1
            row["fixture_tokens"] = {"total": 120}

        with tempfile.TemporaryDirectory() as tmp, patch.object(
            runner, "HOME", Path(tmp) / "home"
        ), patch.object(runner, "WORK", Path(tmp) / "task"), patch.object(
            socket, "if_nameindex", return_value=[(1, "lo")]
        ), patch.object(runner, "exercise", complete):
            row = runner.run(SimpleNamespace(live=False), "codex", "tool")
        self.assertEqual(row["status"], "fail")
        self.assertEqual(row["expected_fixture_tokens"], 240)
