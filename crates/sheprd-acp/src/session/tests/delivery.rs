use super::*;
use sheprd_chat_protocol::{DeliveryTarget, Device, Origin, Via};

fn proposed(h: &mut Harness) -> Command {
    let turn = prompt(h, 1, "Check");
    h.agent_says("Proceed?");
    h.respond(turn, json!({"stopReason": "end_turn"}));
    Command::React {
        reaction: sheprd_chat_protocol::reaction::ReplyReaction::Proceed,
        cursor: h.session.cursor(),
        reply: sheprd_chat_protocol::reaction::latest(h.transcript()).unwrap(),
        origin: Origin::new(Device::Desktop, Via::Local),
    }
}

#[test]
fn reaction_delivers_only_the_selected_prompt() {
    for choice in sheprd_chat_protocol::reaction::ReplyReaction::ALL {
        let mut h = ready();
        let mut command = proposed(&mut h);
        let Command::React { reaction, .. } = &mut command else {
            unreachable!()
        };
        *reaction = choice;
        h.command(1, command);
        assert_eq!(h.session.handled.back().unwrap().1, None);
        let last = h
            .transcript()
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.kind {
                EntryKind::User { text, .. } => Some(text.as_str()),
                _ => None,
            });
        assert_eq!(last, Some(choice.prompt()));
    }
}

#[test]
fn agreement_cannot_follow_a_competing_turn_or_answer_its_permission() {
    let mut h = ready();
    let agreement = proposed(&mut h);
    let turn = prompt(&mut h, 2, "Other work");
    let permission = ask_permission(&mut h, 17);
    h.command(1, agreement.clone());
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::NotReady)
    );
    assert_eq!(h.transcript().permissions[0].id, permission);
    assert!(h.transcript().queued.is_empty());
    h.command(
        2,
        Command::Answer {
            permission,
            option: "deny".into(),
        },
    );
    h.agent_says("Different proposal");
    h.respond(turn, json!({"stopReason":"end_turn"}));
    h.command(1, agreement);
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::NotReady)
    );
    assert!(h.session.turn.is_none());
    assert!(h.transcript().queued.is_empty());
}

#[test]
fn agreement_requires_the_same_cursor_and_reply_and_resends_once() {
    let mut h = ready();
    let agreement = proposed(&mut h);
    for field in 0..3 {
        let mut stale = agreement.clone();
        let Command::React { cursor, reply, .. } = &mut stale else {
            unreachable!()
        };
        match field {
            0 => cursor.epoch = Uuid::new_v4(),
            1 => cursor.seq += 1,
            _ => reply.0 += 1,
        }
        h.command(1, stale);
        assert_eq!(
            h.session.handled.back().unwrap().1,
            Some(Rejection::NotReady)
        );
        assert!(h.session.turn.is_none());
    }
    let id = h.command(1, agreement.clone());
    assert_eq!(h.session.handled.back().unwrap().1, None);
    assert!(h.session.turn.is_some());
    h.input(Input::Command {
        conn: ConnId(2),
        id,
        command: agreement,
    });
    assert!(h.transcript().queued.is_empty());
    assert_eq!(h.transcript().entries.iter().filter(|e| matches!(&e.kind, EntryKind::User {text,..} if text == sheprd_chat_protocol::reaction::AGREE)).count(), 1);
}

#[test]
fn only_the_persons_reaction_lifts_a_reached_time_limit() {
    let mut h = ready();
    let mut reaction = proposed(&mut h);
    h.command(
        1,
        Command::SetTimeLimit {
            seconds: Some(3600),
            loosen: true,
        },
    );
    h.session
        .tick(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    for person in [false, true] {
        assert!(h.transcript().time_limit.unwrap().reached);
        let at = h.session.cursor();
        let Command::React { cursor, origin, .. } = &mut reaction else {
            unreachable!()
        };
        *cursor = at;
        origin.auto = !person;
        h.command(1, reaction.clone());
        let refused = (!person).then_some(Rejection::TimeLimit);
        assert_eq!(h.session.handled.back().unwrap().1, refused);
    }
    assert_eq!(h.transcript().time_limit, None);
}

fn delivery(harness: &Harness) -> Command {
    let chat = harness.transcript();
    Command::DeliverPrompt {
        draft_editor: None,
        target: Box::new(DeliveryTarget {
            epoch: harness.session.cursor().epoch,
            agent: chat.agent.clone(),
            model: chat
                .current_choice(sheprd_chat_protocol::OptionCategory::Model)
                .map(str::to_owned),
            auto_accept: chat.auto_accept,
            seq: None,
        }),
        text: "same".to_owned(),
        attachments: vec![],
        origin: Origin::new(Device::PhoneApp, Via::Lan),
    }
}

#[test]
fn guarded_delivery_rechecks_destination_before_queueing() {
    let mut h = ready();
    prompt(&mut h, 0, "working");
    for field in 0..6 {
        let mut command = delivery(&h);
        let Command::DeliverPrompt { target, text, .. } = &mut command else {
            unreachable!()
        };
        match field {
            0 => target.agent.push('!'),
            1 => target.model = Some("changed".into()),
            2 => target.epoch = Uuid::new_v4(),
            3 => target.auto_accept = !target.auto_accept,
            4 => target.seq = Some(h.session.cursor().seq),
            _ => *text = " /reset".to_owned(),
        }
        h.command(0, command);
        assert!(h.transcript().queued.is_empty());
    }
    let command = delivery(&h);
    let id = h.command(0, command.clone());
    h.input(Input::Command {
        conn: ConnId(0),
        id,
        command: command.clone(),
    });
    assert_eq!(h.transcript().queued.len(), 1);
    assert_eq!(h.transcript().queued[0].id, id);
    h.command(0, command);
    assert_eq!(h.transcript().queued.len(), 2);
    assert!(h.transcript().queued.iter().all(|row| !row.steered));
}

#[test]
fn only_manual_delivery_can_restart_an_exited_agent_and_queue_while_starting() {
    let mut h = harnesses::choosing();
    h.input(Input::AgentExited {
        code: Some(143),
        harness: HarnessId(0),
        stderr: Vec::new(),
    });
    assert!(matches!(
        h.transcript().status,
        Status::Exited { restarts: true, .. }
    ));
    for i in 0..2 {
        let mut automatic = delivery(&h);
        let Command::DeliverPrompt { target, .. } = &mut automatic else {
            unreachable!()
        };
        target.seq = Some(h.session.cursor().seq);
        h.command(0, automatic);
        assert_eq!(
            h.session.handled.back().unwrap().1,
            Some(Rejection::NotReady)
        );
        assert_eq!(h.transcript().queued.len(), i);
        let manual = delivery(&h);
        let id = h.command(0, manual);
        assert_eq!(h.session.handled.back().unwrap().1, None);
        assert_eq!(h.transcript().status, Status::Starting);
        assert!(h.transcript().prompt_delivery_v1);
        assert_eq!(h.transcript().queued[i].id, id);
    }
}

#[test]
fn manual_delivery_cannot_restart_a_closed_chat() {
    let mut h = ready();
    h.input(Input::AgentExited {
        code: Some(1),
        harness: HarnessId(0),
        stderr: Vec::new(),
    });
    assert!(matches!(
        h.transcript().status,
        Status::Exited {
            restarts: false,
            ..
        }
    ));
    let manual = delivery(&h);
    h.command(0, manual);
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::NotReady)
    );
    assert!(h.transcript().queued.is_empty());
}

#[test]
fn automatic_delivery_requires_the_original_cursor() {
    let mut h = ready();
    for stale in [true, false] {
        let mut command = delivery(&h);
        let Command::DeliverPrompt { target, .. } = &mut command else {
            unreachable!()
        };
        target.seq = Some(h.session.cursor().seq + u64::from(stale));
        h.command(0, command);
        assert_eq!(matches!(h.transcript().status, Status::Idle), stale);
    }
}

#[test]
fn only_the_submitted_draft_is_retired() {
    let mut h = ready();
    prompt(&mut h, 0, "working");
    let editor = sheprd_chat_protocol::EditorId::random();
    for (source, words, expected) in [
        (sheprd_chat_protocol::EditorId::random(), "same", "same"),
        (editor, "newer", "newer"),
        (editor, "same", ""),
    ] {
        h.command(
            0,
            Command::SetDraft {
                editor: source,
                text: words.to_owned(),
            },
        );
        let mut command = delivery(&h);
        let Command::DeliverPrompt { draft_editor, .. } = &mut command else {
            unreachable!()
        };
        *draft_editor = Some(editor);
        h.command(0, command);
        assert_eq!(h.transcript().draft.as_ref().unwrap().text, expected);
    }
}

#[test]
fn mobile_edit_preserves_held_order_and_rejects_stale_or_invalid_edits() {
    let mut h = ready();
    prompt(&mut h, 0, "working");
    let prompt = delivery(&h);
    let id = h.command(0, prompt.clone());
    let next = h.command(0, prompt);
    h.command(0, Command::Cancel);
    let token = h.transcript().queued[0].edit_token.unwrap();
    let edit = |edit_token, keep| Command::EditQueued {
        id,
        edit_token,
        text: "edited".into(),
        keep,
        attachments: vec![],
    };
    h.command(0, edit(token, vec![0]));
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::UnknownFile)
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut update = edit(token, vec![]);
    if let Command::EditQueued { attachments, .. } = &mut update {
        attachments.push(sheprd_chat_protocol::Attachment {
            path: file.path().display().to_string(),
        });
    }
    h.command(0, update);
    let rows = &h.transcript().queued;
    assert_eq!((rows[0].id, rows[1].id), (id, next));
    assert!(rows[0].held && rows[1].held);
    assert_eq!(rows[0].text, "edited");
    assert_eq!(rows[0].attachments.len(), 1);
    let current = rows[0].edit_token.unwrap();
    assert_ne!(token, current);
    h.command(0, edit(token, vec![]));
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::UnknownQueued)
    );
    assert_eq!(h.transcript().queued[0].attachments.len(), 1);
    h.command(0, edit(current, vec![]));
    assert!(h.transcript().queued[0].attachments.is_empty());
}

fn bound(h: &Harness, idle_only: bool) -> Command {
    let endpoint = sheprd_chat_protocol::EndpointId::random();
    let key = sheprd_chat_protocol::automation::chat_key(&endpoint, h.transcript()).unwrap();
    Command::BoundPrompt {
        endpoint,
        key,
        idle_only,
        by_hand: false,
        text: "scheduled".into(),
    }
}

#[test]
fn scheduled_prompt_rechecks_approved_settings_at_receipt() {
    for change in 0..5 {
        let mut h = ready();
        let command = bound(&h, false);
        let t = &mut h.session.transcript;
        match change {
            0 => t.agent.push('!'),
            1 => t.session.as_mut().unwrap().id.push('!'),
            2 => t.modes.as_mut().unwrap().current = "plan".into(),
            3 => t.auto_accept = !t.auto_accept,
            _ => {
                h.command(1, Command::SetMode { id: "plan".into() });
            }
        }
        h.command(0, command);
        assert_eq!(
            h.session.handled.back().unwrap().1,
            Some(Rejection::NotReady)
        );
        assert!(h.transcript().queued.is_empty());
        assert!(h.session.turn.is_none());
    }
}

#[test]
fn watch_cannot_queue_behind_a_concurrent_prompt() {
    let mut h = ready();
    let watch = bound(&h, true);
    let scheduled = bound(&h, false);
    prompt(&mut h, 1, "concurrent");
    h.command(0, watch);
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::WatchBusy)
    );
    assert!(h.transcript().queued.is_empty());
    h.command(0, scheduled);
    assert_eq!(h.session.handled.back().unwrap().1, None);
    assert_eq!(h.transcript().queued.len(), 1);

    let mut h = ready();
    let watch = bound(&h, true);
    h.command(0, watch);
    assert_eq!(h.session.handled.back().unwrap().1, None);
    assert!(h.session.turn.is_some());
    // Phones hear of no turn a watch woke.
    assert!(h.transcript().turn.unwrap().automated);
}

/// Late words for a chat that is no longer the one they were meant for.
#[test]
fn only_a_delivery_that_is_taken_lifts_a_reached_time_limit() {
    use std::time::{Duration, Instant};
    let mut h = ready();
    let (seconds, loosen) = (Some(60), true);
    h.command(0, Command::SetTimeLimit { seconds, loosen });
    h.session.tick(Instant::now() + Duration::from_secs(61));
    let mut stale = delivery(&h);
    let Command::DeliverPrompt { target, .. } = &mut stale else {
        unreachable!()
    };
    target.epoch = Uuid::new_v4();
    h.command(0, stale);
    assert!(h.transcript().time_limit.unwrap().reached);
    let command = delivery(&h);
    h.command(0, command);
    assert_eq!(h.transcript().time_limit, None);
}
