import argparse
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import live


class LiveTest(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.root = Path(root.name)
        self.template = self.root / "template"
        self.template.mkdir()
        self.env_file = self.root / "keys"
        self.home = self.root / "private"
        self.home.mkdir()
        parser = argparse.ArgumentParser()
        live.add_arguments(parser)
        self.args = parser.parse_args(["--live-home", str(self.template)])
        self.args.live = True
        self.args.agent = ["codex"]
        self.args.task = ["exact"]
        self.args.runs = 1
        self.args.timeout = 30
        self.args.model = "test/model"
        self.args.reasoning = "low"
        self.mounts = live.mounts(self.args)

    def setup_sandbox(self, env):
        with patch.object(live, "_TEMPLATE", self.template), patch.object(
                live, "_ENV_FILE", self.env_file):
            return live.setup(self.args, self.args.agent[0], self.home, env)

    def test_live_explicit_and_bounded(self):
        live.validate(self.args)
        for key, value in (
            ("live", False), ("live_home", None), ("model", ""), ("reasoning", None),
            ("model", "   "), ("reasoning", "a\nb"), ("agent", []), ("task", []),
            ("task", ["unknown"]), ("runs", 0), ("timeout", -1),
            ("timeout", float("inf")), ("timeout", float("nan")),
        ):
            with self.subTest(key=key, value=value), patch.object(self.args, key, value):
                with self.assertRaises(ValueError):
                    live.validate(self.args)
        self.args.live = False
        self.assertEqual(live.mounts(self.args), [])
        with self.assertRaises(ValueError):
            self.setup_sandbox({})

    def test_real_home_ancestor_and_alias_are_rejected(self):
        fake_home = self.root / "personal"
        fake_home.mkdir()
        link = self.root / "alias"
        link.symlink_to(fake_home)
        with patch.dict(os.environ, HOME=str(fake_home)):
            for path in (fake_home, self.root, link, self.root / "missing"):
                self.args.live_home = path
                with self.assertRaises(ValueError):
                    live.validate(self.args)

    def test_only_explicit_credentials_and_no_permission_flags(self):
        self.env_file.write_text("# test only\n\nOPENAI_API_KEY=test=one\nANTHROPIC_API_KEY=fake\n")
        self.args.live_env = self.env_file
        live.validate(self.args)
        self.assertEqual(live.mounts(self.args), [
            (self.template, "/bench/live-home"), (self.env_file, "/bench/live-env")
        ])
        env = {"PATH": "/bench/bin:/usr/bin"}
        self.assertEqual(self.setup_sandbox(env), [])
        self.assertEqual(env["OPENAI_API_KEY"], "test=one")
        self.assertEqual(env["ANTHROPIC_API_KEY"], "fake")
        self.assertEqual(env["PATH"], "/bench/bin:/usr/bin")
        self.assertEqual(env["CODEX_HOME"], str(self.home / ".codex"))

    def test_home_is_an_independent_private_copy(self):
        self.assertEqual(self.mounts, [(self.template, "/bench/live-home")])
        folder = self.template / ".config"
        folder.mkdir()
        source = folder / "example"
        source.write_text("seed")
        self.env_file.write_text("OPENAI_API_KEY=unused")
        env = {"OPENAI_API_KEY": "stale"}
        with patch.dict(os.environ, ANTHROPIC_API_KEY="ambient"):
            self.setup_sandbox(env)
        self.assertNotIn("ANTHROPIC_API_KEY", env)
        self.assertNotIn("OPENAI_API_KEY", env)
        self.assertEqual(env["HOME"], str(self.home))
        private = Path(env["XDG_CONFIG_HOME"]) / "example"
        self.assertEqual(private.read_text(), "seed")
        self.assertEqual(private.stat().st_mode & 0o777, 0o600)
        self.assertEqual(private.parent.stat().st_mode & 0o777, 0o700)
        private.write_text("changed")
        self.assertEqual(source.read_text(), "seed")
        with self.assertRaises(ValueError):
            self.setup_sandbox({})

    def test_bad_env_rejected_before_launch_without_echo(self):
        self.args.live_env = self.env_file
        for raw in (
            b"PATH=secret", b"LD_PRELOAD=secret", b"HOME=secret", b"secret",
            b"OPENAI_API_KEY=secret\nOPENAI_API_KEY=dup", b"OPENAI_API_KEY=",
            b"OPENAI_API_KEY=secret\x00", b"OPENAI_API_KEY=secret\xff",
            b"OPENAI_API_KEY=" + b"x" * 65536,
        ):
            self.env_file.write_bytes(raw)
            with self.assertRaises(ValueError) as error:
                live.validate(self.args)
            self.assertNotIn("secret", str(error.exception))

    def test_env_file_must_be_separate_and_regular(self):
        self.env_file.write_text("OPENAI_API_KEY=test")
        nested = self.template / "keys"
        nested.write_text(self.env_file.read_text())
        link = self.root / "link"
        link.symlink_to(self.env_file)
        for path in (nested, link, self.root):
            self.args.live_env = path
            with self.assertRaises(ValueError):
                live.validate(self.args)

    def test_template_rejects_links_special_and_oversize_files(self):
        source = self.root / "test"
        source.touch()
        target = self.template / "config"
        for create in (lambda: target.symlink_to(source),
                       lambda: target.hardlink_to(source),
                       lambda: os.mkfifo(target)):
            create()
            with self.assertRaises(ValueError):
                self.setup_sandbox({})
            target.unlink()
        with target.open("wb") as stream:
            stream.truncate((16 << 20) + 1)
        with self.assertRaises(ValueError):
            self.setup_sandbox({})
