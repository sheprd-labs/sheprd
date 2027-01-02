"""Validate the shared offline Responses script and its Messages adapter."""
from io import BytesIO
import json
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import eval_harness as cli
from . import extra, fixture, report, runner


class SharedProviderTests(unittest.TestCase):
    def test_loopback_models(self):
        url = "http://127.0.0.1:8888/v1"
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            env = {}
            extra.setup("pi", home, env, url, responses=True)
            provider = json.loads((home / ".pi/agent/models.json").read_text())["providers"]["fixture"]
            self.assertEqual(provider["api"], "openai-responses")
            self.assertEqual(provider["baseUrl"], url)
            self.assertEqual(provider["models"], [{"id": fixture.MODEL}])
            extra.setup("opencode", home, env, url, responses=True)
            config = json.loads(env["OPENCODE_CONFIG_CONTENT"])
            self.assertEqual(config["enabled_providers"], ["openai"])
            self.assertEqual(config["provider"]["openai"]["options"]["baseURL"], url)
            self.assertEqual(config["model"], "openai/" + fixture.MODEL)
            with self.assertRaises(ValueError):
                extra.setup("pi", home, env, "https://example.org/v1", responses=True)

    def test_live_cannot_select_offline_fixture(self):
        options = cli.parser(["pi"]).parse_args(["--helper", "/bin/true", "--live", "--openai-fixture"])
        with self.assertRaisesRegex(ValueError, "offline only"):
            cli.validate(options)

    def test_direct_and_adapted_replies_share_the_gate(self):
        for agent in (*fixture.CORE, *extra.AGENTS):
            with self.subTest(agent=agent):
                config = fixture.configuration(agent, True)
                adapted = agent == "claude"
                self.assertEqual(config["wire"], "messages-adapter" if adapted else "responses")
                handler = Mock(wfile=BytesIO(), path="/v1/messages" if adapted else "/v1/responses")
                handler.server.wire = config["wire"]
                handler.server.count = 1
                body = dict(model=config["model"], stream=True, messages=[{"role": "user"}])
                gate = Mock()

                def unlock(timeout):
                    sent = handler.wfile.getvalue()
                    self.assertIn(b"head-123", sent)
                    self.assertNotIn(b"tail-456", sent)
                    return True

                gate.wait.side_effect = unlock
                fixture.responses(handler, body, "head-123", "tail-456", gate, False)
                gate.wait.assert_called_once()
                frames = handler.wfile.getvalue()
                self.assertIn(b"tail-456", frames)
                self.assertIn(b'"output_tokens": 20', frames)
                self.assertIn(b"message_stop" if adapted else b"response.completed", frames)
                handler.path = "/v1/chat/completions"
                with self.assertRaises(ValueError):
                    fixture.responses(handler, body, "a", "b", gate, False)

    def test_claude_gets_only_the_requested_read(self):
        handler = Mock(wfile=BytesIO(), path="/v1/messages")
        handler.server.wire = "messages-adapter"
        handler.server.agent = "claude"
        handler.server.count = 1
        body = dict(model=extra.MODELS["claude"], stream=True, messages=[{"role": "user"}],
                    tools=[{"name": "Read"}, {"name": "exec_command"}])
        fixture.responses(handler, body, "", "", Mock(), True)
        frames = handler.wfile.getvalue()
        for part in (b"call_read", b"Read", b"file_path", b"note.txt", b"tool_use"):
            self.assertIn(part, frames)
        self.assertNotIn(b"exec_command", frames)
        with self.assertRaises(ValueError):
            fixture.read_call("pi", [{"name": "exec_command"}])

    def test_baselines_do_not_cross_wire_formats(self):
        row = dict(agent="claude", model="same", task="stream", lane="offline",
                   status="pass", startup_ms=5, elapsed_ms=30)
        text = report.markdown([dict(row, wire="messages-adapter")], [dict(row, wire="messages")])
        self.assertIn("messages-adapter", text)
        self.assertIn("No comparable baseline", text)


class ResumeTests(unittest.TestCase):
    def test_requires_full_structured_assistant_history(self):
        first, tail = fixture.fragments(1)
        for wire in ("responses", "messages", "messages-adapter"):
            key, kind = ("input", "output_text") if wire == "responses" else ("messages", "text")
            answer = dict(role="assistant", content=[dict(type=kind, text=first),
                                                     dict(type=kind, text=tail)])
            self.assertTrue(fixture.has_prior_answer({key: [answer]}, wire))
            self.assertTrue(fixture.has_prior_answer({key: [dict(answer, content=first + tail)]}, wire))
            for bad in (dict(answer, role="user"), dict(answer, content=first),
                        dict(answer, content=[], metadata=first + tail),
                        dict(answer, content=[dict(type="tool_result", text=first + tail)])):
                self.assertFalse(fixture.has_prior_answer({key: [bad]}, wire))

    def test_drains_all_groups_in_only_the_previous_session(self):
        paths = [Path(f"/proc/{pid}") for pid in (10, 11, 12)]
        with (patch.object(Path, "glob", side_effect=[paths, []]),
              patch.object(runner.os, "getsid", side_effect=[999, 42, 42]),
              patch.object(runner.os, "pidfd_open", side_effect=[20, 21, 22]),
              patch.object(runner.os, "close") as close,
              patch.object(runner.signal, "pidfd_send_signal") as send,
              patch.object(runner.select, "poll") as poll):
            poll.return_value.poll.side_effect = [[], [(22, 1)], [(21, 1)], []]
            runner.stop_session_agents(42)
            self.assertCountEqual([c.args for c in send.call_args_list],
                                  [(21, signal.SIGTERM), (22, signal.SIGTERM)])
            self.assertCountEqual([c.args[0] for c in close.call_args_list], [20, 21, 22])

    @unittest.skipUnless(sys.platform == "linux", "requires Linux pidfds")
    def test_non_codex_writer_releases_lock_before_resume(self):
        import fcntl
        program = """
import fcntl, sys
with open("lock", "w") as f:
    fcntl.flock(f, fcntl.LOCK_EX)
    print("locked", flush=True)
    sys.stdin.readline()
"""
        with tempfile.TemporaryDirectory() as tmp, subprocess.Popen(
            [sys.executable, "-IS", "-c", program], cwd=tmp, env={"HOME": tmp},
            start_new_session=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        ) as writer:
            try:
                self.assertTrue(runner.select.select([writer.stdout], [], [], 3)[0])
                self.assertEqual(writer.stdout.readline(), b"locked\n")
                with patch.object(Path, "glob", return_value=[Path("/proc") / str(writer.pid)]):
                    runner.stop_session_agents(writer.pid)
                with (Path(tmp) / "lock").open() as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            finally:
                writer.stdin.close()
                writer.wait(timeout=3)
