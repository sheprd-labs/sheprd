"""Resumable, offline-only comparisons of fresh 100-turn chat sessions."""
from contextlib import closing
from datetime import datetime, timezone
import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import shutil
import sqlite3
import sys
import tempfile
import time
import zlib

from . import extra, fixture, isolation

FX_SHA256 = "eb30e1246d8dd1b3a14441ae27c9c5584b9ff33d54a5ecfea904532090c35e9f"
AGENTS = frozenset((*fixture.CORE, *extra.AGENTS, "fx"))
MAX_ROUNDS = 10_000


def options(parser):
    group = parser.add_argument_group("resumable offline 100-turn comparisons")
    group.add_argument("--study", type=Path, metavar="DIR",
                       help="start or continue an offline Responses study with explicit agents")
    group.add_argument("--seed", type=int, help="study order seed (default 42)")
    group.add_argument("--batch-rounds", type=int, metavar="N",
                       help="stop at the next multiple of N rounds to allow VM restarts")


def validate(args):
    if args.study is None:
        if args.batch_rounds is not None or args.seed is not None:
            raise ValueError("--batch-rounds and --seed require --study")
        return
    if args.live or args.list or args.json or args.baseline or args.task not in (None, ["long"]):
        raise ValueError("--study runs only the offline long task and manages its own output")
    if not args.agent or not set(args.agent) <= AGENTS:
        raise ValueError("--study requires explicit offline-capable --agent selections")
    if args.batch_rounds is not None and not 1 <= args.batch_rounds <= args.runs:
        raise ValueError("expected 1 to --runs rounds per batch")
    args.openai_fixture = True
    args.seed = 42 if args.seed is None else args.seed


def schedule(agents, rounds, seed):
    """Randomize each block of n rounds, using every position once per agent."""
    rng = random.Random(seed)
    size = len(agents)
    for start in range(0, rounds, size):
        order = list(agents)
        rng.shuffle(order)
        for offset, shift in enumerate(rng.sample(range(size), size)):
            if start + offset >= rounds:
                return
            for position, agent in enumerate(order[shift:] + order[:shift], 1):
                yield start + offset + 1, position, agent


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def prepare(args, catalog, installed, directory):
    helper, revision = isolation.snapshot(args.helper, directory)
    hashes, mounts = {}, {}
    for agent in args.agent:
        program = isolation.executable(catalog[agent])
        if agent != "fx" and agent not in installed:
            raise ValueError(f"{agent} is unavailable in this helper")
        mounts[agent] = [(helper, "/bench/bin/sheprd-acp")]
        if agent == "lumen":
            hashes[agent] = revision
            continue
        if not program or program.name != agent:
            raise ValueError(f"expected a native {agent} executable")
        [(source, target)] = isolation.bindings(agent, program)
        binary, hashes[agent] = isolation.snapshot(source, directory)
        if agent == "fx" and hashes[agent] != FX_SHA256:
            raise ValueError("expected the pinned Vercel Labs fx v0.0.21 Linux x86-64 binary")
        mounts[agent].append((binary, target))
    root = isolation.SCRIPTS
    files = [root / name for name in ("bench_moltis_memory.py", "eval_harness.py")]
    files.extend(p for p in sorted((root / "harness_eval").glob("*.py"))
                 if not p.name.startswith("test_") and p.name != "statistics_report.py")
    # A batch may outlive edits to this checkout. Hash the exact copies bound
    # read-only into each attempt, just as we do for executable snapshots.
    snapshot = Path(directory) / "scripts"
    (snapshot / "harness_eval").mkdir(parents=True)
    sources = {}
    for path in files:
        relative = path.relative_to(root)
        target = snapshot / relative
        shutil.copyfile(path, target)
        sources[str(relative)] = digest(target)
    for bindings in mounts.values():
        bindings.extend(isolation.script_mounts(snapshot))
    config = dict(schema=1, task="long", agents=args.agent, rounds=args.runs, seed=args.seed,
                  helper_sha256=revision, binary_sha256=hashes, timeout=args.timeout,
                  storage="disk" if args.disk else "tmpfs", kernel=platform.release(),
                  arch=platform.machine(), python=platform.python_version(), cpus=os.cpu_count(),
                  sources=sources)
    return config, mounts


def initialize(db, config):
    db.execute("PRAGMA journal_mode=WAL")
    db.execute("PRAGMA synchronous=NORMAL")
    db.execute("CREATE TABLE IF NOT EXISTS study (id INTEGER PRIMARY KEY, config TEXT NOT NULL)")
    db.execute("CREATE TABLE IF NOT EXISTS trials (id INTEGER PRIMARY KEY, data BLOB NOT NULL)")
    db.execute("INSERT OR IGNORE INTO study VALUES (1, ?)", (json.dumps(config),))
    db.commit()
    if json.loads(db.execute("SELECT config FROM study WHERE id=1").fetchone()[0]) != config:
        raise ValueError("study mismatch: check parameters, platform, source and executable hashes")
    size, last = db.execute("SELECT count(*), coalesce(max(id),0) FROM trials").fetchone()
    if size != last or size > len(config["agents"]) * config["rounds"]:
        raise ValueError("non-contiguous or oversized study journal")
    return size


def record(db, index, row):
    payload = json.dumps(row, allow_nan=False, separators=(",", ":")).encode()
    with db:
        db.execute("INSERT INTO trials VALUES (?,?)", (index, zlib.compress(payload, 1)))


def rows(db):
    for (blob,) in db.execute("SELECT data FROM trials ORDER BY id"):
        yield json.loads(zlib.decompress(blob))


def now():
    return datetime.now(timezone.utc).isoformat()


def collect(args, config, mounts, db):
    done = initialize(db, config)
    total = args.runs * len(args.agent)
    if done == total:
        return True
    block = (args.batch_rounds or args.runs) * len(args.agent)
    stop = min(total, (done // block + 1) * block)
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    plan = schedule(args.agent, args.runs, args.seed)
    for index, (number, position, agent) in enumerate(plan, 1):
        if index <= done:
            continue
        info = dict(run=number, position=position, agent=agent, task="long", lane="offline",
                    boot=boot, storage=config["storage"], started=now(),
                    helper=config["helper_sha256"][:16], version=config["binary_sha256"][agent][:16],
                    **fixture.configuration(agent, True))
        start = time.monotonic()
        result = isolation.attempt(args, agent, "long", mounts[agent])
        info["wall_ms"] = round(1000 * (time.monotonic() - start), 3)
        info.update(result)
        if info.get("status") == "pass" and (
                info.get("turns") != 100 or info.get("requests") != 100
                or info.get("tool_calls") != 0 or len(info.get("samples", [])) != 100
                or info.get("wire") != fixture.configuration(agent, True)["wire"]):
            info.update(status="fail", reason="incomplete or mismatched 100-turn trial")
        record(db, index, info)
        print(f"{index}/{total} round={number} {agent} {info['status']} {info['wall_ms']} ms",
              file=sys.stderr, flush=True)
        if index == stop:
            break
    return stop == total


def run(args, catalog, installed):
    args.study.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (args.study / "writer.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        path = args.study / "trials.sqlite"
        path.touch(mode=0o600, exist_ok=True)
        with closing(sqlite3.connect(path)) as db:
            with tempfile.TemporaryDirectory(prefix="study-") as directory:
                config, mounts = prepare(args, catalog, installed, directory)
                complete = collect(args, config, mounts, db)
            if not complete:
                print("Batch saved. Repeat the same command to continue.")
                return 0
            from . import statistics_report
            return statistics_report.export(db, args.study)
