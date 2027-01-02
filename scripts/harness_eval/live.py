"""Explicit inputs for live evaluation. The parent owns the namespace and network."""
import argparse
import math
import os
from pathlib import Path
import pwd
import shutil
import stat

from . import tasks


_TEMPLATE = Path("/bench/live-home")
_ENV_FILE = Path("/bench/live-env")
_KEYS = frozenset({
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CODEX_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "MOLTIS_API_KEY",
    "OPENAI_API_KEY",
    "OPENROUTER_API_KEY",
})
_MAX_ENV = 64 * 1024


def add_arguments(parser: argparse.ArgumentParser):
    group = parser.add_argument_group("live credentials")
    group.add_argument("--live-home", type=Path, metavar="DIR",
                       help="dedicated HOME template copied into each live sandbox")
    group.add_argument("--live-env", type=Path, metavar="FILE",
                       help="optional file of literal KEY=VALUE provider credentials")


def _credentials(path: Path) -> dict[str, str]:
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > _MAX_ENV:
        raise ValueError("--live-env must be a small regular file without links")
    with path.open("rb") as stream:
        raw = stream.read(_MAX_ENV + 1)
    if len(raw) > _MAX_ENV or not raw.isascii() or b"\0" in raw:
        raise ValueError("--live-env must contain at most 64 KiB of ASCII text")
    result = {}
    for number, line in enumerate(raw.decode("ascii").splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        key, _, value = line.partition("=")
        if key not in _KEYS or key in result or not value or not value.isprintable():
            # Do not put even part of a malformed credential in error messages.
            raise ValueError(f"invalid or duplicate --live-env entry on line {number}")
        result[key] = value
    return result


def _inputs(args):
    if not args.live or not args.live_home:
        raise ValueError("--live requires a dedicated --live-home directory")
    try:
        template = args.live_home.resolve(strict=True)
        homes = (Path.home(), Path(pwd.getpwuid(os.getuid()).pw_dir))
        if (args.live_home.is_symlink() or not template.is_dir()
                or any(home.resolve().is_relative_to(template) for home in homes)):
            raise ValueError("--live-home cannot be a symlink, your HOME or its ancestor")
        binds = [(template, str(_TEMPLATE))]
        if args.live_env:
            source = args.live_env.resolve(strict=True)
            if args.live_env.is_symlink() or source.is_relative_to(template):
                raise ValueError("--live-env must be a separate file outside --live-home")
            _credentials(source)
            binds.append((source, str(_ENV_FILE)))
        return binds
    except (OSError, RuntimeError) as exc:
        raise ValueError("cannot open live inputs") from exc


def validate(args):
    """Check host-side CLI inputs before starting any sandbox."""
    if not args.live:
        if args.live_home or args.live_env:
            raise ValueError("--live-home and --live-env require --live")
        return
    if not args.agent or not args.task or any(task not in tasks.NAMES for task in args.task):
        raise ValueError("--live requires explicit --agent and live --task selections")
    if not all(label and label.strip() and label.isprintable()
               for label in (args.model, args.reasoning)):
        raise ValueError("--live requires --model and --reasoning labels")
    if args.runs < 1 or not math.isfinite(args.timeout) or args.timeout <= 0:
        raise ValueError("live runs and timeout must be positive and finite")
    _inputs(args)


def mounts(args) -> list[tuple[Path, str]]:
    """Host paths for read-only binds. No credential contents enter argv."""
    return _inputs(args) if args.live else []


def _copy_template(home: Path):
    if not stat.S_ISDIR(_TEMPLATE.lstat().st_mode):
        raise ValueError("missing live template mount")
    if home.is_symlink() or any(home.iterdir()):
        raise ValueError("live HOME must be fresh")
    home.chmod(0o700)
    pending = [(_TEMPLATE, home)]
    remaining = 16 << 20
    entries = 0
    while pending:
        source, target = pending.pop()
        with os.scandir(source) as children:
            for entry in children:
                entries += 1
                if entries > 1024:
                    raise ValueError("live template exceeds 1024 entries")
                info = entry.stat(follow_symlinks=False)
                dest = target / entry.name
                if stat.S_ISDIR(info.st_mode):
                    dest.mkdir(mode=0o700)
                    pending.append((Path(entry.path), dest))
                    continue
                if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
                    raise ValueError("live template contains links or special files")
                remaining -= info.st_size
                if remaining < 0:
                    raise ValueError("live template exceeds 16 MiB")
                shutil.copyfile(entry.path, dest)
                dest.chmod(0o600)


def setup(args, agent: str, home: Path, env: dict) -> list[str]:
    """Inside the sandbox, use only the fixed read-only mounts and a clean env."""
    if not args.live or not args.live_home:
        raise ValueError("live setup requires --live and --live-home")
    _copy_template(home)
    env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"),
               XDG_STATE_HOME=str(home / ".local/state"))
    if agent == "codex":
        env["CODEX_HOME"] = str(home / ".codex")
    for key in _KEYS:
        env.pop(key, None)
    if args.live_env:
        env.update(_credentials(_ENV_FILE))
    # The standard chat command takes model and effort from session settings.
    # The caller labels that configuration explicitly, without permission flags.
    return []
