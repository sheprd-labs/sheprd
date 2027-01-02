"""Exercise the Ubuntu runner's package check without touching the host."""

from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[2] / "install-linux-deps.sh"


class LinuxBuildDependencies(unittest.TestCase):
    def test_warm_runner_still_needs_the_native_model_toolchain(self):
        with tempfile.TemporaryDirectory() as folder:
            tools = Path(folder)
            (tools / "grep").symlink_to(shutil.which("grep"))
            for name, command in {
                "sudo": 'exec "$@"',
                "apt-get": 'echo "$@"',
                "dpkg-query": '''
                    shift 2  # -W and the status format
                    for package do
                        if [ "$package" != "$MISSING" ]; then
                            echo "install ok installed"
                        fi
                    done
                ''',
            }.items():
                path = tools / name
                path.write_text(f"#!/bin/sh\n{command}\n")
                path.chmod(0o755)

            def install(missing):
                return subprocess.check_output(
                    [shutil.which("bash"), SCRIPT], text=True,
                    env={"PATH": folder, "MISSING": missing},
                )

            self.assertEqual(install(""), "")
            for package in ("clang", "libclang-dev", "cmake"):
                with self.subTest(missing=package):
                    self.assertIn(package, install(package).split())


if __name__ == "__main__":
    unittest.main()
