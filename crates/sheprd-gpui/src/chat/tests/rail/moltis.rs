//! A background job can outlive both its launch tool and its parent turn.
use super::*;
use sheprd_chat_protocol::{
    Agent, Choice, ConfigOption, OptionCategory, OptionKind, Permission, PermissionId,
    PermissionOption, Tokens, Tool, ToolKind, ToolStatus, TurnSummary, Usage,
};

fn child(call: &str, label: &str) -> Activity {
    Activity {
        label: label.into(),
        detail: Some("Running · Sample model".into()),
        ..activity(call, ActivityKind::Subagent, true)
    }
}

fn launch(id: u64, job: &Activity, status: ToolStatus) -> Entry {
    Entry {
        id: EntryId(id),
        kind: EntryKind::Tool(Tool {
            call_id: job.call_id.clone(),
            content: vec![],
            kind: ToolKind::Subagent,
            locations: vec![],
            parent: None,
            started_ms: Some(job.started_ms),
            status,
            title: job.label.clone(),
        }),
    }
}

fn jobs(blocked: bool) -> ServerMessage {
    let mut t = Transcript::new(Agent::Moltis.display_name());
    t.status = Status::Idle;
    t.options.push(ConfigOption {
        category: OptionCategory::Model,
        description: None,
        id: "model".into(),
        kind: OptionKind::Select {
            choices: vec![Choice {
                description: None,
                group: None,
                id: "sample".into(),
                name: "Sample model".into(),
            }],
            current: "sample".into(),
        },
        name: "Model".into(),
    });
    let background = child("bg", "Background · Summarize release notes");
    let mut finished = child("past", "Check examples");
    finished.state = ActivityState::Finished;
    finished.detail = Some("Completed · 2 tool calls".into());
    finished.finished_ms = Some(now_ms().saturating_sub(42_000));
    // Even a stale capability from an older helper must not offer Stop.
    t.entries = vec![
        agent(
            1,
            "I’ll check the examples and prepare a summary in the background.",
        ),
        launch(2, &finished, ToolStatus::Completed),
        launch(3, &background, ToolStatus::Completed),
        agent(
            4,
            "The examples match the documentation. The summary is still running.",
        ),
        Entry {
            id: EntryId(5),
            kind: EntryKind::Turn(TurnSummary {
                duration_ms: 23000,
                ended_ms: finished.finished_ms,
                end: Default::default(),
                model: None,
                patch: None,
                tokens: Some(Tokens {
                    input: 1432,
                    output: 242,
                    total: 1674,
                    ..Default::default()
                }),
            }),
        },
    ];
    t.usage = Some(Usage {
        used: 8432,
        size: 32000,
        cost: None,
    });
    t.activities = vec![finished, background];
    if blocked {
        t.status = Status::Working;
        let mut foreground = child("fg", "Review the migration guide");
        foreground.detail = Some("Reading migration.md".into());
        t.entries
            .push(launch(6, &foreground, ToolStatus::InProgress));
        t.activities.push(foreground);
        t.permissions.push(Permission {
            guest: None,
            call_id: Some("read".into()),
            id: PermissionId(99),
            options: vec![PermissionOption {
                id: "allow".into(),
                kind: Default::default(),
                name: "Allow once".into(),
            }],
            question: None,
            title: "Read migration.md".into(),
        });
    }
    ServerMessage::Snapshot {
        cursor: cursor(1, 0),
        transcript: Box::new(t),
    }
}

#[gpui::test]
fn background_job_survives_launch_and_stops_while_idle(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut stream = attach_with(&view, &program, jobs(false), cx);
    assert!(cx.debug_bounds("chat-running").is_some());
    assert!(cx.debug_bounds("chat-credit").is_some());
    assert!(cx.debug_bounds("chat-credit-day").is_none());
    let stop = cx.debug_bounds("chat-rail-stop-bg").unwrap();
    cx.simulate_click(stop.center(), Modifiers::default());
    assert_eq!(
        next_command(&mut stream),
        Command::StopActivity {
            call_id: "bg".into()
        }
    );
}

#[gpui::test]
fn stopping_a_child_preserves_sibling_progress_and_pending_approval(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut stream = attach_with(&view, &program, jobs(true), cx);
    assert!(cx.debug_bounds("chat-waiting").is_some());
    let stop = cx.debug_bounds("chat-rail-stop-fg").unwrap();
    cx.simulate_click(stop.center(), Modifiers::default());
    assert_eq!(
        next_command(&mut stream),
        Command::StopActivity {
            call_id: "fg".into()
        }
    );
    let mut bg = child("bg", "Background · Summarize release notes");
    bg.detail = Some("Writing summary".into());
    send(
        &mut stream,
        &change(Change::Activity { activity: bg }, cursor(1, 1)),
    );
    let mut fg = child("fg", "Review the migration guide");
    fg.state = ActivityState::Killed;
    fg.finished_ms = Some(now_ms());
    fg.detail = Some("Stopped".into());
    send(
        &mut stream,
        &change(Change::Activity { activity: fg }, cursor(1, 2)),
    );
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds("chat-rail-stop-fg").is_none()
    });
    assert!(cx.debug_bounds("chat-waiting").is_some());
    view.read_with(cx, |view, cx| {
        let pane = view.chats.pane("w1:p1").unwrap();
        assert_eq!(
            pane.session.transcript().permissions[0].id,
            PermissionId(99)
        );
        let state = view.chat_mod_state(pane, now_ms(), cx);
        assert_eq!(state.subagents[0].call_id, "bg");
        assert_eq!(
            state.subagents[0].detail.as_deref(),
            Some("Writing summary")
        );
        assert_eq!(state.subagents[1].detail.as_deref(), Some("Stopped"));
        assert!(!state.subagents[1].stoppable);
    });
    // Simulate a late click on a control from the previous frame. The
    // next command must still be the live sibling's stop.
    view.update(cx, |view, cx| view.stop_chat_activity("w1:p1", "fg", cx));
    let stop = cx.debug_bounds("chat-rail-stop-bg").unwrap();
    cx.simulate_click(stop.center(), Modifiers::default());
    assert_eq!(
        next_command(&mut stream),
        Command::StopActivity {
            call_id: "bg".into()
        }
    );
}

#[gpui::test]
fn closed_rail_exposes_only_live_stoppable_work(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    view.update(cx, |view, _| view.config.chat.rail_starts_open = false);
    let program = Program::new();
    let mut message = jobs(true);
    if let ServerMessage::Snapshot { transcript, .. } = &mut message {
        transcript.activities[2].stoppable = false;
    }
    let mut stream = attach_with(&view, &program, message, cx);
    let row = cx.debug_bounds("chat-running").unwrap();
    cx.simulate_click(row.center(), Modifiers::default());
    let opened = Instant::now();
    wait_until(|| {
        poll(&view, &program, cx);
        opened.elapsed() > crate::motion::ENTER * 2
            && cx.debug_bounds("chat-running-table").is_some()
    });
    assert!(cx.debug_bounds("chat-rail-stop-fg").is_none());
    assert!(cx.debug_bounds("chat-rail-stop-past").is_none());
    let stop = cx.debug_bounds("chat-rail-stop-bg").unwrap();
    cx.simulate_click(stop.center(), Modifiers::default());
    assert_eq!(
        next_command(&mut stream),
        Command::StopActivity {
            call_id: "bg".into()
        }
    );
}

#[gpui::test]
fn hidden_subagents_remain_accessible_in_the_running_table(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    view.update(cx, |view, _| view.chat_rail_hidden.push("subagents".into()));
    let program = Program::new();
    let _stream = attach_with(&view, &program, jobs(false), cx);
    assert!(cx.debug_bounds("chat-rail-stop-bg").is_none());
    let row = cx.debug_bounds("chat-running").unwrap();
    cx.simulate_click(row.center(), Modifiers::default());
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds("chat-rail-stop-bg").is_some()
    });
}

#[gpui::test]
fn reconnecting_chat_does_not_offer_or_queue_a_stale_stop(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let stream = attach_with(&view, &program, jobs(false), cx);
    assert!(cx.debug_bounds("chat-rail-stop-bg").is_some());
    drop(stream);
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds("chat-rail-stop-bg").is_none()
    });
    view.update(cx, |view, cx| {
        view.stop_chat_activity("w1:p1", "bg", cx);
        let pane = view.chats.pane_mut("w1:p1").unwrap();
        assert!(!pane.attached());
        assert!(
            pane.session
                .transcript()
                .activity("bg")
                .unwrap()
                .is_running()
        );
        assert!(!pane.session.resend().iter().any(|message| matches!(
            message,
            ClientMessage::Command {
                command: Command::StopActivity { .. },
                ..
            }
        )));
    });
}

#[gpui::test]
fn read_only_running_table_cannot_stop_any_child(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    view.update(cx, |view, _| view.config.chat.rail_starts_open = false);
    let program = Program::new();
    let mut message = jobs(false);
    if let ServerMessage::Snapshot { transcript, .. } = &mut message {
        transcript.read_only = true;
    }
    let _stream = attach_with(&view, &program, message, cx);
    let row = cx.debug_bounds("chat-running").unwrap();
    cx.simulate_click(row.center(), Modifiers::default());
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds("chat-running-table").is_some()
    });
    assert!(cx.debug_bounds("chat-rail-stop-bg").is_none());
}

#[cfg(target_os = "linux")]
mod capture;
