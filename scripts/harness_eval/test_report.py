"""Synthetic ACP summaries and benchmark rows only."""

import unittest

from . import report


class UsageTests(unittest.TestCase):
    def test_cache_and_thought_are_counted_once(self):
        codex = dict(total=1200, input=600, cached=400, output=200, thought=50)
        claude = dict(total=2146, input=106, cached=2000, output=40, thought=12)
        for agent, counts in (("codex", codex), ("claude", claude)):
            with self.subTest(agent=agent):
                self.assertEqual(report.usage(agent, [counts]), counts)
        # Lumen counts cached reads in input. Pi, like Claude, separates them.
        for agent, raw_input in (("lumen", 1000), ("pi", 600)):
            with self.subTest(agent=agent):
                raw = dict(codex, input=raw_input, thought=0)
                self.assertEqual(report.usage(agent, [raw]), dict(codex, thought=None))
                self.assertEqual(raw["input"], raw_input)

    def test_add_turns_and_preserve_explicit_zero(self):
        first = dict(total=13, input=10, cached=3, output=3, thought=0)
        second = dict(total=9, input=8, cached=0, output=1, thought=0)
        self.assertEqual(
            report.usage("lumen", [first, second]),
            dict(total=22, input=15, output=4, cached=3, thought=None),
        )
        self.assertEqual(report.usage("codex", [second, second])["thought"], 0)
        self.assertEqual(report.usage("codex", [second, second])["cached"], 0)

    def test_no_partial_totals_or_invented_breakdown(self):
        turn = dict(total=9, input=8, cached=0, output=1, thought=0)
        for turns in ([], [None], [{}], [turn, None], [None, turn], [turn, {}]):
            self.assertIsNone(report.usage("codex", turns))
        self.assertEqual(
            report.usage("codex", [turn, {"total": 4, "output": 2}]),
            dict(total=13, input=None, cached=None, output=3, thought=None),
        )
        broken = dict(total=5, input=3, cached=4, output=2, thought=False)
        self.assertEqual(
            report.usage("lumen", [broken]),
            dict(total=5, input=None, cached=4, output=2, thought=None),
        )

    def test_native_and_adapter_pricing_for_same_agent(self):
        inclusive = dict(total=120, input=100, cached=30, output=20)
        exclusive = dict(inclusive, input=70)
        for agent in ("codex", "pi", "claude"):
            self.assertEqual(report.usage(agent, [exclusive])["input"], 70)
            for turn in (inclusive, exclusive):
                counts = report.usage(agent, [turn], adapter=True)
                self.assertEqual(counts["input"], 70)
                self.assertEqual(counts["input"] + counts["cached"] + counts["output"], 120)

    def test_external_adapter_conventions_resolved_per_turn(self):
        one = dict(total=11, input=9, output=2, cached=5)
        two = dict(total=11, input=4, output=2, cached=5)
        self.assertEqual(
            report.usage("opencode", [one, two]),
            dict(total=22, input=8, output=4, cached=10, thought=None),
        )


def _row(**changes):
    return dict(
        dict(agent="codex", lane="live", model="demo", task="exact", run=1,
             status="pass", requests=1, tool_calls=0, elapsed_ms=10, first_ms=3,
             startup_ms=7, prompt_bytes=300, output_bytes=8,
             tokens=dict(total=50, input=35, cached=5, output=10, thought=2),
             resources=dict(peak_mib=200, idle_mib=130, cpu_ms=35,
                            write_bytes=512, context_switches=70)),
        **changes,
    )


class MarkdownTests(unittest.TestCase):
    def test_failed_attempts_count_and_skips_do_not(self):
        rows = [
            _row(),
            _row(run=2, status="fail", reason="timeout", elapsed_ms=20, tool_calls=2),
            _row(run=3, status="skip", reason="missing binary", elapsed_ms=99),
        ]
        text = report.markdown(rows)
        self.assertIn("| exact | codex | 1/2 | 50% | 1 | 30 | 100 | 2 | 2 |", text)
        self.assertIn("| exact | codex | 70 | 20 | 10 | 4 | 600 | 16 |", text)
        self.assertIn("| exact | codex | fail | timeout | 1 |", text)
        self.assertIn("| exact | codex | skip | missing binary | 1 |", text)
        self.assertNotIn("baseline", text)

    def test_totals_pair_phases_before_taking_percentiles(self):
        rows = [_row(startup_ms=1, elapsed_ms=99), _row(startup_ms=50, elapsed_ms=1),
                _row(startup_ms=99, elapsed_ms=50), _row(status="fail", elapsed_ms=2)]
        text = report.markdown(rows)
        self.assertIn("| Total ms | Startup ms |", text)
        self.assertIn("| exact | codex | 100 / 149 (3) |", text)
        self.assertEqual(report._total_ms(_row(task="startup", elapsed_ms=None)), 7)
        self.assertEqual(report._total_ms(_row(task="resume", resume_ms=23)), 40)
        self.assertIsNone(report._total_ms(_row(task="resume")))
        self.assertIsNone(report._total_ms(_row(startup_ms=None)))

    def test_distributions_and_resource_peaks(self):
        rows = [_row(run=i, elapsed_ms=i, resources=dict(
            peak_mib=i * 2, idle_mib=i, cpu_ms=i * 4, write_bytes=i * 10,
            context_switches=i * 8, swapped=(i == 1),
        )) for i in range(1, 21)]
        rows[0]["cancel_ms"] = 4
        text = report.markdown(rows)
        self.assertIn("| 7 / 7 | 3 / 3 | 10.5 / 19 | 4 (1) | 50 / 50 |", text)
        self.assertIn("| exact | codex | 40 † | 10.5 | 42 | 105 | 84 |", text)
        self.assertIn("Swap detected", text)

    def test_resumed_process_tree_counts_toward_task(self):
        row = _row(resume_ms=23, delivery_ms=2, resume_resources=dict(
            peak_mib=180, idle_mib=110, cpu_ms=15, write_bytes=256,
            context_switches=10,
        ))
        text = report.markdown([row])
        self.assertIn("| 23 | 2 |", text)
        self.assertIn("| exact | codex | 200 | 110 | 50 | 768 | 80 |", text)
        self.assertEqual(row["resources"]["cpu_ms"], 35)

    def test_checkpoints_keep_turn_numbers_and_coverage(self):
        first = dict(first_ms=2, elapsed_ms=10, request_bytes=300, idle_mib=100)
        later = dict(first_ms=5, elapsed_ms=14, request_bytes=900, idle_mib=110)
        rows = [
            _row(task="long", samples=[first, {"first_ms": 4}, later]),
            _row(task="long", run=2, samples=[first], status="fail"),
        ]
        text = report.markdown(rows)
        self.assertIn("| long | codex | 1 | 2 | 10 | 300 | 100 |", text)
        self.assertIn("| long | codex | 3 | 5 (1) | 14 (1) | 900 (1) | 110 (1) |", text)

    def test_live_cost_and_offline_calibration(self):
        rows = [_row(estimated_usd=0.0001, output_tokens_per_second=30, model_verified=False),
                _row(lane="offline", tokens=None, expected_fixture_tokens=240,
                     fixture_tokens={"total": 120})]
        text = report.markdown(rows)
        self.assertIn("could not be confirmed", text)
        self.assertIn("| exact | codex | 30 | 0.000100 |", text)
        self.assertIn("| exact | codex | 240 | 120 |", text)

    def test_no_success_or_attempts(self):
        rows = [_row(status="fail"), _row(agent="pi", status="skip")]
        text = report.markdown(rows)
        self.assertIn("| exact | codex | 0/1 | 0% | 0 | — | — | — | — |", text)
        self.assertIn("| exact | pi | skip | — | 1 |", text)
        self.assertNotIn("0/0", text)
        self.assertIn("No runs recorded", report.markdown([]))

    def test_missing_failed_attempt_metrics_are_not_free(self):
        rows = [_row(), _row(run=2, status="fail", elapsed_ms=None, tokens=None,
                            first_ms=None, resources=None)]
        text = report.markdown(rows, [_row()])
        self.assertIn("| exact | codex | 1/2 | 50% | 0 | — | — | 2 | 0 |", text)
        self.assertIn("| 3 (1) | 10 (1) | 50 (1) |", text)
        self.assertIn("| exact | codex | 1/1 | -50 | — | — | — | — | — |", text)

    def test_match_only_like_for_like_trends(self):
        current = [_row(version="v2"), _row(run=2, status="fail", version="v2")]
        other = [
            _row(lane="offline"), _row(model="larger"), _row(reasoning="high"),
            _row(task="fix"), _row(agent="pi"),
        ]
        self.assertIn("No comparable baseline", report.markdown(current, other))
        old = _row(version="v1", elapsed_ms=30, first_ms=4, tokens={"total": 60},
                   resources=dict(peak_mib=210, cpu_ms=30))
        text = report.markdown(current, [old, *other])
        self.assertIn("| exact | codex | 1/1 | -50 | -10 | +40 | -1 | -10 | +5 |", text)

    def test_live_and_fixture_usage_stay_separate(self):
        rows = [_row(), _row(lane="offline", tokens={"total": 555})]
        text = report.markdown(rows)
        live, offline = text.split("## Offline · simulated usage")
        self.assertIn("## Live · model usage", live)
        self.assertNotIn("555", live)
        self.assertIn("| 555 |", offline)
        self.assertEqual(report.markdown(rows[::-1]), text)

    def test_unavailable_agents_do_not_bury_measurements(self):
        missing = _row(status="skip", model=None, agent="pi", reason="disabled")
        text = report.markdown([missing, dict(missing, task="fix"), _row()])
        self.assertLess(text.index("### Scorecard"), text.index("unknown model"))
        self.assertIn("| exact, fix | pi | skip | disabled | 1 |", text)
        self.assertEqual(text.count("disabled"), 1)

    def test_costs_divide_by_passes_only(self):
        rows = [_row(), _row(run=2), _row(run=3, status="fail", elapsed_ms=5)]
        text = report.markdown(rows)
        self.assertIn("| 2/3 | 66.67% | 0 | 12.5 | 75 | 1.5 | 0 |", text)

    def test_grouped_reasons_do_not_break_tables(self):
        row = _row(status="skip", reason="a|b\n<img>", model="m\n## other")
        text = report.markdown([row, row])
        self.assertIn(r"| skip | a\|b &lt;img&gt; | 2 |", text)
        self.assertNotIn("\n## other", text)


if __name__ == "__main__":
    unittest.main()
