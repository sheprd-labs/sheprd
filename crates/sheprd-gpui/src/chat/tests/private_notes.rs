use super::{
    overlay::{attach_with, open, poll},
    *,
};
use gpui::{Modifiers, TestAppContext};
use sheprd_chat_protocol::Command;
use sheprd_client::ConnectTarget;

fn private_note(after: Option<EntryId>) -> sheprd_chat_protocol::PrivateNote {
    sheprd_chat_protocol::PrivateNote {
        id: sheprd_chat_protocol::CommandId(
            "12345678-1234-1234-1234-123456789abc".parse().unwrap(),
        ),
        from: EndpointId::random().chat_target(),
        thread: None,
        agent: None,
        after,
        posted_ms: 42,
        text: "All findings fixed".into(),
        pinned: false,
    }
}

#[gpui::test]
fn a_note_in_an_empty_chat_stays_above_the_first_prompt(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut stream = attach_with(&view, &program, snapshot(cursor(1, 0), vec![]), cx);
    let selector = "chat-note-pin-false-12345678-1234-1234-1234-123456789abc";
    let notes = vec![private_note(None)];
    send(
        &mut stream,
        &change(Change::PrivateNotes { notes }, cursor(1, 1)),
    );
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds(selector).is_some()
    });
    let entry = Entry {
        id: EntryId(1),
        kind: EntryKind::User {
            guest: None,
            files: 0,
            note: None,
            text: "Review again".into(),
        },
    };
    send(&mut stream, &change(Change::Push { entry }, cursor(1, 2)));
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds("chat-avatar-1").is_some()
    });
    let note = cx.debug_bounds(selector).unwrap();
    let prompt = cx.debug_bounds("chat-avatar-1").unwrap();
    assert!(note.bottom() <= prompt.top());
}

#[gpui::test]
fn private_note_appears_after_the_review_and_can_be_pinned(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut note = private_note(Some(EntryId(1)));
    let id = note.id;
    let mut stream = attach_with(
        &view,
        &program,
        snapshot(cursor(1, 0), vec![agent(1, "Two findings")]),
        cx,
    );
    let selector = "chat-note-pin-false-12345678-1234-1234-1234-123456789abc";
    let banner = "chat-note-pin-true-12345678-1234-1234-1234-123456789abc";
    poll(&view, &program, cx);
    assert!(cx.debug_bounds(selector).is_none());
    send(
        &mut stream,
        &ServerMessage::Change {
            change: Change::PrivateNotes {
                notes: vec![note.clone()],
            },
            cursor: cursor(1, 1),
        },
    );
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds(selector).is_some()
    });
    assert!(cx.debug_bounds(banner).is_none());
    let point = cx.debug_bounds(selector).unwrap().center();
    cx.simulate_click(point, Modifiers::default());
    poll(&view, &program, cx);
    let Some(ClientMessage::Command { command, .. }) = read(&mut stream) else {
        panic!("missing pin")
    };
    assert_eq!(command, Command::PinPrivateNote { id, pinned: true });
    note.pinned = true;
    send(
        &mut stream,
        &ServerMessage::Change {
            change: Change::PrivateNotes { notes: vec![note] },
            cursor: cursor(1, 2),
        },
    );
    wait_until(|| {
        poll(&view, &program, cx);
        cx.debug_bounds(banner).is_some()
    });
    assert!(cx.debug_bounds(selector).is_some());
}
