"""Validate the shared offline Responses script and its Messages adapter."""
from io import BytesIO
import json
from pathlib import Path
import signal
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
    def test_stop_only_codex_from_the_previous_session(self):
        paths = [Path(f"/proc/{pid}/exe") for pid in (10, 11, 12)]
        with (patch.object(Path, "glob", return_value=paths),
              patch.object(Path, "readlink", side_effect=[Path("/usr/bin/other"), Path("/bench/bin/codex")]),
              patch.object(runner.os, "getsid", side_effect=[999, 42, 42]),
              patch.object(runner.os, "pidfd_open", side_effect=[20, 21, 22]),
              patch.object(runner.os, "close") as close,
              patch.object(runner.signal, "pidfd_send_signal") as send,
              patch.object(runner.select, "poll") as poll):
            runner.stop_session_writer(42)
            send.assert_called_once_with(22, signal.SIGTERM)
            poll.return_value.poll.assert_called_once()
            self.assertEqual([c.args[0] for c in close.call_args_list], [20, 21, 22])
