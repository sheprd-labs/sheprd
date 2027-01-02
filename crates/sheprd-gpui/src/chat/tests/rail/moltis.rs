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
        view.read_with(cx, |view, _| {
            let session = &view.chats.pane("w1:p1").unwrap().session;
            !session.stopping("fg") && !session.transcript().activity("fg").unwrap().is_running()
        })
    });
    assert!(cx.debug_bounds("chat-rail-stop-fg").is_none());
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
        let before = view.chats.pane("w1:p1").unwrap().error.clone();
        view.stop_chat_activity("w1:p1", "bg", cx);
        let pane = view.chats.pane_mut("w1:p1").unwrap();
        assert!(!pane.attached());
        assert_eq!(pane.error, before);
        assert!(
            !pane
                .session
                .pending_commands()
                .any(|command| matches!(command, Command::StopActivity { .. }))
        );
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

#[gpui::test]
fn stop_is_immediate_and_one_per_child_until_rejected_or_finished(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut stream = attach_with(&view, &program, jobs(true), cx);
    let point = cx.debug_bounds("chat-rail-stop-bg").unwrap().center();
    cx.simulate_click(point, Modifiers::default());
    let Some(ClientMessage::Command {
        id,
        command: Command::StopActivity { call_id },
    }) = read(&mut stream)
    else {
        panic!("expected a stop");
    };
    assert_eq!(call_id, "bg");
    view.update(cx, |view, cx| {
        view.stop_chat_activity("w1:p1", "bg", cx);
        let pane = view.chats.pane("w1:p1").unwrap();
        assert_eq!(
            pane.session
                .pending_commands()
                .filter(|c| matches!(c, Command::StopActivity { .. }))
                .count(),
            1
        );
        let state = view.chat_mod_state(pane, now_ms(), cx);
        let bg = state
            .subagents
            .iter()
            .find(|item| item.call_id == "bg")
            .unwrap();
        assert_eq!(bg.detail.as_deref(), Some("Stopping…"));
        assert!(!bg.stoppable);
    });
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-rail-stop-bg").is_none());
    assert!(cx.debug_bounds("chat-rail-stop-fg").is_some());
    send(
        &mut stream,
        &ServerMessage::Ack {
            id,
            rejected: Some(sheprd_chat_protocol::Rejection::UnknownActivity),
        },
    );
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds("chat-rail-stop-bg").is_some()
    });
    view.update(cx, |view, cx| view.stop_chat_activity("w1:p1", "bg", cx));
    let Some(ClientMessage::Command { id, .. }) = read(&mut stream) else {
        panic!("expected a retry");
    };
    view.update(cx, |view, _| {
        let pane = view.chats.pane_mut("w1:p1").unwrap();
        pane.session
            .receive(ServerMessage::Ack { id, rejected: None })
            .unwrap();
        assert!(pane.session.stopping("bg"), "ack only confirms forwarding");
        pane.session.begin();
        assert!(!pane.session.stopping("bg"));
    });
}

fn replacement() -> ServerMessage {
    let mut message = jobs(false);
    if let ServerMessage::Snapshot { cursor: at, .. } = &mut message {
        *at = cursor(2, 0);
    }
    message
}

#[gpui::test]
fn native_stop_click_does_not_cross_an_epoch(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = attach_with(&view, &program, jobs(false), cx);
    let point = cx.debug_bounds("chat-rail-stop-bg").unwrap().center();
    cx.simulate_mouse_down(point, gpui::MouseButton::Left, Modifiers::default());
    view.update(cx, |view, _| {
        view.chats
            .pane_mut("w1:p1")
            .unwrap()
            .session
            .receive(replacement())
            .unwrap();
    });
    cx.simulate_mouse_up(point, gpui::MouseButton::Left, Modifiers::default());
    view.read_with(cx, |view, _| {
        let session = &view.chats.pane("w1:p1").unwrap().session;
        assert!(
            !session
                .pending_commands()
                .any(|cmd| matches!(cmd, Command::StopActivity { .. }))
        );
    });
}

#[gpui::test]
fn queued_luau_stop_cannot_reach_a_replacement_with_the_same_call_id(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let custom = dir.path().join("stop-rail");
    std::fs::create_dir_all(&custom).unwrap();
    std::fs::write(
        custom.join("mod.toml"),
        "name = 'stop-rail'\napi = 1\nplaces = ['chat_rail']\n",
    )
    .unwrap();
    std::fs::write(
        custom.join("main.luau"),
        r#"
        local ui = require('@sheprd/ui')
        return sheprd.mod {
            watch = { 'chat' },
            init = function() return {} end,
            update = function(state, msg) return state, { sheprd.chat_stop('bg') } end,
            view = function() return ui.text('stop rail') end,
        }"#,
    )
    .unwrap();
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    view.update(cx, |view, _| {
        view.mods = crate::mods::Mods::in_dir(dir.path().to_path_buf());
        view.config.chat.rail = crate::config::ChatRailMode::Mod("stop-rail".into());
    });
    let program = Program::new();
    let _stream = attach_with(&view, &program, jobs(false), cx);
    let pane = "w1:p1";
    view.update(cx, |view, cx| {
        assert!(view.mods.chat_rail.tree_binding(pane).is_some());
        view.send_to_chat_rail(pane, sheprd_mods::Data::from("stop"), cx);
        view.chats
            .pane_mut(pane)
            .unwrap()
            .session
            .receive(replacement())
            .unwrap();
    });
    wait_until(|| {
        poll(&view, &program, cx);
        view.read_with(cx, |view, _| {
            let chat = view.chats.pane(pane).unwrap();
            assert!(!chat.session.stopping("bg"));
            view.mods.chat_rail.answered(pane)
                && view.mods.chat_rail.tree_binding(pane) == chat.activity_binding()
        })
    });
    view.update(cx, |view, cx| {
        view.send_to_chat_rail(pane, sheprd_mods::Data::from("stop"), cx)
    });
    wait_until(|| {
        poll(&view, &program, cx);
        view.read_with(cx, |view, _| {
            view.chats.pane(pane).unwrap().session.stopping("bg")
        })
    });
}

#[gpui::test]
fn hidden_work_of_each_kind_keeps_the_table_available(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let work = vec![
        activity("a", ActivityKind::Subagent, true),
        activity("s", ActivityKind::Shell, true),
        activity("m", ActivityKind::Monitor, true),
        activity("t", ActivityKind::Other, true),
    ];
    let _stream = attach_with(&view, &program, snapshot(work, false), cx);
    for (section, selector) in [
        ("shells", "chat-rail-stop-s"),
        ("monitors", "chat-rail-stop-m"),
        ("tasks", "chat-rail-stop-t"),
        ("subagents", "chat-rail-stop-a"),
    ] {
        view.update(cx, |view, _| {
            view.chat_rail_hidden = vec![section.into()];
            // Start each case fully closed, independent of the previous animation.
            view.chats
                .pane_mut("w1:p1")
                .unwrap()
                .running
                .set(false, crate::motion::now(), true);
        });
        poll(&view, &program, cx);
        assert!(cx.debug_bounds(selector).is_none());
        let point = cx.debug_bounds("chat-running").unwrap().center();
        cx.simulate_click(point, Modifiers::default());
        wait_until(|| {
            poll(&view, &program, cx);
            cx.debug_bounds(selector).is_some()
        });
    }
}
