#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

fn activity(call: &str, kind: ActivityKind, state: ActivityState, started: u64) -> Activity {
    Activity {
        call_id: call.into(),
        detail: None,
        finished_ms: (state != ActivityState::Running).then_some(started + 41_000),
        hidden_steps: Vec::new(),
        kind,
        label: format!("{call} label"),
        started_ms: started,
        state,
        stoppable: false,
    }
}

fn transcript(activities: Vec<Activity>) -> Transcript {
    Transcript {
        activities,
        ..Transcript::new("Claude")
    }
}

/// `text` without the isolation marks around its numbers.
fn plain(text: &str) -> String {
    text.replace(['\u{2068}', '\u{2069}'], "")
}

#[core::prelude::v1::test]
fn nothing_shows_once_nothing_runs() {
    assert_eq!(summary(&transcript(Vec::new())), None);
    let ended = transcript(vec![activity(
        "a",
        ActivityKind::Shell,
        ActivityState::Finished,
        0,
    )]);
    assert_eq!(summary(&ended), None);
}

#[core::prelude::v1::test]
fn the_summary_counts_what_runs_by_kind() {
    let running = summary(&transcript(vec![
        activity("a", ActivityKind::Subagent, ActivityState::Running, 0),
        activity("b", ActivityKind::Subagent, ActivityState::Running, 0),
        activity("c", ActivityKind::Shell, ActivityState::Running, 0),
        activity("d", ActivityKind::Shell, ActivityState::Killed, 0),
    ]))
    .unwrap();
    assert_eq!(plain(&running), "2 sub-agents \u{b7} 1 shell");
    let one = summary(&transcript(vec![
        activity("a", ActivityKind::Shell, ActivityState::Running, 0),
        activity("b", ActivityKind::Other, ActivityState::Running, 0),
    ]))
    .unwrap();
    assert_eq!(plain(&one), "1 shell \u{b7} 1 task");
}

#[core::prelude::v1::test]
fn running_rows_come_first_then_the_latest_to_end() {
    let transcript = transcript(vec![
        activity("old", ActivityKind::Shell, ActivityState::Finished, 0),
        activity(
            "live",
            ActivityKind::Subagent,
            ActivityState::Running,
            10_000,
        ),
        activity("new", ActivityKind::Shell, ActivityState::Failed, 50_000),
    ]);
    let rows = rows(&transcript);
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, ["live label", "new label", "old label"]);
    assert_eq!(
        plain(&elapsed(rows[0], 74_000)),
        "1m 4s",
        "running counts to now"
    );
    assert_eq!(
        plain(&elapsed(rows[1], 74_000)),
        "41s",
        "ended counts to its end"
    );
    assert_eq!(rows[1].state, ActivityState::Failed);
}
