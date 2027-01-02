#!/usr/bin/env python3
"""Compare coding harnesses through sheprd-acp. Offline by default, Linux only."""
import argparse
from contextlib import nullcontext
import datetime
import json
import math
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

from harness_eval import extra, fixture, isolation, live, report, study, tasks

SCHEMA = 1


def parser(catalog):
    p = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    p.add_argument("--helper", type=Path, required=True, help="trusted sheprd-acp executable")
    p.add_argument("--agent", action="append", type=isolation.canonical_agent, choices=catalog,
                   help="repeat to select agents (offline default: whole catalog)")
    p.add_argument("--list", action="store_true", help="show installed and supported agents")
    p.add_argument("--task", action="append", choices=(*fixture.NAMES, *tasks.NAMES),
                   help="repeat to select tasks (offline default: stream, cancel, tool, resume)")
    p.add_argument("--runs", type=int, default=1, help="repetitions (up to 100, or 10000 in an offline study)")
    p.add_argument("--timeout", type=float, default=60, help="seconds per task after setup")
    p.add_argument("--openai-fixture", action="store_true",
                   help="use the offline Responses fixture with a Messages adapter for Claude")
    p.add_argument("--disk", action="store_true",
                   help="use private directories on TMPDIR for offline storage I/O measurements")
    p.add_argument("--json", type=Path, help="save a new JSON results file")
    p.add_argument("--baseline", type=Path, help="compare to an earlier JSON results file")
    p.add_argument("--live", action="store_true",
                   help="allow network and billable requests for explicit live tasks")
    p.add_argument("--model", help="model configured in the live template")
    p.add_argument("--reasoning", help="reasoning level configured in the live template")
    p.add_argument("--allow-task-files", action="store_true",
                   help="allow Lumen read_file and edit_file on named live task files only")
    p.add_argument("--rates", type=float, nargs=3, metavar=("INPUT", "CACHED", "OUTPUT"),
                   help="estimated USD per million live tokens in each category")
    study.options(p)
    live.add_arguments(p)
    return p


def validate(args):
    if args.live and "fx" in (args.agent or []):
        raise ValueError("fx is an offline benchmark only")
    if args.live and args.openai_fixture:
        raise ValueError("--openai-fixture is offline only")
    study.validate(args)
    live.validate(args)
    if args.live and args.disk:
        raise ValueError("--disk is offline only")
    if args.rates and any(v < 0 or not math.isfinite(v) for v in args.rates):
        raise ValueError("rates must be finite and nonnegative")
    if not args.live:
        if args.allow_task_files or args.rates:
            raise ValueError("task file permission and pricing require --live")
        if args.model or args.reasoning:
            raise ValueError("offline tasks supply their own model and reasoning settings")
        if any(task not in fixture.NAMES for task in args.task or []):
            raise ValueError("live tasks require --live")
    for items in (args.task, args.agent):
        if items and len(set(items)) != len(items):
            raise ValueError("duplicate tasks or agents, use --runs to repeat")
    limit = study.MAX_ROUNDS if args.study else 100
    if not (1 <= args.runs <= limit and math.isfinite(args.timeout) and 0 < args.timeout <= 3600):
        raise ValueError(f"expected 1–{limit} runs and a timeout within 3600 seconds")
    if not args.helper.is_file() or not os.access(args.helper, os.X_OK):
        raise ValueError("--helper must be executable")
    if not args.list and (platform.system() != "Linux" or not shutil.which("bwrap")):
        raise ValueError("evaluations require Linux and Bubblewrap")


def skip_reason(agent, installed, program, task, live_mode):
    if agent == "fx":
        return None if program else "Vercel Labs fx missing from PATH"
    if agent not in installed:
        return "not installed or disabled"
    if agent != "lumen" and not program:
        return "executable missing from PATH"
    if live_mode or task == "startup":
        return None
    if agent not in (*fixture.CORE, *extra.AGENTS):
        return "startup and live tasks only"
    if program and program.name != agent:
        return "offline fixture needs native executable"
    if task == "tool" and agent not in (*fixture.CORE, *extra.READ_AGENTS):
        return "file tool fixture unavailable"
    return None


def matrix(args, catalog, installed, directory):
    helper, revision = isolation.snapshot(args.helper, directory)
    fixed = [(helper, "/bench/bin/sheprd-acp"), *live.mounts(args)]
    # fx is a custom ACP command. Never auto-run an unrelated fx from PATH.
    selected = args.agent or [a for a in catalog if a != "fx"]
    programs = {a: isolation.executable(catalog[a]) for a in selected}
    prepared = {}
    for run in range(1, args.runs + 1):
        for task in args.task or fixture.SHORT:
            for agent in selected if run % 2 else reversed(selected):
                row = dict(agent=agent, task=task, run=run, helper=revision[:16],
                           lane="live" if args.live else "offline",
                           storage="disk" if args.disk else "tmpfs")
                if args.live:
                    row.update(model=args.model, reasoning=args.reasoning)
                elif task == "startup":
                    row.update(model="unconfigured")
                elif agent in (*fixture.CORE, *extra.AGENTS, "fx"):
                    row.update(fixture.configuration(agent, args.openai_fixture))
                program = programs[agent]
                reason = skip_reason(agent, installed, program, task, args.live)
                if reason:
                    yield dict(row, status="skip", reason=reason)
                    continue
                if agent not in prepared:
                    version = revision
                    mounts = []
                    for path, target in isolation.bindings(agent, program):
                        copy, version = isolation.snapshot(path, directory)
                        mounts.append((copy, target))
                    prepared[agent] = (version[:16], mounts)
                row["version"], mounts = prepared[agent]
                print(f"{run}/{args.runs} {agent} {task}", file=sys.stderr, flush=True)
                adapter = program is not None and program.name == isolation.ADAPTERS.get(agent)
                row.update(isolation.attempt(args, agent, task, fixed + mounts, adapter=adapter))
                if args.rates:
                    row["rates"] = args.rates
                    row["estimated_usd"] = estimate(row.get("tokens"), args.rates)
                yield row


def estimate(tokens, rates):
    if not tokens or any(tokens.get(k) is None for k in ("input", "cached", "output")):
        return None
    return sum(tokens[k] * price for k, price in zip(("input", "cached", "output"), rates)) / 1e6


def baseline_rows(path, disk):
    if not path:
        return None
    data = json.loads(path.read_text())
    if not isinstance(data, dict) or data.get("schema") != SCHEMA or not isinstance(
            data.get("rows"), list):
        raise ValueError("incompatible baseline")
    if data.get("platform") != platform.machine():
        raise ValueError("different baseline architecture")
    if any(r.get("storage", "tmpfs") != ("disk" if disk else "tmpfs") for r in data["rows"]):
        raise ValueError("different baseline storage")
    for row in data["rows"]:
        if "agent" in row:
            row["agent"] = isolation.canonical_agent(row["agent"])
            if (row.get("lane") == "offline" and row.get("task") != "startup"
                    and row["agent"] in (*fixture.CORE, *extra.AGENTS) and "wire" not in row):
                # Older reports always used the original per-agent fixtures.
                row["wire"] = fixture.configuration(row["agent"], False)["wire"]
    return data["rows"]


def main():
    catalog = isolation.catalog() | {"fx": ["fx"]}
    p = parser(catalog)
    args = p.parse_args()
    try:
        validate(args)
        installed = isolation.installed(args.helper.resolve())
        if args.study:
            return study.run(args, catalog, installed)
        if args.list:
            for agent, candidates in catalog.items():
                reason = skip_reason(agent, installed, isolation.executable(candidates),
                                     "stream", False)
                mode = "offline only (explicit --agent fx)" if agent == "fx" else "offline + live"
                print(agent, reason or mode)
            return 0
        baseline = baseline_rows(args.baseline, args.disk)
        data = dict(schema=SCHEMA, platform=platform.machine(), kernel=platform.release(),
                    started=datetime.datetime.now(datetime.timezone.utc).isoformat(), rows=[])
        # Reserve before any paid calls. Keep completed rows on interruption,
        # without rewriting the whole report between measured runs.
        output = nullcontext()
        if args.json:
            fd = os.open(args.json, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
            output = os.fdopen(fd, "w")
        with output as dest, tempfile.TemporaryDirectory(prefix="harness-") as directory:
            try:
                data["rows"].extend(matrix(args, catalog, installed, directory))
            finally:
                if dest:
                    json.dump(data, dest, indent=2, allow_nan=False)
                    dest.write("\n")
        print(report.markdown(data["rows"], baseline))
        statuses = {r["status"] for r in data["rows"]}
        return int("fail" in statuses or "pass" not in statuses)
    except (OSError, ValueError, subprocess.SubprocessError) as exc:
        p.error(str(exc))


if __name__ == "__main__":
    sys.exit(main())
