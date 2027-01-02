"""Bound and validate downloaded study files before calculating statistics."""
import gzip
import json
import math
import stat

from . import fixture, study

MAX_LINE = 64 << 10
MAX_RAW = 1 << 30


def check_file(path, limit):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_size > limit:
        raise ValueError(f"invalid or oversized {path.name}")


def text(path, limit=1 << 20):
    check_file(path, limit)
    with path.open("rb") as source:
        data = source.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"oversized {path.name}")
    return data.decode("utf-8")


def summary(directory):
    data = json.loads(text(directory / "summary.json"))
    config = data["config"]
    if config["schema"] != 1 or config["task"] != "long" or data["complete"] is not True:
        raise ValueError("expected a complete 100-turn study")
    agents, rounds = config["agents"], config["rounds"]
    if (not isinstance(agents, list) or not 1 <= len(agents) <= len(study.AGENTS)
            or not all(isinstance(a, str) and a in study.AGENTS for a in agents)
            or len(set(agents)) != len(agents) or type(rounds) is not int
            or not 1 <= rounds <= study.MAX_ROUNDS or type(config["seed"]) is not int
            or config["storage"] not in ("tmpfs", "disk")):
        raise ValueError("invalid study configuration")
    for digest in [config["helper_sha256"], *(config["binary_sha256"][a] for a in agents)]:
        if not isinstance(digest, str) or len(digest) != 64 or any(c not in "0123456789abcdef" for c in digest):
            raise ValueError("invalid study fingerprint")
    return data


def _measurement(value):
    return type(value) in (int, float) and 0 <= value <= 2**64 - 1 and math.isfinite(value)


def _check_pass(trial):
    samples = trial["samples"]
    if (trial["requests"] != 100 or trial["turns"] != 100 or trial["tool_calls"] != 0
            or not isinstance(samples, list) or len(samples) != 100
            or not _measurement(trial["startup_ms"]) or not _measurement(trial["elapsed_ms"])):
        raise ValueError("incomplete 100-turn trial")
    for sample in samples:
        if (not _measurement(sample["first_ms"]) or not _measurement(sample["elapsed_ms"])
                or sample["first_ms"] > sample["elapsed_ms"]
                or type(sample["request_bytes"]) is not int or not 0 < sample["request_bytes"] <= 16 << 20
                or (sample.get("idle_mib") is not None and not _measurement(sample["idle_mib"]))):
            raise ValueError("invalid turn measurement")
    expected = 100 * fixture.TOKENS_PER_GENERATION
    observed = (trial.get("fixture_tokens") or {}).get("total")
    if (sum(s["request_bytes"] for s in samples) != trial["prompt_bytes"]
            or round(sum(s["elapsed_ms"] for s in samples), 3) != trial["elapsed_ms"]
            or trial.get("first_ms", samples[0]["first_ms"]) != samples[0]["first_ms"]
            or trial.get("expected_fixture_tokens") != expected
            or observed not in (None, expected)):
        raise ValueError("trial does not match its turn data")


def _check_trial(config, trial):
    agent = trial["agent"]
    if agent not in config["agents"] or trial["status"] not in ("pass", "fail"):
        raise ValueError("unknown agent or trial status")
    expected = dict(helper=config["helper_sha256"][:16], version=config["binary_sha256"][agent][:16],
                    task="long", lane="offline", storage=config["storage"],
                    **fixture.configuration(agent, True))
    if any(trial.get(k) != v for k, v in expected.items()):
        raise ValueError("trial does not match the study configuration")
    if trial["status"] == "pass":
        _check_pass(trial)
    # Only bounded scalar values may survive flattening into the retained rows.
    for key in ("boot", "started", "reason"):
        value = trial.get(key)
        if value is not None and (not isinstance(value, str) or len(value) > 256):
            raise ValueError("invalid trial label")
    for key in ("wall_ms", "startup_ms", "elapsed_ms"):
        if trial.get(key) is not None and not _measurement(trial[key]):
            raise ValueError("invalid trial timing")
    for key in ("prompt_bytes", "output_bytes", "turns", "requests", "tool_calls", "run", "position"):
        value = trial.get(key)
        if value is not None and (type(value) is not int or not _measurement(value)):
            raise ValueError("invalid trial counter")
    for key, value in trial.get("resources", {}).items():
        if value is None:
            continue
        valid = type(value) is bool if key == "swapped" else _measurement(value)
        if not valid:
            raise ValueError("invalid resource measurement")
    total = (trial.get("fixture_tokens") or {}).get("total")
    if total is not None and not _measurement(total):
        raise ValueError("invalid token count")


def trials(directory, config):
    path = directory / "trials.jsonl.gz"
    check_file(path, 256 << 20)
    remaining = MAX_RAW
    with gzip.open(path, "rb") as stream:
        for _ in range(config["rounds"] * len(config["agents"])):
            line = stream.readline(min(MAX_LINE, remaining) + 1)
            remaining -= len(line)
            if not line:
                raise ValueError("incomplete archive")
            if len(line) > MAX_LINE or remaining < 0:
                raise ValueError("oversized trial data")
            trial = json.loads(line)
            _check_trial(config, trial)
            yield trial
        if stream.read(1):
            raise ValueError("extra trial data")
