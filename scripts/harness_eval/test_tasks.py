import os
from pathlib import Path
import tempfile
import unittest

from . import tasks


class TaskTest(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.root = Path(root.name)
        self.work = self.root / "work"

    def test_text_tasks_require_exact_output_and_clean_tree(self):
        for task, answers in {
            "exact": ["KESTREL-731"],
            "trace": ["2 1 3"],
            "correction": ["READY", "elm,oak,ash,yew"],
        }.items():
            with self.subTest(task=task):
                prompts = tasks.prepare(task, self.work)
                self.assertEqual(len(prompts), len(answers))
                self.assertEqual(prompts, tasks.prepare(task, self.work))
                self.assertTrue(tasks.grade(task, self.work, [a + "\n" for a in answers]))
                self.assertFalse(tasks.grade(task, self.work, answers[:-1]))
                self.assertFalse(tasks.grade(task, self.work, answers + [""]))
                self.assertFalse(tasks.grade(task, self.work, ["OK " + answers[0], *answers[1:]]))
                extra = self.work / ".hidden"
                extra.touch()
                self.assertFalse(tasks.grade(task, self.work, answers))
                extra.unlink()

    def test_correction_requires_update_and_stable_order(self):
        tasks.prepare("correction", self.work)
        for stale in ("ash,oak,yew,elm", "elm,oak,yew,ash", "elm,ash,oak,yew"):
            self.assertFalse(tasks.grade("correction", self.work, ["READY", stale]))

    def test_fix_checks_all_endpoint_orders(self):
        tasks.prepare("fix", self.work)
        source = self.work / "spans.py"
        self.assertFalse(tasks.grade("fix", self.work, ["DONE"]))
        prefix = source.read_text().split("return ")[0] + "return "
        for expr, valid in (
            ("max(a, c) < min(b, d)", True),
            ("a < b and c < d and not (b <= c or d <= a)", True),
            ("a < min(b, d) and c < min(b, d)", True),
            ("a < d and c < b", False),  # Empty span inside another.
            ("max(a,c) <= min(b,d)", False),  # Touching.
            ("a <= c < b and c < d", False),  # Nested, reversed arguments.
            ("min(a,b) < max(c,d) and min(c,d) < max(a,b)", False),
            ("max(a,c) < min(b,d) # extra", False),
            ("max(a,c) < min(b,d)\npass", False),
            ("max(a,c) < min(b,d) or (a > a and unknown())", False),
            ("a < (", False),
        ):
            with self.subTest(expr=expr):
                source.write_text(prefix + expr + "\n")
                self.assertEqual(tasks.grade("fix", self.work, ["DONE"]), valid)

    def test_grade_never_runs_submission_or_follows_links(self):
        tasks.prepare("fix", self.work)
        source = self.work / "spans.py"
        marker = self.root / "ran"
        prefix = source.read_text().split("return ")[0] + "return "
        source.write_text(prefix + f"open({str(marker)!r}, 'w') or a < b\n")
        self.assertFalse(tasks.grade("fix", self.work, ["DONE"]))
        self.assertFalse(marker.exists())
        source.write_text(prefix + "max(a,c) < min(b,d)\n")
        source.rename(marker)
        source.symlink_to(marker)
        self.assertFalse(tasks.grade("fix", self.work, ["DONE"]))
        source.unlink()
        source.hardlink_to(marker)
        self.assertFalse(tasks.grade("fix", self.work, ["DONE"]))
        source.unlink()
        os.mkfifo(source, mode=0o600)
        self.assertFalse(tasks.grade("fix", self.work, ["DONE"]))
        source.unlink()
        marker.rename(source)
        source.chmod(0o700)
        self.assertFalse(tasks.grade("fix", self.work, ["DONE"]))

    def test_refactor_checks_each_module_and_scope(self):
        tasks.prepare("refactor", self.work)
        for name, old, new in (
            ("labels.py", "def normalize", "def canonical_label"),
            ("ingest.py", "import normalize", "import canonical_label"),
            ("ingest.py", "return normalize", "return canonical_label"),
            ("render.py", "labels.normalize", "labels.canonical_label"),
        ):
            self.assertFalse(tasks.grade("refactor", self.work, ["DONE"]))
            path = self.work / name
            path.write_text(path.read_text().replace(old, new))
        self.assertTrue(tasks.grade("refactor", self.work, ["DONE"]))
        for name in ("ingest.py", "render.py", "legacy.py"):
            path = self.work / name
            before = path.read_text()
            path.write_text(before.replace("normalize", "canonical_label"))
            self.assertFalse(tasks.grade("refactor", self.work, ["DONE"]))
            path.write_text(before)
        (self.work / "extra").mkdir()
        self.assertFalse(tasks.grade("refactor", self.work, ["DONE"]))
        (self.work / "extra").rmdir()
        (self.work / "legacy.py").unlink()
        self.assertFalse(tasks.grade("refactor", self.work, ["DONE"]))

    def test_prepare_does_not_overwrite(self):
        tasks.prepare("fix", self.work)
        with self.assertRaises(ValueError):
            tasks.prepare("fix", self.work)
