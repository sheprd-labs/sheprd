"""Downloaded archives must be bounded and internally consistent."""
import gzip
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import archive, fixture, statistics_report


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.config = dict(schema=1, task="long", agents=["pi"], storage="disk", seed=22,
                           rounds=1, helper_sha256="a" * 64, binary_sha256={"pi": "b" * 64})
        self.trial = dict(agent="pi", run=1, position=1, boot="a", lane="offline", task="long",
                          storage="disk", helper="a" * 16, version="b" * 16, status="pass",
                          turns=100, requests=100, tool_calls=0, prompt_bytes=100, startup_ms=5,
                          elapsed_ms=200, expected_fixture_tokens=12000,
                          samples=[dict(first_ms=1, elapsed_ms=2, request_bytes=1) for _ in range(100)],
                          **fixture.configuration("pi", True))

    def write(self, *rows):
        with gzip.open(self.root / "trials.jsonl.gz", "wt") as raw:
            for row in rows:
                raw.write(json.dumps(row) + "\n")

    def test_configuration_rejected_before_opening_trials(self):
        path = self.root / "summary.json"
        for changes in (dict(rounds=10001), dict(rounds=True), dict(agents=[]),
                        dict(agents=["pi", "pi"]), dict(agents=["foreign"])):
            path.write_text(json.dumps(dict(complete=True, config=self.config | changes)))
            with self.assertRaisesRegex(ValueError, "configuration"):
                statistics_report.verify(self.root)
        path.write_bytes(b" " * (1 << 20) + b"x")
        with self.assertRaisesRegex(ValueError, "oversized"):
            statistics_report.verify(self.root)

    def test_decompression_and_trial_limits(self):
        self.write(self.trial, self.trial)
        with self.assertRaisesRegex(ValueError, "extra trial"):
            list(archive.trials(self.root, self.config))
        self.write(dict(self.trial, padding="x" * archive.MAX_LINE))
        with self.assertRaisesRegex(ValueError, "oversized"):
            list(archive.trials(self.root, self.config))
        self.write(self.trial)
        with patch.object(archive, "MAX_RAW", 100), self.assertRaisesRegex(ValueError, "oversized"):
            list(archive.trials(self.root, self.config))

    def test_invalid_nonmedian_measurements_and_usage(self):
        for change in (dict(first_ms=-999), dict(first_ms=3), dict(elapsed_ms=float("inf")),
                       dict(request_bytes=0), dict(request_bytes=True), dict(idle_mib=float("nan"))):
            samples = self.trial["samples"].copy()
            samples[7] = samples[7] | change
            self.write(dict(self.trial, samples=samples))
            with self.assertRaisesRegex(ValueError, "measurement"):
                list(archive.trials(self.root, self.config))
        for change in (dict(expected_fixture_tokens=4), dict(fixture_tokens={"total": 4})):
            self.write(self.trial | change)
            with self.assertRaisesRegex(ValueError, "turn data"):
                list(archive.trials(self.root, self.config))
