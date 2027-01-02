use super::*;

fn counts(n: u64) -> Value {
    json!({
        "inputTokens": 100*n, "cachedInputTokens": 30*n,
        "outputTokens": 20*n, "reasoningOutputTokens": 5*n,
        "totalTokens": 120*n,
    })
}

fn report(bridge: &mut Bridge, turn: &str, total: Value, last: Value) -> Vec<Out> {
    notify(
        bridge,
        "thread/tokenUsage/updated",
        json!({"threadId": THREAD, "turnId": turn, "tokenUsage": {
            "last": last, "total": total, "modelContextWindow": 100_000,
        }}),
    )
}

fn finish(bridge: &mut Bridge, status: &str) -> Value {
    let done = notify(
        bridge,
        "turn/completed",
        json!({"threadId": THREAD, "turn": {"id": "turn-1", "status": status}}),
    );
    response(&done[0], 2).as_ref().unwrap()["usage"].clone()
}

#[test]
fn identical_generations_around_a_tool_count_once_each_and_context_stays_local() {
    let mut bridge = opened();
    prompt(&mut bridge, 2);
    for n in [1, 1, 2, 2] {
        let event = report(&mut bridge, "turn-1", counts(n), counts(1));
        let context = update(&event[0]);
        assert_eq!(context["used"], 120);
        assert_eq!(context["size"], 100_000);
    }
    assert_eq!(
        finish(&mut bridge, "completed"),
        json!({
            "inputTokens": 140, "cachedReadTokens": 60, "outputTokens": 40,
            "thoughtTokens": 10, "totalTokens": 240,
        })
    );
    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(3), counts(1));
    assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 120);
}

#[test]
fn resume_uses_replayed_totals_as_a_baseline_and_never_charges_history() {
    for replay in [false, true] {
        let mut bridge = resumed();
        if replay {
            report(&mut bridge, "old", counts(80), counts(1));
        }
        prompt(&mut bridge, 2);
        assert!(report(&mut bridge, "old", counts(75), counts(1)).is_empty());
        report(&mut bridge, "turn-1", counts(81), counts(1));
        // An update for a child must not advance the parent's baseline.
        notify(
            &mut bridge,
            "thread/tokenUsage/updated",
            json!({
                "threadId":"other", "turnId":"turn-1",
                "tokenUsage":{"last":counts(3), "total":counts(7)},
            }),
        );
        report(&mut bridge, "turn-1", counts(82), counts(1));
        assert_eq!(finish(&mut bridge, "interrupted")["totalTokens"], 240);
    }
}

#[test]
fn compaction_replays_usage_then_estimates_a_new_context() {
    let mut bridge = resumed();
    report(&mut bridge, "old", counts(10), counts(1));
    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(10), counts(1));
    report(&mut bridge, "turn-1", counts(11), counts(1));
    let mut estimate = counts(0);
    estimate["totalTokens"] = json!(8867);
    let event = report(&mut bridge, "turn-1", counts(11), estimate);
    assert_eq!(update(&event[0])["used"], 8867);
    assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 120);
}

#[test]
fn resets_keep_earlier_generations_and_rebase_future_differences() {
    let mut bridge = resumed();
    report(&mut bridge, "old", counts(19), counts(1));
    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(21), counts(1));
    report(&mut bridge, "turn-1", counts(0), counts(1));
    report(&mut bridge, "turn-1", counts(3), counts(1));
    report(&mut bridge, "turn-1", counts(1), counts(1));
    report(&mut bridge, "turn-1", counts(2), counts(1));
    assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 7 * 120);
}

#[test]
fn incomplete_reports_preserve_known_usage_and_avoid_rebilling() {
    let mut bridge = opened();
    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(1), Value::Null);
    for _ in 0..2 {
        report(&mut bridge, "turn-1", json!({}), counts(2));
    }
    report(&mut bridge, "turn-1", counts(4), counts(1));
    report(
        &mut bridge,
        "turn-1",
        Value::Null,
        json!({"inputTokens": 10}),
    );
    assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 480);

    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", json!({}), json!({}));
    assert!(finish(&mut bridge, "completed").is_null());
    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(9), counts(1));
    assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 120);
}

#[test]
fn overflowing_generation_counters_saturate() {
    let mut bridge = opened();
    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(1), counts(1));
    let event = report(
        &mut bridge,
        "turn-1",
        Value::Null,
        json!({"inputTokens":u64::MAX, "outputTokens":u64::MAX}),
    );
    assert_eq!(update(&event[0])["used"], u64::MAX);
    assert_eq!(finish(&mut bridge, "completed")["totalTokens"], u64::MAX);
}

#[test]
fn returning_cumulative_counters_replace_provisional_generations() {
    for mut bridge in [opened(), resumed()] {
        prompt(&mut bridge, 2);
        report(&mut bridge, "turn-1", Value::Null, counts(1));
        report(&mut bridge, "turn-1", Value::Null, counts(1));
        report(&mut bridge, "turn-1", counts(1), counts(1));
        assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 120);
        prompt(&mut bridge, 2);
        report(&mut bridge, "turn-1", counts(2), counts(1));
        report(&mut bridge, "turn-1", Value::Null, counts(2));
        report(&mut bridge, "turn-1", counts(4), counts(2));
        assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 360);
    }
}

#[test]
fn unchanged_compaction_preserves_the_baseline_for_the_next_prompt() {
    let mut bridge = resumed();
    report(&mut bridge, "old", counts(10), counts(1));
    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(10), counts(1));
    assert!(finish(&mut bridge, "completed").is_null());

    prompt(&mut bridge, 2);
    report(&mut bridge, "turn-1", counts(10), counts(1));
    report(&mut bridge, "turn-1", counts(11), counts(1));
    assert_eq!(finish(&mut bridge, "completed")["totalTokens"], 120);
}
