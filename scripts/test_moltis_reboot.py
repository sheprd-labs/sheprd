"""Deterministic frame ordering tests for the isolated reboot fixture."""

from pathlib import Path
import runpy
import unittest

Channel = runpy.run_path(str(Path(__file__).with_name("test-moltis-reboot.py")))["Channel"]


class Replay(Channel):
    def __init__(self, *frames):
        self.frames = iter(frames)

    def send(self, **frame):
        self.token = frame["id"]

    def read(self):
        frame = next(self.frames)
        if frame["type"] == "reply":
            frame["id"] = self.token
        return frame


def event(seq, state):
    return dict(type="event", seq=seq, kind=dict(
        event="chat_upserted", thread_id="chat", run_state=state))


def reply(seq, state):
    snapshot = dict(seq=seq, chats=[dict(thread_id="chat", run_state=state)])
    return dict(type="reply", result={"Ok": snapshot})


class StateTests(unittest.TestCase):
    def test_newer_event_precedes_snapshot(self):
        channel = Replay(event(2, "blocked"), reply(1, "working"))
        chat = channel.state("chat", lambda c: c["run_state"] == "blocked")
        self.assertEqual(chat["run_state"], "blocked")

    def test_newer_snapshot_supersedes_buffered_event(self):
        channel = Replay(event(1, "working"), reply(2, "idle"))
        self.assertEqual(channel.state("chat", lambda _: True)["run_state"], "idle")

    def test_stale_event_after_reply_cannot_satisfy_wait(self):
        channel = Replay(reply(2, "working"), event(1, "blocked"), event(3, "idle"))
        chat = channel.state("chat", lambda c: c["run_state"] != "working")
        self.assertEqual(chat["run_state"], "idle")


if __name__ == "__main__":
    unittest.main()
