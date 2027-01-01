"""Check offline configuration and wire ordering without launching a process."""

from io import BytesIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock

from . import extra


URL = "http://127.0.0.1:8123/v1"


class ConfigurationTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.env = {"HOME": tmp.name}

    def test_native_mounts(self):
        for agent in extra.AGENTS:
            binary = self.home / agent
            binary.touch()
            self.assertEqual(extra.mounts(agent, binary), [(binary, f"/bench/bin/{agent}")])

    def test_mise_opencode_shim_mounts_only_native_executable(self):
        modules = self.home / "node_modules"
        shim = modules / ".bin/opencode"
        shim.parent.mkdir(parents=True)
        shim.touch()
        binary = modules / "@opencode/cli/bin/opencode.exe"
        binary.parent.mkdir(parents=True)
        binary.touch()
        self.assertEqual(extra.mounts("opencode", shim), [(binary, "/bench/bin/opencode")])

    def test_reject_non_fixture_url(self):
        with self.assertRaises(ValueError):
            extra.setup("claude", self.home, self.env, "http://127.0.0.1:80@example.org/v1")

    def test_fx_uses_local_responses_without_credentials(self):
        extra.setup("fx", self.home, self.env, URL)
        config = json.loads((self.home / ".fx/settings.json").read_text())
        provider = config["providers"][config["provider"]]
        self.assertEqual(provider["protocol"], "openai-responses")
        self.assertEqual(provider["base_url"], URL)
        self.assertEqual(provider["auth"], {"type": "none"})
        self.assertIn(extra.MODEL, provider["model_metadata"])
        self.assertEqual(config["permission_mode"], "ask")
        self.assertFalse(config["auto_upgrade"])
        with self.assertRaises(ValueError):
            extra.setup("fx", self.home, self.env, "https://example.com/v1")

    def test_claude(self):
        self.assertEqual(extra.setup("claude", self.home, self.env, URL), [])
        self.assertEqual(self.env["ANTHROPIC_MODEL"], extra.MODELS["claude"])
        self.assertEqual(self.env["ANTHROPIC_BASE_URL"] + "/v1", URL)

    def test_pi(self):
        self.assertEqual(extra.setup("pi", self.home, self.env, URL), [])
        directory = self.home / ".pi/agent"
        settings = json.loads((directory / "settings.json").read_text())
        providers = json.loads((directory / "models.json").read_text())["providers"]
        provider = providers[settings["defaultProvider"]]
        self.assertEqual(provider["api"], "anthropic-messages")
        self.assertEqual(provider["baseUrl"] + "/v1", URL)
        self.assertEqual(settings["defaultModel"], extra.MODELS["pi"])
        self.assertIn(settings["defaultModel"], [model["id"] for model in provider["models"]])

    def test_opencode(self):
        self.assertEqual(extra.setup("opencode", self.home, self.env, URL), [])
        config = json.loads(self.env["OPENCODE_CONFIG_CONTENT"])
        self.assertEqual(config["model"], "anthropic/" + extra.MODELS["opencode"])
        self.assertEqual(config["provider"]["anthropic"]["options"]["baseURL"], URL)
        self.assertTrue(config["agent"]["title"]["disable"])


class MessagesTests(unittest.TestCase):
    def setUp(self):
        self.handler = Mock(path="/v1/messages?beta=true", wfile=BytesIO())
        self.data = dict(model=extra.MODELS["pi"], stream=True,
                         messages=[dict(role="user", content="Hello")])
        self.gate = Mock()

    def events(self):
        events = []
        for frame in self.handler.wfile.getvalue().decode().split("\n\n")[:-1]:
            event, data = frame.splitlines()
            payload = json.loads(data.removeprefix("data: "))
            self.assertEqual(event, "event: " + payload["type"])
            events.append(payload)
        return events

    def test_stream(self):
        first, tail = "☀\n", ' "tail"'

        def release(timeout):
            self.assertEqual(timeout, 30)
            events = self.events()
            self.assertEqual([e["type"] for e in events],
                             ["message_start", "content_block_start", "content_block_delta"])
            self.assertEqual(events[-1]["delta"]["text"], first)
            return True

        self.gate.wait.side_effect = release
        self.assertTrue(extra.respond(self.handler, self.data, first, tail, self.gate))
        self.gate.wait.assert_called_once()
        self.handler.send_response.assert_called_once_with(200)
        self.handler.send_header.assert_called_with("Content-Type", "text/event-stream")
        events = self.events()
        self.assertEqual(events[0]["message"]["model"], self.data["model"])
        self.assertEqual([e["type"] for e in events[3:]], [
            "content_block_delta", "content_block_stop", "message_delta", "message_stop",
        ])
        self.assertEqual(events[3]["delta"]["text"], tail)
        self.assertEqual(events[-2]["delta"]["stop_reason"], "end_turn")

    def test_timeout_withholds_tail_and_completion(self):
        self.handler.path = "/v1/messages"
        self.gate.wait.return_value = False
        self.assertTrue(extra.respond(self.handler, self.data, "first", "tail", self.gate))
        self.gate.wait.assert_called_once_with(30)
        self.assertEqual(self.events()[-1]["delta"]["text"], "first")

    def test_unhandled_requests_leave_response_untouched(self):
        for changed in (dict(stream=False), dict(model="other"), dict(messages=[])):
            self.assertFalse(extra.respond(self.handler, self.data | changed, "a", "b", self.gate))
        self.handler.path = "/v1/messages/count_tokens"
        self.assertFalse(extra.respond(self.handler, self.data, "a", "b", self.gate))
        self.handler.send_response.assert_not_called()
        self.gate.wait.assert_not_called()

    def test_one_read_with_agent_specific_arguments(self):
        for agent, name, key in (("claude", "Read", "file_path"), ("pi", "read", "path"),
                                 ("opencode", "read", "path")):
            with self.subTest(agent=agent):
                self.handler.wfile = BytesIO()
                data = dict(self.data, model=extra.MODELS[agent],
                            tools=[dict(name="write"), dict(name=name)])
                self.assertTrue(extra.read_tool(self.handler, data, agent))
                events = self.events()
                self.assertEqual([e["type"] for e in events], [
                    "message_start", "content_block_start", "content_block_delta",
                    "content_block_stop", "message_delta", "message_stop",
                ])
                self.assertEqual(events[1]["content_block"],
                                 dict(type="tool_use", name=name, id="call_read", input={}))
                self.assertEqual(events[2]["delta"]["type"], "input_json_delta")
                args = json.loads(events[2]["delta"]["partial_json"])
                self.assertEqual(args, {key: "note.txt"})
                self.assertEqual(events[-2]["delta"]["stop_reason"], "tool_use")

    def test_no_fallback_to_unrelated_tools(self):
        self.data["tools"] = [dict(name="Bash"), dict(name="Write")]
        self.assertFalse(extra.read_tool(self.handler, self.data, "claude"))
        self.handler.send_response.assert_not_called()
