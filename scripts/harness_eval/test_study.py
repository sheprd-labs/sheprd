import csv
import gzip
import json
import sqlite3
import tempfile
import unittest
from collections import Counter
from contextlib import closing, redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
from unittest.mock import patch

import eval_harness as cli
from . import statistics_report as report, study

AGENTS = ["lumen", "pi", "codex", "claude", "opencode", "fx"]


def arguments(*flags):
    return cli.parser(AGENTS).parse_args(["--helper", "/bin/true", *flags])


def result():
    return dict(status="pass", requests=100, turns=100, tool_calls=0, startup_ms=20,
                elapsed_ms=4954, samples=[dict(first_ms=2, elapsed_ms=4, idle_mib=10)]
                + [dict(first_ms=n, elapsed_ms=n, idle_mib=n) for n in range(1, 100)],
                resources=dict(swapped=False, idle_mib=96, read_bytes=0, write_bytes=1024))


class StudyTests(unittest.TestCase):
    def test_offline_only(self):
        flags = ["--agent", "lumen", "--study", "sample"]
        for extra in (["--live"], ["--task", "tool"], ["--json", "file"], ["--list"],
                      ["--runs", "10001"], ["--batch-rounds", "0"], ["--batch-rounds", "2"],
                      ["--agent", "lumen"], ["--live-env", "secrets"]):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                cli.validate(arguments(*flags, *extra))
        for extra in (["--seed", "5"], ["--runs", "101"], ["--study", "x"]):
            with self.assertRaises(ValueError):
                cli.validate(arguments(*extra))
        args = arguments(*flags, "--runs", "10000")
        with patch("eval_harness.shutil.which", return_value="bwrap"), \
                patch("eval_harness.platform.system", return_value="Linux"):
            cli.validate(args)
        self.assertTrue(args.openai_fixture)
        self.assertFalse(args.live)

    def test_balanced_rounds(self):
        plan = list(study.schedule(AGENTS, 1000, 377))
        self.assertEqual(plan, list(study.schedule(AGENTS, 1000, 377)))
        self.assertNotEqual(plan, list(study.schedule(AGENTS, 1000, 378)))
        self.assertEqual(Counter((r, a) for r, _, a in plan),
                         Counter((r, a) for r in range(1, 1001) for a in AGENTS))
        positions = Counter((p, a) for _, p, a in plan)
        self.assertLessEqual(max(positions.values()) - min(positions.values()), 1)

    def test_resume_across_failure_and_interruption(self):
        args = arguments("--study", "x", "--agent", "lumen", "--agent", "pi",
                         "--runs", "2", "--batch-rounds", "1")
        study.validate(args)
        config = dict(rounds=2, seed=42, agents=args.agent, helper_sha256="abc",
                      binary_sha256=dict(pi="def", lumen="abc"), storage="disk")
        with closing(sqlite3.connect(":memory:")) as db, redirect_stderr(StringIO()), \
                patch.object(study.isolation, "attempt") as attempt:
            attempt.side_effect = [dict(status="fail", reason="timeout"), KeyboardInterrupt,
                                   result(), dict(result(), requests=101), result()]
            mounts = dict.fromkeys(args.agent)
            with self.assertRaises(KeyboardInterrupt):
                study.collect(args, config, mounts, db)
            self.assertEqual(study.initialize(db, config), 1)
            with self.assertRaisesRegex(ValueError, "mismatch"):
                study.initialize(db, dict(config, helper_sha256="changed"))
            self.assertFalse(study.collect(args, config, mounts, db))
            self.assertTrue(study.collect(args, config, mounts, db))
            self.assertTrue(study.collect(args, config, mounts, db))
            self.assertEqual(attempt.call_count, 5)
            trials = list(study.rows(db))
            self.assertEqual([r["status"] for r in trials], ["fail", "pass", "fail", "pass"])
            self.assertEqual([r["agent"] for r in trials],
                             [a for _, _, a in study.schedule(args.agent, 2, 42)])
            db.execute("DELETE FROM trials WHERE id=2")
            db.commit()
            with self.assertRaisesRegex(ValueError, "contiguous"):
                study.initialize(db, config)

    def test_flatten_separates_launch_warm_turns_and_memory(self):
        row = report.flatten(result())
        self.assertEqual(row["total_ms"], 4974)
        self.assertEqual(row["first_text_ms"], 2)
        self.assertEqual(row["first_turn_ms"], 4)
        self.assertEqual(row["warm_turn_ms"], 50)
        self.assertEqual(row["warm_first_text_ms"], 50)
        self.assertEqual(row["growth_mib"], 89)
        self.assertEqual(row["read_bytes"], 0)
        self.assertEqual(row["write_bytes"], 1024)
        self.assertIsNone(row["cpu_ms"])
        self.assertFalse(report.flatten(dict(result(), resources={}))["eligible"])

    def test_bootstrap_resamples_whole_boots(self):
        self.assertIsNone(report.boot_interval([("one", x) for x in range(50)], 1))
        pairs = [("one", 10)] * 200 + [("two", 50)] * 200
        self.assertEqual(report.boot_interval(pairs, 1, 500), [10, 50])
        self.assertEqual(report.summary(range(1, 101)),
                         dict(n=100, median=50.5, p95=95, p99=99))

    def test_paired_comparisons_require_same_round_and_boot(self):
        config = dict(seed=42, agents=["lumen", "pi"])
        rows = [dict(report.flatten(result()), agent=agent, boot=boot, run=run, total_ms=t)
                for agent, boot, run, t in [("lumen", "a", 1, 100), ("pi", "a", 1, 95),
                                            ("pi", "b", 2, 200), ("lumen", "a", 2, 200)]]
        rows.append(dict(rows[1], run=3, eligible=False, swapped=True))
        rows.append(dict(rows[1], run=4, eligible=False, status="fail", reason="timeout"))
        pi = report.statistics(config, rows)["pi"]
        self.assertEqual(pi["attempts"], 4)
        self.assertEqual(pi["eligible"], 2)
        self.assertEqual(pi["swapped"], 1)
        self.assertEqual(pi["failure_rate"], .25)
        self.assertEqual(pi["paired_difference_ms"],
                         dict(n=1, reference="lumen", median=-5, median_ci95=None))

    def test_export_keeps_failures_and_marks_incomplete(self):
        config = dict(agents=["pi"], storage="disk", seed=22, rounds=2)
        with tempfile.TemporaryDirectory() as tmp, closing(sqlite3.connect(":memory:")) as db, \
                redirect_stdout(StringIO()):
            out = Path(tmp)
            study.initialize(db, config)
            trial = dict(agent="pi", run=1, position=1, boot="a", status="fail", reason="error")
            study.record(db, 1, trial)
            self.assertEqual(report.export(db, out), 1)
            self.assertIn("Partial study", (out / "summary.md").read_text())
            study.record(db, 2, dict(result(), agent="pi", run=2, position=1, boot="a"))
            self.assertEqual(report.export(db, out), 1)
            data = json.loads((out / "summary.json").read_text())
            self.assertTrue(data["complete"])
            self.assertEqual(data["agents"]["pi"]["failures"], 1)
            with gzip.open(out / "trials.jsonl.gz", "rt") as file:
                self.assertEqual(json.loads(next(file)), trial)
            with (out / "runs.csv").open() as file:
                self.assertEqual([r["status"] for r in csv.DictReader(file)], ["fail", "pass"])

    def test_verify_portable_files_without_database(self):
        config = dict(schema=1, task="long", agents=["pi"], storage="disk", seed=22, rounds=2,
                      helper_sha256="a" * 64, binary_sha256={"pi": "b" * 64})
        base = dict(agent="pi", position=1, boot="a", lane="offline", storage="disk", task="long",
                    helper="a" * 16, version="b" * 16, **study.fixture.configuration("pi", True))
        passed = dict(result(), **base, run=1, prompt_bytes=100, expected_fixture_tokens=12000)
        for sample in passed["samples"]:
            sample["request_bytes"] = 1
        failure = dict(base, run=2, status="fail", reason="timeout")
        with tempfile.TemporaryDirectory() as tmp, redirect_stdout(StringIO()):
            out = Path(tmp)
            with closing(sqlite3.connect(":memory:")) as db:
                study.initialize(db, config)
                study.record(db, 1, passed)
                study.record(db, 2, failure)
                self.assertEqual(report.export(db, out), 1)
            report.verify(out)
            for filename in ("summary.md", "runs.csv", "summary.json", "index.html"):
                path = out / filename
                previous = path.read_text()
                path.write_text(previous.replace("timeout", "changed") if filename.endswith("json")
                                else previous + "extra\n")
                with self.assertRaises(ValueError):
                    report.verify(out)
                path.write_text(previous)
            for trials in ([passed], [failure, passed], [dict(passed, version="other"), failure],
                           [dict(passed, elapsed_ms=42), failure], [dict(passed, prompt_bytes=0), failure]):
                with gzip.open(out / "trials.jsonl.gz", "wt") as raw:
                    raw.writelines(json.dumps(row) + "\n" for row in trials)
                with self.assertRaises(ValueError):
                    report.verify(out)

    def test_fixed_prefix_keeps_failed_rounds_and_does_not_modify_journal(self):
        config = dict(agents=["pi"], storage="disk", seed=22, rounds=1000)
        with tempfile.TemporaryDirectory() as tmp, closing(sqlite3.connect(":memory:")) as db, \
                redirect_stdout(StringIO()):
            out = Path(tmp)
            study.initialize(db, config)
            for i in range(1, 4):
                row = dict(agent="pi", run=i, position=1, boot="a")
                if i == 2:
                    row.update(status="fail", reason="timeout")
                else:
                    row.update(result())
                study.record(db, i, row)
            with self.assertRaises(ValueError):
                report.export(db, out, 1001)
            self.assertEqual(report.export(db, out, 4), 1)
            self.assertFalse(json.loads((out / "summary.json").read_text())["complete"])
            self.assertEqual(report.export(db, out, 2), 1)
            data = json.loads((out / "summary.json").read_text())
            self.assertTrue(data["complete"])
            self.assertEqual(data["config"]["scheduled_rounds"], 1000)
            self.assertEqual(data["agents"]["pi"]["failures"], 1)
            html = (out / "index.html").read_text()
            payload = json.loads(html.split('id="study">')[1].split("</script>")[0])
            self.assertEqual(payload["agents"]["pi"]["series"]["idle_mib"], [96, None])
            self.assertEqual(payload["agents"]["pi"]["growth"]["n"], 1)
            self.assertIn("Less is better", html)
            self.assertEqual(study.initialize(db, config), 3)

    def test_driver_resumes_from_disk_and_rejects_drift(self):
        with tempfile.TemporaryDirectory() as tmp, redirect_stdout(StringIO()), \
                redirect_stderr(StringIO()), patch.object(study.isolation, "attempt") as attempt:
            path = Path(tmp)
            args = arguments("--study", tmp, "--agent", "lumen", "--runs", "2",
                             "--batch-rounds", "1", "--seed", "1")
            study.validate(args)
            attempt.return_value = result()
            self.assertEqual(study.run(args, {"lumen": []}, {"lumen"}), 0)
            self.assertFalse((path / "summary.json").exists())
            args.seed = 2
            with self.assertRaisesRegex(ValueError, "mismatch"):
                study.run(args, {"lumen": []}, {"lumen"})
            args.seed = 1
            self.assertEqual(study.run(args, {"lumen": []}, {"lumen"}), 0)
            self.assertEqual(study.run(args, {"lumen": []}, {"lumen"}), 0)
            self.assertEqual(attempt.call_count, 2)
            data = json.loads((path / "summary.json").read_text())
            self.assertTrue(data["complete"])
            self.assertEqual(data["agents"]["lumen"]["attempts"], 2)

    def test_wrong_fx_binary_fails_before_collection(self):
        with tempfile.TemporaryDirectory() as tmp, \
                patch.object(study.isolation, "attempt") as attempt:
            path = Path(tmp)
            fake = path / "fx"
            fake.write_bytes(b"not the approved version")
            args = arguments("--study", tmp, "--agent", "fx")
            study.validate(args)
            with patch.object(study.isolation, "executable", return_value=fake), \
                    self.assertRaisesRegex(ValueError, "pinned"):
                study.run(args, {"fx": ["fx"]}, set())
            attempt.assert_not_called()

    def test_sandbox_uses_the_hashed_scripts_after_checkout_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / "harness_eval"
            source.mkdir()
            for name in ("eval_harness.py", "bench_moltis_memory.py", "harness_eval/runner.py"):
                (root / name).write_text("original")
            directory = root / "snapshots"
            directory.mkdir()
            args = arguments("--study", tmp, "--agent", "lumen")
            with patch.object(study.isolation, "SCRIPTS", root):
                config, mounts = study.prepare(args, {"lumen": []}, {"lumen"}, directory)
                (source / "runner.py").write_text("changed")
                cmd = study.isolation.sandbox(mounts["lumen"], False)
            self.assertNotIn(str(source), cmd)
            copy = Path(cmd[cmd.index("/bench/harness_eval") - 1]) / "runner.py"
            self.assertEqual(copy.read_text(), "original")
            self.assertEqual(config["sources"]["harness_eval/runner.py"], study.digest(copy))
            self.assertEqual(config["helper_sha256"], study.digest(args.helper))
