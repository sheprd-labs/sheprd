"""No agent, credentials or network. Only private test subprocesses."""

from contextlib import contextmanager
import json
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

from . import resources, statistics_report


# A child launched off the main thread won't appear in task/PID/children.
_PARENT = """
import subprocess, sys, threading

def run():
    print("ready", flush=True)
    if not sys.stdin.readline():
        return
    with subprocess.Popen([sys.executable, "-IS", "-c", sys.argv[1]]) as child:
        child.wait(timeout=8)
    print("idle", flush=True)
    sys.stdin.readline()

worker = threading.Thread(target=run)
worker.start()
worker.join()
"""
_CHILD = """
import sys, time
data = bytearray(24 << 20)
with open("scratch", "wb") as f:
    f.write(data[:65536])
until = time.process_time() + 0.05
while time.process_time() < until:
    pass
print("stream", flush=True)
sys.stdin.readline()
"""


@contextmanager
def _process():
    with tempfile.TemporaryDirectory() as tmp, subprocess.Popen(
        [sys.executable, "-IS", "-c", _PARENT, _CHILD], env={"HOME": tmp}, cwd=tmp,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    ) as proc:
        try:
            yield proc
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()


def _phase(proc, name):
    if name != "ready":
        proc.stdin.write("\n")
        proc.stdin.flush()
    if not select.select([proc.stdout], [], [], 4)[0] or proc.stdout.readline().strip() != name:
        raise AssertionError(f"did not reach {name}")


class ResourcesTests(unittest.TestCase):
    def test_swap_requires_complete_observations_for_eligibility(self):
        for values, expected in (([False, None], None), ([None, False], None),
                                 ([False, True, None], True), ([False, False], False)):
            monitor = resources.Monitor(1)
            monitor._started = 1
            samples = [(dict(pss=1, swapped=value), {}) for value in values]
            with patch.object(resources, "_tree", side_effect=samples):
                for _ in values[:-1]:
                    monitor.mark("ready")
                result = monitor.result()
            self.assertIs(result["swapped"], expected)
            row = dict(resources=result, status="pass", startup_ms=0, elapsed_ms=100,
                       samples=[dict(first_ms=1, elapsed_ms=1)] * 100)
            self.assertEqual(statistics_report.flatten(row)["eligible"], expected is False)

    def test_stream_request_does_not_wait_for_sampling(self):
        from .test_runner import empty_row, entry, idle, pair
        entered, release = threading.Event(), threading.Event()

        def sample(*args):
            entered.set()
            release.wait(3)
            return None

        with (
            pair() as (client, peer),
            patch.object(resources, "_stat", return_value=(0, 1)),
            patch.object(resources, "_tree", side_effect=sample),
            patch.object(sys, "platform", "linux"),
            resources.Monitor(1) as monitor,
        ):
            try:
                self.assertTrue(entered.wait(1))
                entry(peer, 1, "agent", text="done")
                entry(peer, 2, "turn", end="done")
                idle(peer)
                self.assertEqual(client.prompt("hi", empty_row(), None, monitor, False, []), "done")
            finally:
                release.set()

    def test_missing_process(self):
        with resources.Monitor(2**32) as monitor:
            monitor.mark("ready")
            result = monitor.result()
        self.assertTrue(all(value is None for value in result.values()))
        self.assertEqual(json.loads(json.dumps(result)), result)

    def test_without_linux_proc(self):
        with patch.object(sys, "platform", "darwin"), resources.Monitor(123) as monitor:
            monitor.mark("idle")
            self.assertIsNone(monitor.result()["idle_mib"])

    @unittest.skipUnless(sys.platform == "linux", "requires Linux procfs")
    def test_marks_and_waited_child(self):
        with _process() as proc, resources.Monitor(proc.pid) as monitor:
            _phase(proc, "ready")
            monitor.mark("ready")
            ready = monitor.result()
            self.assertIsNone(ready["stream_mib"])
            self.assertIsNone(ready["idle_mib"])
            _phase(proc, "stream")
            monitor.mark("stream")
            busy = monitor.result()
            _phase(proc, "idle")
            monitor.mark("idle")
            result = monitor.result()

        self.assertEqual(result["ready_mib"], ready["ready_mib"])
        self.assertGreater(result["stream_mib"], result["ready_mib"] + 16)
        self.assertGreater(result["stream_mib"], result["idle_mib"] + 16)
        self.assertGreaterEqual(result["peak_mib"], result["stream_mib"])
        self.assertGreater(result["anon_mib"], 16)
        self.assertGreaterEqual(busy["cpu_ms"], ready["cpu_ms"] + 30)
        self.assertGreaterEqual(result["cpu_ms"], busy["cpu_ms"])
        self.assertGreater(result["context_switches"], ready["context_switches"])
        for key in ("write_bytes", "read_bytes", "context_switches"):
            self.assertGreaterEqual(result[key], busy[key])
        # scratch may live on tmpfs, in which case storage writes are zero.
        self.assertEqual(result["write_bytes"], busy["write_bytes"])
        self.assertEqual(json.loads(json.dumps(result)), result)

    @unittest.skipUnless(sys.platform == "linux", "requires Linux procfs")
    def test_background_sample_between_marks_and_shutdown(self):
        sampled = threading.Event()
        original = resources._tree

        def observe(pid, started):
            sample = original(pid, started)
            if (threading.current_thread() is not threading.main_thread() and sample
                    and (sample[0]["anon"] or 0) > 16384):
                sampled.set()
            return sample

        with _process() as proc, patch.object(resources, "_tree", observe):
            _phase(proc, "ready")
            with resources.Monitor(proc.pid) as monitor:
                monitor.mark("ready")
                _phase(proc, "stream")
                self.assertTrue(sampled.wait(3))
                _phase(proc, "idle")
                monitor.mark("idle")
                result = monitor.result()
            self.assertFalse(monitor._worker.is_alive())
            self.assertIsNone(result["stream_mib"])
            self.assertGreater(result["peak_mib"], result["idle_mib"] + 16)

    @unittest.skipUnless(sys.platform == "linux", "requires Linux procfs")
    def test_caps_and_pid_reuse_discard_incomplete_trees(self):
        with _process() as proc:
            _phase(proc, "ready")
            started = resources._stat(proc.pid)[1]
            self.assertIsNone(resources._tree(proc.pid, started + 1))
            with patch.object(resources, "_MAX_THREADS", 1):
                self.assertIsNone(resources._tree(proc.pid, started))
            _phase(proc, "stream")
            with patch.object(resources, "_MAX_PROCESSES", 1):
                self.assertIsNone(resources._tree(proc.pid, started))

    def test_partial_counters_swap_and_repeated_marks(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(resources, "_PROC", Path(tmp)):
            root = Path(tmp) / "123"
            thread = root / "task" / "123"
            thread.mkdir(parents=True)
            (thread / "children").write_bytes(b"")
            (thread / "status").write_bytes(
                b"voluntary_ctxt_switches: 12\nnonvoluntary_ctxt_switches: 3\n")
            (root / "stat").write_bytes(
                b"123 (odd ) name) S 1 0 0 0 0 0 0 0 0 0 1 2 0 1 0 0 1 0 12345\n")
            (root / "io").write_bytes(b"write_bytes: 16\n")
            memory = root / "smaps_rollup"
            memory.write_bytes(b"Pss: 4096 kB\nSwapPss: 128 kB\n")
            monitor = resources.Monitor(123)
            monitor._started = 12345
            monitor._hz = 100
            monitor.mark("stream")
            monitor.mark("idle")
            memory.write_bytes(b"Pss: 1024 kB\nSwapPss: 0 kB\n")
            monitor.mark("idle")
            monitor.mark("stream")
            result = monitor.result()
            (thread / "children").unlink()
            monitor.mark("idle")
            self.assertIsNone(monitor.result()["idle_mib"])
            self.assertEqual(monitor.result()["peak_mib"], 4)
        self.assertEqual(result["stream_mib"], 4)
        self.assertEqual(result["peak_mib"], 4)
        self.assertEqual(result["idle_mib"], 1)
        self.assertEqual(result["swap_mib"], 0.125)
        self.assertTrue(result["swapped"])
        self.assertIsNone(result["anon_mib"])
        self.assertIsNone(result["read_bytes"])
        self.assertEqual(result["cpu_ms"], 40)
        self.assertEqual(result["write_bytes"], 16)
        self.assertEqual(result["context_switches"], 15)


if __name__ == "__main__":
    unittest.main()
