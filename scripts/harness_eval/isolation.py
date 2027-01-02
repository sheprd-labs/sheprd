"""Keep each attempt separate from personal agents, services, accounts and files."""
from contextlib import nullcontext
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from . import extra

SCRIPTS = Path(__file__).resolve().parent.parent
ADAPTERS = {"claude": "claude-agent-acp", "codex": "codex-acp", "pi": "pi-acp"}


def canonical_agent(name):
    return "lumen" if name == "moltis" else name


def catalog():
    """Read the protocol's agent names and local (never npx) command candidates."""
    source = SCRIPTS.parent / "crates/sheprd-chat-protocol/src/agents.rs"
    table = source.read_text().split("agents! {", 1)[1].split("\n}", 1)[0]
    # The registry now delegates launch recipes to Moonkit. Only mount
    # standalone programs the evaluation sandbox can run, never fetchers.
    programs = {
        "antigravity": ["agy"],
        "claude": ["claude", ADAPTERS["claude"]],
        "codex": ["codex", ADAPTERS["codex"]],
        "lumen": [],
        "pi": ["pi", "pi-bolt", "pig", ADAPTERS["pi"]],
    }
    result = {}
    for variant in re.findall(r"^\s*(\w+)\s*=>", table, re.MULTILINE):
        name = canonical_agent(variant.lower())
        result[name] = programs.get(name, [name])
    if not result:
        raise ValueError("Cannot read the chat protocol catalog")
    return result


def executable(programs):
    for program in programs:
        binary = shutil.which(program)
        if binary:
            return Path(binary).absolute()
    return None


def installed(helper):
    with tempfile.TemporaryDirectory() as root:
        proc = subprocess.run([helper, "agents", "--json"], cwd=root,
                              env={"PATH": os.environ["PATH"], "HOME": root},
                              capture_output=True, timeout=10, check=True)
    return {canonical_agent(item["agent"]) for item in json.loads(proc.stdout)["agents"]}


def bindings(agent, program):
    if not program:
        return []
    if agent in extra.AGENTS and program.name == agent:
        return extra.mounts(agent, program)
    return [(program, "/bench/bin/" + program.name)]


def snapshot(source, directory):
    """New inode so unrelated running agents do not lower the measured PSS."""
    target = Path(directory) / str(len(list(Path(directory).iterdir())))
    shutil.copy(source, target)
    digest = hashlib.sha256()
    with target.open("rb") as file:
        for chunk in iter(lambda: file.read(1 << 20), b""):
            digest.update(chunk)
    return target, digest.hexdigest()


def script_mounts(root):
    return [(root / name, "/bench/" + name) for name in ("harness_eval", "bench_moltis_memory.py")]


def sandbox(mounts, live, scratch=None):
    cmd = ["bwrap", "--unshare-all", "--die-with-parent", "--new-session",
           "--proc", "/proc", "--dev", "/dev", "--chdir", "/bench"]
    if scratch:
        cmd.extend(["--bind", str(scratch), "/tmp"])
    else:
        cmd.extend(["--tmpfs", "/tmp"])
    if live:
        cmd.append("--share-net")
    files = ["/usr", "/bin", "/lib", "/lib64", "/etc/ssl", "/etc/passwd"]
    if live:
        files.extend(["/etc/hosts", "/etc/resolv.conf", "/etc/nsswitch.conf"])
    for name in files:
        if Path(name).exists():
            cmd.extend(["--ro-bind", name, name])
    if not any(target == "/bench/harness_eval" for _, target in mounts):
        mounts = [*script_mounts(SCRIPTS), *mounts]
    for source, target in mounts:
        cmd.extend(["--ro-bind", str(source), target])
    cmd.extend(["--symlink", "bin/sheprd-acp", "/bench/sheprd-acp"])
    return cmd + ["/usr/bin/python3", "-B", "-c", "from harness_eval.runner import main; main()"]


def attempt(args, agent, task, mounts, *, adapter=False):
    options = dict(adapter=adapter, live=args.live, openai_fixture=args.openai_fixture,
                   timeout=args.timeout, model=args.model, allow_task_files=args.allow_task_files,
                   reasoning=args.reasoning, live_env=bool(args.live_env),
                   live_home=bool(args.live_home))
    payload = json.dumps([options, agent, task], default=str)
    try:
        with (tempfile.TemporaryDirectory() if args.disk else nullcontext()) as scratch:
            proc = subprocess.run(sandbox(mounts, args.live, scratch), input=payload,
                                  env={"PATH": "/bench/bin:/usr/bin:/bin"}, text=True,
                                  capture_output=True, timeout=args.timeout + 10)
        if proc.returncode == 0:
            return json.loads(proc.stdout)
    except subprocess.TimeoutExpired:
        return dict(status="fail", reason="sandbox timeout")
    except json.JSONDecodeError:
        pass
    return dict(status="fail", reason="sandbox or helper setup failed")
