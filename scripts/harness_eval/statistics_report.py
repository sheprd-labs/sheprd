"""Rebuild portable study files and uncertainty estimates from the offline journal."""
import argparse
from collections import Counter, defaultdict
from contextlib import closing
from itertools import islice
import csv
import gzip
import json
import math
from pathlib import Path
import random
import sqlite3
from statistics import median
import sys

from . import fixture
from .study import rows, schedule


def quantile(ordered, probability):
    """Nearest-rank upper percentiles, without interpolation into a missing tail."""
    return ordered[math.ceil(probability * len(ordered)) - 1]


def boot_interval(pairs, seed, draws=2000):
    """Resample whole VM boots. Keep autocorrelated trials together."""
    boots = defaultdict(list)
    for boot, value in pairs:
        boots[boot].append(value)
    if len(boots) < 2:
        return None
    rng = random.Random(seed)
    blocks = list(boots.values())
    estimates = sorted(median(x for group in rng.choices(blocks, k=len(blocks)) for x in group)
                       for _ in range(draws))
    return [quantile(estimates, p) for p in (.025, .975)]


def summary(values):
    ordered = sorted(v for v in values if v is not None and math.isfinite(v))
    if not ordered:
        return {"n": 0}
    return dict(n=len(ordered), median=median(ordered),
                p95=quantile(ordered, .95), p99=quantile(ordered, .99))


def flatten(trial):
    row = {key: trial.get(key) for key in (
        "agent", "run", "position", "boot", "started", "status", "reason", "wall_ms",
        "version", "helper", "model", "storage", "wire", "turns", "requests", "tool_calls",
        "startup_ms", "elapsed_ms", "prompt_bytes", "output_bytes")}
    resources = trial.get("resources", {})
    for key in ("swapped", "cpu_ms", "ready_mib", "idle_mib", "peak_mib", "read_bytes",
                "write_bytes", "context_switches"):
        row[key] = resources.get(key)
    row["fixture_tokens"] = (trial.get("fixture_tokens") or {}).get("total")
    row["eligible"] = row["status"] == "pass" and row["swapped"] is False
    if row["status"] == "pass":
        samples = trial["samples"]
        row["total_ms"] = round(row["startup_ms"] + row["elapsed_ms"], 3)
        row["first_text_ms"] = samples[0]["first_ms"]
        row["first_turn_ms"] = samples[0]["elapsed_ms"]
        row["warm_turn_ms"] = median(s["elapsed_ms"] for s in samples[1:])
        row["warm_first_text_ms"] = median(s["first_ms"] for s in samples[1:])
        for n in (1, 10, 50, 100):
            row[f"pss_{n}_mib"] = samples[n - 1].get("idle_mib")
        if row["pss_1_mib"] is not None and row["pss_100_mib"] is not None:
            row["growth_mib"] = round(row["pss_100_mib"] - row["pss_1_mib"], 3)
    return row


METRICS = ("total_ms", "startup_ms", "elapsed_ms", "first_text_ms", "first_turn_ms",
           "warm_first_text_ms", "warm_turn_ms", "cpu_ms", "ready_mib", "peak_mib", "idle_mib",
           "pss_1_mib", "pss_10_mib", "pss_50_mib", "pss_100_mib", "growth_mib", "read_bytes",
           "write_bytes", "context_switches", "prompt_bytes", "output_bytes")


def statistics(config, records):
    reference = config["agents"][0]
    base = {(r["boot"], r["run"]): r["total_ms"] for r in records
            if r["agent"] == reference and r["eligible"]}
    result = {}
    for agent in config["agents"]:
        attempts = [r for r in records if r["agent"] == agent]
        good = [r for r in attempts if r["eligible"]]
        failures = [r for r in attempts if r["status"] != "pass"]
        stats = {k: summary(r.get(k) for r in good) for k in METRICS}
        interval = boot_interval(((r["boot"], r["total_ms"]) for r in good), config["seed"])
        stats["total_ms"]["median_ci95"] = interval
        item = dict(attempts=len(attempts), failures=len(failures), eligible=len(good),
                    failure_rate=len(failures) / len(attempts) if attempts else None,
                    reasons=dict(Counter(r.get("reason") or "unknown" for r in failures)),
                    swapped=sum(r["swapped"] is True for r in attempts),
                    boots=len({r["boot"] for r in good}), metrics=stats)
        if agent != reference:
            paired = [(r["boot"], r["total_ms"] - base[r["boot"], r["run"]])
                      for r in good if (r["boot"], r["run"]) in base]
            item["paired_difference_ms"] = dict(
                reference=reference, n=len(paired), median=median(v for _, v in paired) if paired else None,
                median_ci95=boot_interval(paired, config["seed"]))
        result[agent] = item
    return result


def markdown(config, result):
    def fmt(value):
        return "—" if value is None else f"{value:,.2f}"

    def bounds(pair):
        return "–".join(map(fmt, pair)) if pair else "—"

    rounds = f"Scheduled {config['rounds']:,} rounds"
    if "scheduled_rounds" in config:
        rounds = f"First {config['rounds']:,} of {config['scheduled_rounds']:,} scheduled rounds"
    lines = ["# Offline 100-turn comparison", "",
             f"{rounds} per agent on {config['storage']} storage.",
             "Times are milliseconds. Each observation starts a fresh process and chat.",
             "Scripted responses measure overhead. Usage is simulated.", "",
             "| Agent | Attempts | Failed | Eligible | Median total | 95% CI | p95 | p99 | CPU | Idle MiB |",
             "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for name, item in result.items():
        m = item["metrics"]
        t = m["total_ms"]
        lines.append(f"| {name} | {item['attempts']} | {item['failures']} | {item['eligible']} | "
                     f"{fmt(t.get('median'))} | {bounds(t['median_ci95'])} | {fmt(t.get('p95'))} | "
                     f"{fmt(t.get('p99'))} | {fmt(m['cpu_ms'].get('median'))} | "
                     f"{fmt(m['idle_mib'].get('median'))} |")
    lines += ["", "## Paired time differences", "",
              f"Positive values mean the agent took longer than {config['agents'][0]} in the same round and boot.",
              "", "| Agent | Pairs | Median difference | 95% CI |", "|---|---:|---:|---:|"]
    for name, item in result.items():
        if p := item.get("paired_difference_ms"):
            lines.append(f"| {name} | {p['n']} | {fmt(p['median'])} | {bounds(p['median_ci95'])} |")
    lines += ["", "Only successful chats with confirmed zero swap enter performance statistics.",
              "Total adds startup to all turn intervals. CPU and RAM columns are medians.",
              "Intervals use 2,000 bootstrap resamples of entire boots. One boot yields no interval.",
              "Tail percentiles use nearest rank. Small samples give unstable tail estimates.",
              "See summary.json for metric counts, exclusions, cold and warm latency, growth and I/O.", ""]
    return "\n".join(lines)


def dashboard(records, data):
    """Embed numeric series only. Never include prompts or free-form errors."""
    fields = ("total_ms", "idle_mib", "peak_mib", "cpu_ms", "write_bytes", "prompt_bytes")
    boots = {}
    agents = {}
    for name, item in data["agents"].items():
        metrics = item["metrics"]
        agents[name] = dict(series={k: [] for k in fields},
                            medians=[metrics[k].get("median") for k in fields],
                            tails=[metrics[k].get("p95") for k in fields],
                            memory=[metrics[f"pss_{n}_mib"] for n in (1, 10, 50, 100)],
                            growth=metrics["growth_mib"], eligible=item["eligible"])
    for r in records:
        boots.setdefault(r["boot"], r["run"])
        series = agents[r["agent"]]["series"]
        for k in fields:
            series[k].append(r.get(k) if r["eligible"] else None)
    model = dict(agents=agents, boots=list(boots.values()), complete=data["complete"],
                 attempts=len(records), passed=sum(r["status"] == "pass" for r in records),
                 rounds=records[-1]["run"], storage=data["config"]["storage"], planned=data["config"].get("scheduled_rounds"))
    encoded = json.dumps(model, allow_nan=False, separators=(",", ":")).replace("<", r"\u003c")
    return Path(__file__).with_name("study.html").read_text().replace("{{STUDY}}", encoded)


def export(db, out, first_rounds=None):
    """Read one consistent snapshot. Export partial journals without labeling them complete."""
    config = json.loads(db.execute("SELECT config FROM study WHERE id=1").fetchone()[0])
    trials = rows(db)
    if first_rounds is not None:
        if not 1 <= first_rounds <= config["rounds"]:
            raise ValueError("requested prefix must be within scheduled rounds")
        config["scheduled_rounds"] = config["rounds"]
        config["rounds"] = first_rounds
        trials = islice(trials, first_rounds * len(config["agents"]))
    with gzip.open(out / "trials.jsonl.gz", "wt", encoding="utf-8") as raw:
        records, complete = read_records(config, trials, raw)
    if not records:
        raise ValueError("no recorded attempts")
    with (out / "runs.csv").open("w", newline="") as stream:
        fields = dict.fromkeys(k for row in records for k in row)
        writer = csv.DictWriter(stream, fieldnames=list(fields), lineterminator="\n")
        writer.writeheader()
        writer.writerows(records)
    result = statistics(config, records)
    report = markdown(config, result)
    if not complete:
        report = "**Partial study**\n\n" + report
    data = dict(config=config, complete=complete, agents=result)
    (out / "summary.json").write_text(json.dumps(data, indent=2, allow_nan=False) + "\n")
    (out / "summary.md").write_text(report)
    (out / "index.html").write_text(dashboard(records, data), encoding="utf-8")
    print(report)
    return int(not complete or any(v["failures"] or not v["eligible"] for v in result.values()))


def read_records(config, trials, raw=None):
    plan = schedule(config["agents"], config["rounds"], config["seed"])
    records = []
    for trial in trials:
        if next(plan, None) != (trial["run"], trial["position"], trial["agent"]):
            raise ValueError("trial order does not match the schedule")
        if raw is not None:
            raw.write(json.dumps(trial, separators=(",", ":"), allow_nan=False) + "\n")
        records.append(flatten(trial))
    return records, next(plan, None) is None


def checked_trials(config, stream):
    for index, line in enumerate(stream, 1):
        trial = json.loads(line)
        agent = trial["agent"]
        expected = dict(helper=config["helper_sha256"][:16], version=config["binary_sha256"][agent][:16],
                        task="long", lane="offline", storage=config["storage"],
                        **fixture.configuration(agent, True))
        if any(trial.get(k) != v for k, v in expected.items()):
            raise ValueError(f"trial {index} does not match the study configuration")
        if trial["status"] == "pass":
            samples = trial["samples"]
            if (trial["requests"] != 100 or trial["turns"] != 100 or trial["tool_calls"] != 0
                    or len(samples) != 100 or sum(s["request_bytes"] for s in samples) != trial["prompt_bytes"]
                    or round(sum(s["elapsed_ms"] for s in samples), 3) != trial["elapsed_ms"]):
                raise ValueError(f"trial {index} does not match its turn data")
        yield trial


def verify(directory):
    """Recompute the published aggregates without running any agent or opening the journal."""
    data = json.loads((directory / "summary.json").read_text())
    config = data["config"]
    if config["schema"] != 1 or config["task"] != "long" or not data["complete"]:
        raise ValueError("expected a complete 100-turn study")
    with gzip.open(directory / "trials.jsonl.gz", "rt", encoding="utf-8") as raw:
        records, complete = read_records(config, checked_trials(config, raw))
    if not complete:
        raise ValueError("incomplete archive")
    result = statistics(config, records)
    if result != data["agents"] or markdown(config, result) != (directory / "summary.md").read_text():
        raise ValueError("summary differs from raw trials")
    with (directory / "runs.csv").open(newline="") as stream:
        reader = csv.DictReader(stream)
        fields = list(dict.fromkeys(k for row in records for k in row))
        if reader.fieldnames != fields:
            raise ValueError("unexpected CSV columns")
        for index, row in enumerate(records, 1):
            expected = {k: "" if row.get(k) is None else str(row[k]) for k in fields}
            if next(reader, None) != expected:
                raise ValueError(f"CSV differs from raw trial {index}")
        if next(reader, None) is not None:
            raise ValueError("extra CSV rows")
    page = directory / "index.html"
    if page.exists() and page.read_text(encoding="utf-8") != dashboard(records, data):
        raise ValueError("HTML report differs from raw trials or template")
    print(f"Verified {len(records):,} attempts against the schedule, CSV and summaries.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--first-rounds", type=int, help="export a fixed prefix of the scheduled rounds")
    parser.add_argument("--verify", action="store_true", help="check the exported files against raw trials")
    parser.add_argument("study", type=Path)
    parser.add_argument("output", nargs="?", type=Path, help="new directory for a journal report")
    args = parser.parse_args()
    if args.verify:
        if args.output or args.first_rounds is not None:
            parser.error("--verify only needs the exported study directory")
        try:
            verify(args.study)
        except (OSError, EOFError, KeyError, ValueError, TypeError) as exc:
            parser.error(f"invalid study: {exc}")
        sys.exit(0)
    if not args.output:
        parser.error("a journal report requires a new output directory")
    args.output.mkdir(mode=0o700)
    with closing(sqlite3.connect((args.study / "trials.sqlite").resolve().as_uri() + "?mode=ro",
                                 uri=True)) as connection:
        sys.exit(export(connection, args.output, args.first_rounds))
