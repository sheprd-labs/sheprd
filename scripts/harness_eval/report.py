"""Normalize Sheprd ACP turn summaries and render comparable benchmark rows."""

from collections import Counter, defaultdict
from html import escape
from math import ceil, isfinite
from statistics import median

from .resources import swap_status

_TOKEN_KEYS = ("total", "input", "output", "cached", "thought")
_UNKNOWN = "—"


def _turn(agent, raw, adapter):
    counts = {}
    for key in _TOKEN_KEYS:
        value = raw.get(key)
        counts[key] = value if type(value) is int and value >= 0 else None

    # Lumen includes reads in input. The Codex, Pi and Claude bridges
    # already separate them, with cache writes counted as fresh input.
    fresh, cached = counts["input"], counts["cached"]
    if agent == "lumen":
        counts["input"] = (
            fresh - cached
            if fresh is not None and cached is not None and fresh >= cached
            else None
        )
    elif (adapter or agent not in ("codex", "pi", "claude")) and cached != 0:
        # External ACP adapters may use either convention.
        total, output = counts["total"], counts["output"]
        if None in (total, output, fresh, cached):
            counts["input"] = None
        elif total == fresh + output and fresh >= cached:
            counts["input"] = fresh - cached
        elif total != fresh + cached + output:
            counts["input"] = None

    # ACP projection defaults missing thought counts to zero. Neither of
    # these bridges sends a thinking breakdown.
    if not adapter and agent in ("lumen", "pi") and counts["thought"] == 0:
        counts["thought"] = None
    return counts


def usage(agent: str, turns: list[dict | None], *, adapter: bool = False) -> dict | None:
    """Sum one summary per prompt. Missing observations never become zeros.

    Input excludes cache reads. Thought is part of output. Use the bridge's
    reported total independently of the availability of its breakdown.
    """
    if not turns or any(not turn for turn in turns):
        return None
    normalized = [_turn(agent, turn, adapter) for turn in turns]
    result = {}
    for key in _TOKEN_KEYS:
        values = [turn[key] for turn in normalized]
        result[key] = None if None in values else sum(values)
    return result if any(value is not None for value in result.values()) else None


def _number(value):
    if value is None:
        return _UNKNOWN
    return f"{value:.2f}".rstrip("0").rstrip(".")


def _cell(value):
    text = escape(" ".join(str(value).split()), quote=False)
    for char in "\\|`*_[~":
        text = text.replace(char, "\\" + char)
    return text


def _table(lines, title, columns, rows, *, compact=False, left=2):
    if not rows:
        return
    # Some lanes cannot measure whole columns, e.g. live request sizes.
    if compact:
        keep = [i for i in range(len(columns)) if any(r[i] != _UNKNOWN for r in rows)]
        if len(keep) <= 2:
            return
        columns = [columns[i] for i in keep]
        rows = [[r[i] for i in keep] for r in rows]
    lines.extend([f"### {title}", "", "| " + " | ".join(columns) + " |"])
    lines.append("|" + " --- |" * left + " ---: |" * (len(columns) - left))
    for row in rows:
        lines.append("| " + " | ".join(_cell(value) for value in row) + " |")
    lines.append("")


def _group(rows):
    groups = defaultdict(lambda: defaultdict(list))
    for row in rows:
        section = (row["lane"], row.get("model") or "", row.get("reasoning") or "",
                   row.get("wire") or "")
        groups[section][row["task"], row["agent"]].append(row)
    return groups


def _measured(value):
    return type(value) in (int, float) and isfinite(value) and value >= 0


def _total_ms(row):
    """Sum phases within a successful run before computing percentiles."""
    if row["status"] != "pass":
        return None
    phases = [row.get("startup_ms")]
    if row["task"] != "startup":
        phases.append(row.get("elapsed_ms"))
    if row["task"] == "resume":
        phases.append(row.get("resume_ms"))
    return sum(phases) if all(map(_measured, phases)) else None


def _with_resume(row):
    """Resume launches a second process tree after the first has exited."""
    if not row.get("resume_resources"):
        return row
    first = row.get("resources") or {}
    last = row["resume_resources"]
    combined = dict(idle_mib=last.get("idle_mib"),
                    swapped=swap_status(first.get("swapped"), last.get("swapped")))
    for key in ("peak_mib", "cpu_ms", "write_bytes", "context_switches"):
        pair = (first.get(key), last.get(key))
        if all(map(_measured, pair)):
            combined[key] = max(pair) if key == "peak_mib" else sum(pair)
    return dict(row, resources=combined)


def _observed(values, attempts, *, peak=False, distribution=False):
    if not values:
        return _UNKNOWN
    text = _number(max(values) if peak else median(values))
    if distribution and len(values) > 1:
        text += " / " + _number(sorted(values)[ceil(0.95 * len(values)) - 1])
    if len(values) != attempts:
        text += f" ({len(values)})"
    return text


class _Score:
    def __init__(self, rows):
        self.attempts = [dict(_with_resume(r), total_ms=_total_ms(r))
                         for r in rows if r["status"] != "skip"]
        self.skips = len(rows) - len(self.attempts)
        self.passes = sum(r["status"] == "pass" for r in self.attempts)
        self.rate = 100 * self.passes / len(self.attempts) if self.attempts else None

    def samples(self, field, source=None):
        values = []
        for row in self.attempts:
            data = row if source is None else row.get(source) or {}
            value = data.get(field)
            if _measured(value):
                values.append(value)
        return values

    def per_pass(self, field, source=None):
        if not self.passes:
            return None
        values = self.samples(field, source)
        if len(values) != len(self.attempts):
            return None
        return sum(values) / self.passes

    def observed(self, field, source=None, *, peak=False, distribution=False):
        return _observed(self.samples(field, source), len(self.attempts),
                         peak=peak, distribution=distribution)

    def checkpoints(self):
        # The long run marks selected turns with idle PSS. Keep the same
        # checkpoints when memory sampling failed or a run ended early.
        samples = defaultdict(list)
        for row in self.attempts:
            for turn, sample in enumerate(row.get("samples") or [], start=1):
                if "idle_mib" in sample:
                    samples[turn].append(sample)
        for turn, rows in sorted(samples.items()):
            metrics = []
            for field in ("first_ms", "elapsed_ms", "request_bytes", "idle_mib"):
                values = [r[field] for r in rows if _measured(r.get(field))]
                metrics.append(_observed(values, len(self.attempts)))
            yield (turn, *metrics)

    def trend(self):
        # Compare only complete measurements, even when a partial
        # distribution was useful to show in the main report.
        def complete(field, source=None, reduce=median):
            values = self.samples(field, source)
            return reduce(values) if values and len(values) == len(self.attempts) else None

        return (
            self.rate, self.per_pass("elapsed_ms"), self.per_pass("total", "tokens"),
            complete("first_ms"), complete("peak_mib", "resources", max),
            complete("cpu_ms", "resources"),
        )


def _delta(now, before):
    if now is None or before is None:
        return _UNKNOWN
    diff = round(now - before, 2)
    return ("+" if diff > 0 else "") + _number(diff or 0)


def _section(lines, groups, baseline):
    scores, usage_rows, timings, resources, trends = [], [], [], [], []
    issues = Counter()
    checkpoints, costs, calibration = [], [], []
    unverified = False
    any_swapped = False
    for key, rows in sorted(groups.items()):
        for row in rows:
            if row["status"] != "pass":
                issues[(*key, row["status"], row.get("reason") or _UNKNOWN)] += 1
        score = _Score(rows)
        attempts = len(score.attempts)
        if not attempts:
            continue
        if any("fixture_tokens" in r and "expected_fixture_tokens" in r for r in score.attempts):
            calibration.append((*key, score.observed("expected_fixture_tokens"),
                                score.observed("total", "fixture_tokens")))
        if any("estimated_usd" in r or "output_tokens_per_second" in r for r in score.attempts):
            cost = score.per_pass("estimated_usd")
            costs.append((*key, score.observed("output_tokens_per_second"),
                          _UNKNOWN if cost is None else f"{cost:.6f}"))
        unverified |= any(r.get("model_verified") is False or r.get("reasoning_verified") is False
                          for r in score.attempts)
        rate = _number(score.rate) + "%"
        scores.append((
            *key, f"{score.passes}/{attempts}", rate, score.skips,
            _number(score.per_pass("elapsed_ms")), _number(score.per_pass("total", "tokens")),
            _number(score.per_pass("requests")), _number(score.per_pass("tool_calls")),
        ))
        usage_rows.append((
            *key, *(_number(score.per_pass(k, "tokens")) for k in _TOKEN_KEYS[1:]),
            _number(score.per_pass("prompt_bytes")), _number(score.per_pass("output_bytes")),
        ))
        timings.append((
            *key, *(score.observed(k, distribution=True) for k in
                    ("total_ms", "startup_ms", "first_ms", "elapsed_ms",
                     "cancel_ms", "resume_ms", "delivery_ms")),
            score.observed("total", "tokens", distribution=True),
        ))
        checkpoints.extend((*key, *point) for point in score.checkpoints())
        swapped = any((r.get("resources") or {}).get("swapped") for r in score.attempts)
        any_swapped |= swapped
        resources.append((
            *key, score.observed("peak_mib", "resources", peak=True) + (" †" if swapped else ""),
            *(score.observed(k, "resources") for k in
              ("idle_mib", "cpu_ms", "write_bytes", "context_switches")),
        ))
        if baseline is None or key not in baseline:
            continue
        old = _Score(baseline[key])
        if old.attempts:
            changes = zip(score.trend(), old.trend())
            trends.append((*key, f"{old.passes}/{len(old.attempts)}",
                           *(_delta(now, before) for now, before in changes)))

    labels = ("Task", "Agent")
    _table(lines, "Scorecard", (
        *labels, "Pass/attempts", "Pass %", "Skip", "ms/pass", "Tokens/pass",
        "Req/pass", "Tools/pass",
    ), scores)
    if unverified:
        lines.extend(["Some model or reasoning labels could not be confirmed through ACP.", ""])
    _table(lines, "Live throughput and estimated cost", (
        *labels, "Output tokens/s", "USD/pass",
    ), costs, compact=True)
    _table(lines, "Fixture accounting · synthetic tokens", (
        *labels, "Expected", "ACP reported",
    ), calibration)
    _table(lines, "Usage per pass", (
        *labels, "Fresh", "Output", "Cached", "Thought", "Prompt B", "Output B",
    ), usage_rows, compact=True)
    _table(lines, "Distributions · p50 / p95", (
        *labels, "Total ms", "Startup ms", "First text ms", "Elapsed ms", "Cancel ms",
        "Resume ms", "Delivery ms", "Tokens",
    ), timings, compact=True)
    _table(lines, "Turn checkpoints · medians", (
        *labels, "Turn", "First text ms", "Elapsed ms", "Request B", "Idle MiB",
    ), checkpoints)
    _table(lines, "Resources · medians except peak", (
        *labels, "Max peak MiB", "Idle MiB", "CPU ms", "Write B", "Context switches",
    ), resources, compact=True)
    if any_swapped:
        lines.extend(["† Swap detected. Rerun under lower memory pressure.", ""])
    if baseline is not None and scores:
        _table(lines, "Trends · change from baseline", (
            *labels, "Prior pass/attempts", "Pass pp", "ms/pass", "Tokens/pass",
            "First p50 ms", "Max peak MiB", "CPU p50 ms",
        ), trends)
        if not trends:
            lines.extend(["No comparable baseline attempts.", ""])
    # One unavailable adapter often skips every task for the same reason.
    affected = defaultdict(list)
    for (task, agent, status, reason), count in sorted(issues.items()):
        affected[agent, status, reason, count].append(task)
    _table(lines, "Failures and skips", ("Tasks", "Agent", "Status", "Reason", "Count/task"),
           [(", ".join(tasks), *key) for key, tasks in sorted(affected.items())], left=4)


def markdown(rows: list[dict], baseline: list[dict] | None = None) -> str:
    """Compare agents within the same lane, model, reasoning setting and task."""
    lines = ["# ACP harness scorecard", ""]
    if not rows:
        return "\n".join([*lines, "No runs recorded.", ""])
    lines.extend([
        "Per-pass costs include failed attempts and exclude skips. Elapsed time excludes "
        "startup. Total time includes startup, turns and any resume for successful attempts. "
        "Fresh input excludes cache reads. Output includes thought tokens.",
        "",
        "Distributions show median / nearest-rank p95 or a single observation. Parentheses "
        "show sample counts for partial coverage. — means unavailable or undefined.",
        "",
    ])
    previous = _group(baseline) if baseline is not None else None
    sections = _group(rows)
    skipped_only = {section for section, groups in sections.items()
                    if all(r["status"] == "skip" for group in groups.values() for r in group)}
    for section in sorted(sections, key=lambda key: (key in skipped_only, key)):
        groups = sections[section]
        lane, model, reasoning, wire = section
        label = "Offline · simulated usage" if lane == "offline" else "Live · model usage"
        heading = f"## {label} · {_cell(model or 'unknown model')}"
        if wire:
            heading += f" · {_cell(wire)}"
        if reasoning:
            heading += f" · reasoning {_cell(reasoning)}"
        lines.extend([heading, ""])
        _section(lines, groups, previous.get(section, {}) if previous is not None else None)
    return "\n".join(lines)
