use super::*;
use crate::chat::chats::SendButton;
use sheprd_chat_protocol::{
    Agent, Choice, ConfigOption, OptionCategory, OptionKind, OptionValue, providers::Snapshot,
};

fn options(current: &str) -> Vec<ConfigOption> {
    vec![
        ConfigOption {
            category: OptionCategory::Model,
            id: "model".into(),
            name: "Model".into(),
            description: None,
            kind: OptionKind::Select {
                current: current.into(),
                choices: [("opaque-east", "east"), ("opaque-west", "west")]
                    .into_iter()
                    .map(|(id, host)| Choice {
                        id: id.into(),
                        name: "Studio · demo-chat".into(),
                        group: None,
                        description: Some(format!("https://{host}.example.test/v1")),
                    })
                    .collect(),
            },
        },
        ConfigOption {
            category: OptionCategory::Other,
            id: "refresh_models".into(),
            name: "Refresh models".into(),
            description: None,
            kind: OptionKind::Toggle { current: false },
        },
    ]
}

pub(in crate::chat::tests) fn moltis_models(current: &str) -> ServerMessage {
    let mut transcript = Transcript::new(Agent::Moltis.display_name());
    transcript.options = options(current);
    transcript.status = Status::Idle;
    transcript.entries = vec![agent(1, "The release notes are ready for review.")];
    ServerMessage::Snapshot {
        cursor: cursor(1, 0),
        transcript: Box::new(transcript),
    }
}

fn saved() -> Snapshot {
    Snapshot {
        profile: "sheprd".into(),
        ..Default::default()
    }
}

#[gpui::test]
fn settings_refreshes_each_window_without_replacing_its_selection(cx: &mut TestAppContext) {
    let (east, _east_peer, east_cx) = overlay::open(cx, ConnectTarget::Local);
    let east_program = Program::new();
    let _east_stream =
        overlay::attach_with(&east, &east_program, moltis_models("opaque-east"), east_cx);
    let (west, _west_peer, west_cx) = overlay::open(cx, ConnectTarget::Local);
    let west_program = Program::new();
    let _west_stream =
        overlay::attach_with(&west, &west_program, moltis_models("opaque-west"), west_cx);

    for ssh in [Some("other-host"), None] {
        cx.update(|cx| SheprdWindow::publish_model_choices(ssh, &saved(), cx));
        for (view, choice) in [(&east, "opaque-east"), (&west, "opaque-west")] {
            view.read_with(cx, |window, _| {
                let pane = window.chats.pane("w1:p1").unwrap();
                assert_eq!(pane.updating_models(), ssh.is_none());
                assert_eq!(
                    pane.session
                        .transcript()
                        .current_choice(OptionCategory::Model),
                    Some(choice)
                );
            });
        }
    }
}

#[gpui::test]
fn refresh_and_explicit_endpoint_selection_each_wait_for_worker_options(cx: &mut TestAppContext) {
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut stream = overlay::attach_with(&view, &program, moltis_models("opaque-east"), cx);
    assert!(cx.debug_bounds("chat-more-settings").is_none());
    type_in(&view, "Review the notes", cx);
    view.update(cx, |w, cx| {
        w.models_changed(Some("elsewhere"), &saved(), cx);
        w.models_changed(
            None,
            &Snapshot {
                profile: "simple".into(),
                ..saved()
            },
            cx,
        );
        assert!(!w.chats.pane("w1:p1").unwrap().updating_models());
        w.models_changed(None, &saved(), cx);
    });
    let Some(ClientMessage::Command { id, command, .. }) = read(&mut stream) else {
        panic!()
    };
    assert_eq!(
        command,
        Command::SetOption {
            id: "refresh_models".into(),
            value: OptionValue::Toggle { value: true }
        }
    );
    send(&mut stream, &ServerMessage::Ack { id, rejected: None });
    overlay::poll(&view, &program, cx);
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    assert_eq!(composer_text(&view, cx), "Review the notes");

    send(
        &mut stream,
        &change(
            Change::Options {
                options: options(""),
            },
            cursor(1, 1),
        ),
    );
    wait_until(|| {
        overlay::poll(&view, &program, cx);
        cx.debug_bounds("chat-model-status").is_some()
            && view.read_with(cx, |w, _| !w.chats.pane("w1:p1").unwrap().updating_models())
    });
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    assert_eq!(composer_text(&view, cx), "Review the notes");
    for control in ["chat-setting-model", "chat-menu-row-1"] {
        let button = cx.debug_bounds(control).unwrap();
        cx.simulate_click(button.center(), Modifiers::default());
        overlay::poll(&view, &program, cx);
    }
    let Some(ClientMessage::Command { id, command, .. }) = read(&mut stream) else {
        panic!()
    };
    assert_eq!(
        command,
        Command::SetOption {
            id: "model".into(),
            value: OptionValue::Choice {
                id: "opaque-west".into()
            }
        }
    );
    send(&mut stream, &ServerMessage::Ack { id, rejected: None });
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    assert_eq!(composer_text(&view, cx), "Review the notes");
    send(
        &mut stream,
        &change(
            Change::Options {
                options: options("opaque-west"),
            },
            cursor(1, 2),
        ),
    );
    wait_until(|| {
        overlay::poll(&view, &program, cx);
        cx.debug_bounds("chat-model-status").is_none()
    });
    view.read_with(cx, |w, _| {
        let t = w.chats.pane("w1:p1").unwrap().session.transcript();
        let (_, hint) = models::setting_label(t, &t.options[0]);
        let hint = hint.unwrap();
        assert!(hint.contains("west.example.test") && !hint.contains("opaque"));
    });
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    assert!(
        matches!(read(&mut stream),Some(ClientMessage::Command { command:Command::Prompt {text,..},.. }) if text=="Review the notes")
    );
}

#[gpui::test]
fn changes_during_work_coalesce_and_signout_restores_setup(cx: &mut TestAppContext) {
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    view.update(cx, |view, _| view.config.features.lumen = true);
    let program = Program::new();
    let mut initial = moltis_models("opaque-east");
    if let ServerMessage::Snapshot { transcript, .. } = &mut initial {
        transcript.status = Status::Working;
    }
    let mut stream = overlay::attach_with(&view, &program, initial, cx);
    type_in(&view, "preserve", cx);
    view.update(cx, |w, cx| {
        w.models_changed(None, &saved(), cx);
        w.models_changed(None, &saved(), cx);
        let pane = w.chats.pane_mut("w1:p1").unwrap();
        assert!(pane.updating_models());
        assert!(!pane.follow_models(Instant::now() + Duration::from_secs(30)));
    });
    send(
        &mut stream,
        &change(
            Change::Status {
                status: Status::Idle,
            },
            cursor(1, 1),
        ),
    );
    wait_until(|| {
        overlay::poll(&view, &program, cx);
        view.read_with(cx, |w, _| {
            w.chats.pane("w1:p1").unwrap().session.transcript().status == Status::Idle
        })
    });
    let Some(ClientMessage::Command {
        id,
        command: Command::SetOption { id: key, .. },
        ..
    }) = read(&mut stream)
    else {
        panic!()
    };
    assert_eq!(key, "refresh_models");
    send(&mut stream, &ServerMessage::Ack { id, rejected: None });
    let mut remaining = options("");
    remaining.remove(0);
    send(
        &mut stream,
        &change(Change::Options { options: remaining }, cursor(1, 2)),
    );
    wait_until(|| {
        overlay::poll(&view, &program, cx);
        cx.debug_bounds("chat-setup-models").is_some()
    });
    assert_eq!(composer_text(&view, cx), "preserve");
}

#[gpui::test]
fn older_helpers_never_receive_refresh_and_removed_choices_block_send(cx: &mut TestAppContext) {
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut initial = moltis_models("opaque-east");
    if let ServerMessage::Snapshot { transcript, .. } = &mut initial {
        transcript
            .options
            .retain(|o| o.category == OptionCategory::Model);
    }
    let mut stream = overlay::attach_with(&view, &program, initial, cx);
    type_in(&view, "keep text", cx);
    view.update(cx, |w, cx| {
        w.models_changed(None, &saved(), cx);
        let pane = w.chats.pane("w1:p1").unwrap();
        assert!(!pane.updating_models());
        assert!(pane.model_warning().is_some());
        w.send_chat_composer("w1:p1", cx);
    });
    assert_eq!(composer_text(&view, cx), "keep text");
    let mut restored = saved();
    restored.providers.push(sheprd_client::providers::Provider {
        enabled: true,
        ready: true,
        models: vec![sheprd_client::providers::Model {
            enabled: true,
            choice: "opaque-east".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    view.update(cx, |w, cx| {
        w.models_changed(None, &restored, cx);
        w.send_chat_composer("w1:p1", cx);
    });
    assert!(
        matches!(read(&mut stream),Some(ClientMessage::Command{command:Command::Prompt{text,..},..}) if text=="keep text")
    );
}

#[gpui::test]
fn inactive_pane_accepts_fresh_options_but_times_out_without_them(cx: &mut TestAppContext) {
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = overlay::attach_with(&view, &program, moltis_models("opaque-east"), cx);
    view.update(cx, |w, _| {
        let pane = w.chats.pane_mut("w1:p1").unwrap();
        let now = Instant::now();
        let late = now + Duration::from_secs(30);
        assert!(pane.request_models(None, now));
        assert_eq!(pane.send_button("draft"), SendButton::Off);
        pane.session
            .receive(change(
                Change::Options {
                    options: options("opaque-east"),
                },
                cursor(1, 1),
            ))
            .unwrap();
        assert!(pane.follow_models(late));
        assert!(pane.model_warning().is_none());
        assert_eq!(pane.send_button("draft"), SendButton::Send);
        assert!(pane.request_models(None, now));
        assert!(pane.follow_models(late));
        assert!(!pane.updating_models());
        assert!(pane.model_warning().is_some());
        assert_eq!(pane.send_button("draft"), SendButton::Off);
    });
}
