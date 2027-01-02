//! Both senders' reactions keep their layout anchors on transcript replay.

use crate::chat::tests::{
    overlay::{attach_with, open, poll},
    *,
};
use crate::config::ChatLayoutMode;
use gpui::{TestAppContext, px};
use sheprd_chat_protocol::{
    TurnEnd, TurnSummary,
    reaction::{AGREE, ReplyReaction},
};
use sheprd_client::ConnectTarget;

fn exchange() -> ServerMessage {
    let user = |id, text: &str| Entry {
        id: EntryId(id),
        kind: EntryKind::User {
            text: text.into(),
            files: 0,
            note: None,
            guest: None,
        },
    };
    snapshot(
        cursor(1, 0),
        vec![
            user(1, "Check it"),
            agent(2, "::react 👀\nProceed?"),
            Entry {
                id: EntryId(3),
                kind: EntryKind::Turn(TurnSummary {
                    duration_ms: 10,
                    ended_ms: None,
                    end: TurnEnd::Done,
                    model: None,
                    patch: None,
                    tokens: None,
                }),
            },
            user(4, AGREE),
        ],
    )
}

#[gpui::test]
fn both_reactions_follow_the_selected_layout(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let _stream = attach_with(&view, &program, exchange(), cx);
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.chats.row_preview("w1:p1").unwrap().text.as_deref(),
            Some("Proceed?")
        );
    });
    for &mode in ChatLayoutMode::ALL {
        view.update(cx, |view, cx| {
            view.set_chat_layout_with(mode, |_| Ok(()), cx)
        });
        poll(&view, &program, cx);
        let mut bounds = |id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("{mode:?} missing {id}"))
        };
        let prompt = bounds("chat-message-body-1");
        let answer = bounds("chat-message-body-2");
        let eyes = bounds("chat-reaction-1");
        let thumb = bounds("chat-reaction-2");
        assert!(
            eyes.bottom() <= answer.top(),
            "{mode:?} {eyes:?} {answer:?}"
        );
        assert!(
            thumb.bottom() <= bounds("chat-message-body-4").top(),
            "{mode:?}"
        );
        match mode {
            ChatLayoutMode::Timeline => {
                for (badge, body) in [(eyes, prompt), (thumb, answer)] {
                    assert!(badge.top() >= body.bottom());
                    assert!((badge.left() - body.left()).abs() < px(2.));
                }
            }
            ChatLayoutMode::Bubbles | ChatLayoutMode::IMessage => {
                let bubble = bounds(if mode == ChatLayoutMode::Bubbles {
                    "chat-bubble-1"
                } else {
                    "chat-imessage-1"
                });
                assert!(
                    eyes.top() < bubble.bottom() && eyes.bottom() > bubble.bottom(),
                    "{mode:?} {eyes:?} {bubble:?}"
                );
                assert!((bubble.right() - eyes.right()).abs() < px(12.));
                if mode == ChatLayoutMode::IMessage {
                    let bubble = bounds("chat-imessage-2");
                    assert!(thumb.top() < bubble.bottom() && thumb.bottom() > bubble.bottom());
                    assert!((thumb.left() - bubble.left()).abs() < px(12.));
                } else {
                    assert!(thumb.top() >= answer.bottom());
                }
            }
            ChatLayoutMode::Terminal | ChatLayoutMode::Cards => {
                for (badge, body) in [(eyes, prompt), (thumb, answer)] {
                    assert!(badge.left() >= body.right(), "{mode:?} {badge:?} {body:?}");
                    assert!(badge.top() < body.bottom());
                }
            }
            ChatLayoutMode::Document => {
                let heading = bounds("chat-heading-1");
                assert!(eyes.left() > heading.left() && eyes.right() < heading.center().x);
                assert!(eyes.top() >= heading.top() && eyes.bottom() <= prompt.top());
                assert!(thumb.top() >= answer.bottom());
                assert!(thumb.center().x > answer.center().x);
            }
            ChatLayoutMode::IA => {
                for (badge, body) in [(eyes, prompt), (thumb, answer)] {
                    assert!(
                        badge.left() > body.left() + px(15.) && badge.left() < body.center().x,
                        "{badge:?} {body:?}"
                    );
                    assert!(badge.center().y >= body.top() && badge.center().y <= body.bottom());
                }
            }
            ChatLayoutMode::OpenCode => {
                let block = bounds("chat-opencode-1");
                assert!(eyes.top() >= prompt.bottom() && eyes.bottom() <= block.bottom());
                assert!((eyes.left() - prompt.left()).abs() < px(2.));
                assert!(thumb.top() >= answer.bottom());
            }
        }
        assert!(cx.debug_bounds("chat-react-2").is_none());
    }
}

#[gpui::test]
fn reactions_send_agreement_once_and_show_the_agents_badge(cx: &mut TestAppContext) {
    use sheprd_chat_protocol::{
        Agent, Command, SessionInfo,
        thread::{Thread, ThreadId},
    };

    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let entries = vec![
        Entry {
            id: EntryId(1),
            kind: EntryKind::User {
                text: "What's next?".into(),
                files: 0,
                note: None,
                guest: None,
            },
        },
        agent(2, "::react 👀\nChecking."),
        agent(3, "Should I fix it?"),
        Entry {
            id: EntryId(4),
            kind: EntryKind::Turn(TurnSummary {
                duration_ms: 10,
                ended_ms: None,
                end: TurnEnd::Done,
                model: None,
                patch: None,
                tokens: None,
            }),
        },
    ];
    let mut transcript = Transcript::new("Claude");
    transcript.status = Status::Idle;
    transcript.entries = entries;
    transcript.can_react = true;
    transcript.thread = Some(Thread::new(ThreadId::random(), Agent::Claude));
    transcript.session = Some(SessionInfo {
        restored_entries: Default::default(),
        can_steer: false,
        continued: None,
        cwd: None,
        id: "source".into(),
        title: None,
    });
    let mut stream = attach_with(
        &view,
        &program,
        ServerMessage::Snapshot {
            cursor: cursor(1, 0),
            transcript: Box::new(transcript),
        },
        cx,
    );
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-reaction-1").is_some());
    assert!(cx.debug_bounds("chat-react-2").is_none());
    assert!(cx.debug_bounds("chat-fork-1").is_some());
    assert!(cx.debug_bounds("chat-react-1").is_none());
    assert!(cx.debug_bounds("chat-fork-3").is_none());
    let button = cx.debug_bounds("chat-react-3").unwrap();
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-reaction-3").is_none());
    let proceed = cx.debug_bounds("chat-react-proceed").unwrap();
    let recorded = crate::day_journal::tests::chat_actions(|| {
        cx.simulate_click(proceed.center(), gpui::Modifiers::default());
    });
    assert_eq!(recorded, ["prompt"]);
    match read(&mut stream) {
        Some(ClientMessage::Command {
            command:
                Command::React {
                    reaction: ReplyReaction::Proceed,
                    reply,
                    cursor: at,
                    origin,
                },
            ..
        }) => {
            assert_eq!(reply, EntryId(3));
            assert_eq!(at, cursor(1, 0));
            assert_eq!(origin, TYPED_HERE);
        }
        other => panic!("expected a prompt, got {other:?}"),
    }
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-react-3").is_none());
    assert!(cx.debug_bounds("chat-reaction-3").is_some());
}

#[gpui::test]
fn inline_proceed_is_clickable_after_wrapped_prose(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut message = exchange();
    let ServerMessage::Snapshot { transcript, .. } = &mut message else {
        unreachable!()
    };
    transcript.can_react = true;
    transcript.entries.pop();
    transcript.entries[1] = agent(
        2,
        &format!("{}\n\nProceed?", "An earlier line. ".repeat(12)),
    );
    let mut stream = attach_with(&view, &program, message, cx);
    view.update(cx, |view, cx| {
        view.set_chat_layout_with(ChatLayoutMode::IA, |_| Ok(()), cx)
    });
    poll(&view, &program, cx);
    cx.simulate_input("keep my draft");
    poll(&view, &program, cx);
    let body = cx.debug_bounds("chat-message-body-2").unwrap();
    let button = cx.debug_bounds("chat-react-2").unwrap();
    assert!(button.center().y > body.center().y && button.center().y <= body.bottom());
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-reaction-2").is_none());
    let proceed = cx.debug_bounds("chat-react-proceed").unwrap();
    cx.simulate_click(proceed.center(), gpui::Modifiers::default());
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-react-2").is_none());
    assert!(cx.debug_bounds("chat-reaction-2").is_some());
    view.read_with(cx, |view, cx| {
        let chat = view.chats.pane("w1:p1").unwrap();
        assert_eq!(
            chat.composer.as_ref().unwrap().read(cx).text(),
            "keep my draft"
        );
    });
    assert!(matches!(
        read(&mut stream),
        Some(ClientMessage::Command {
            command: sheprd_chat_protocol::Command::React {
                reply: EntryId(2),
                ..
            },
            ..
        })
    ));
}

#[gpui::test]
fn opening_and_dismissing_the_picker_never_marks_a_reply(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut message = exchange();
    let ServerMessage::Snapshot { transcript, .. } = &mut message else {
        unreachable!()
    };
    transcript.can_react = true;
    transcript.entries.pop();
    let _stream = attach_with(&view, &program, message, cx);
    for &mode in ChatLayoutMode::ALL {
        view.update(cx, |view, cx| {
            view.set_chat_layout_with(mode, |_| Ok(()), cx)
        });
        poll(&view, &program, cx);
        let button = cx.debug_bounds("chat-react-2").unwrap();
        assert!(cx.debug_bounds("chat-reaction-2").is_none());
        cx.simulate_click(button.center(), gpui::Modifiers::default());
        poll(&view, &program, cx);
        let first = cx.debug_bounds("chat-react-proceed").unwrap();
        let last = cx.debug_bounds("chat-react-looking").unwrap();
        assert!(
            first.top() >= button.bottom() || last.bottom() <= button.top(),
            "{mode:?} {button:?} {first:?} {last:?}"
        );
        assert!(first.bottom() < last.top());
        assert!(cx.debug_bounds("chat-reaction-2").is_none());
        let prompt = cx.debug_bounds("chat-message-body-1").unwrap();
        cx.simulate_click(prompt.center(), gpui::Modifiers::default());
        poll(&view, &program, cx);
        assert!(cx.debug_bounds("chat-react-proceed").is_none());
        assert!(cx.debug_bounds("chat-reaction-2").is_none());
        assert!(cx.debug_bounds("chat-react-2").is_some());
    }
}

#[gpui::test]
fn reaction_picker_cancels_and_rejected_choices_restore_suggestions(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut message = exchange();
    let ServerMessage::Snapshot { transcript, .. } = &mut message else {
        unreachable!()
    };
    transcript.can_react = true;
    transcript.entries.pop();
    transcript.entries[1] = agent(2, "Proceed?\n::next Ship");
    let mut stream = attach_with(&view, &program, message, cx);
    poll(&view, &program, cx);
    let button = cx.debug_bounds("chat-react-2").unwrap();
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-react-proceed").is_some());
    cx.simulate_keystrokes("escape");
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-react-proceed").is_none());
    assert!(cx.debug_bounds("chat-reaction-2").is_none());
    for (id, expected) in [
        ("chat-react-disagree", ReplyReaction::Disagree),
        ("chat-react-looking", ReplyReaction::Looking),
        ("chat-react-proceed", ReplyReaction::Proceed),
    ] {
        assert!(cx.debug_bounds("chat-next-0").is_some());
        let button = cx.debug_bounds("chat-react-2").unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::default());
        poll(&view, &program, cx);
        let choice = cx.debug_bounds(id).unwrap();
        cx.simulate_click(choice.center(), gpui::Modifiers::default());
        poll(&view, &program, cx);
        assert!(cx.debug_bounds(id).is_none());
        let Some(ClientMessage::Command {
            id,
            command:
                sheprd_chat_protocol::Command::React {
                    reaction,
                    reply: EntryId(2),
                    ..
                },
        }) = read(&mut stream)
        else {
            panic!("expected reaction")
        };
        assert_eq!(reaction, expected);
        poll(&view, &program, cx);
        assert!(cx.debug_bounds("chat-next-0").is_none());
        assert!(cx.debug_bounds("chat-reaction-2").is_some());
        send(
            &mut stream,
            &ServerMessage::Ack {
                id,
                rejected: Some(sheprd_chat_protocol::Rejection::NotReady),
            },
        );
        wait_until(|| {
            poll(&view, &program, cx);
            cx.debug_bounds("chat-react-2").is_some()
        });
        assert!(cx.debug_bounds("chat-reaction-2").is_none());
    }
}

#[test]
fn streaming_only_invalidates_badges_while_the_opening_line_can_change() {
    let mut session = crate::chat::session::Session::default();
    session.receive(welcome()).unwrap();
    session
        .receive(snapshot(cursor(1, 0), vec![agent(1, "::rea")]))
        .unwrap();
    assert!(session.take_reactions_dirty());
    session
        .receive(change(append(1, "ct 👀"), cursor(1, 1)))
        .unwrap();
    assert!(session.take_reactions_dirty());
    session
        .receive(change(append(1, "\nReady"), cursor(1, 2)))
        .unwrap();
    assert!(session.take_reactions_dirty());
    session
        .receive(change(append(1, "?"), cursor(1, 3)))
        .unwrap();
    assert!(!session.take_reactions_dirty());
}

#[test]
fn brief_authorship_survives_paging_and_late_marks() {
    use sheprd_chat_protocol::{Brief, OutlineTurn, reaction::Reactions};
    let ServerMessage::Snapshot { mut transcript, .. } = exchange() else {
        unreachable!()
    };
    transcript.entries.truncate(2);
    let mut outline = crate::chat::outline::Outline::default();
    let mut reactions = Reactions::default();
    let mut sync = |t: &Transcript, outline: &crate::chat::outline::Outline| {
        reactions.sync(&t.entries, |id| outline.non_personal(t, id));
        reactions.badge(EntryId(1))
    };
    assert!(sync(&transcript, &outline).is_some());
    transcript
        .apply(&Change::Brief {
            brief: Brief {
                entry: EntryId(1),
                from: None,
            },
        })
        .unwrap();
    assert!(sync(&transcript, &outline).is_none());
    transcript.briefs.clear();
    let Some(ClientMessage::Command { id, .. }) = outline.request(EntryId(3)) else {
        unreachable!()
    };
    assert!(outline.receive(
        id,
        vec![OutlineTurn {
            id: EntryId(1),
            personal: Some(false),
            label: "Check it".into(),
            summary: String::new()
        }],
        None
    ));
    assert!(sync(&transcript, &outline).is_none());
}

#[gpui::test]
fn ia_footer_keeps_copy_clear_of_proceed_after_code(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    view.update(cx, |view, cx| {
        view.sidebar_width = Some(150.);
        view.config.sidebar_style.activity_bar = false;
        view.set_chat_layout_with(ChatLayoutMode::IA, |_| Ok(()), cx)
    });
    cx.simulate_resize(gpui::size(px(380.), px(860.)));
    cx.run_until_parked();
    let program = Program::new();
    let mut message = exchange();
    let ServerMessage::Snapshot { transcript, .. } = &mut message else {
        unreachable!()
    };
    transcript.can_react = true;
    transcript.entries.pop();
    transcript.entries[1] = agent(2, "```rust\nlet x = 1;\n```");
    let _stream = attach_with(&view, &program, message, cx);
    selection::acknowledge_size(&view, cx);
    poll(&view, &program, cx);
    let body = cx.debug_bounds("chat-message-body-2").unwrap();
    let button = cx.debug_bounds("chat-react-2").unwrap();
    let copy = cx.debug_bounds("chat-copy-2").unwrap();
    assert!(button.top() >= body.bottom());
    assert!(
        button.right() <= copy.left() || button.bottom() <= copy.top(),
        "{button:?} {copy:?}"
    );
}
