use super::*;

#[gpui::test]
fn sending_a_new_prompt_resumes_following_the_chat(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    let program = Program::new();
    let mut stream = opened(&view, &program, cx);

    // The last reply still looks visible, but a small scroll pauses following.
    wheel(8., cx);
    redraw(&view, cx);
    assert!(behind(&view, cx) > 1.);
    assert!(cx.debug_bounds("chat-jump").is_some());

    cx.simulate_input("One more question");
    cx.simulate_keystrokes("enter");
    match read(&mut stream) {
        Some(ClientMessage::Command {
            command: sheprd_chat_protocol::Command::Prompt { text, .. },
            ..
        }) => assert_eq!(text, "One more question"),
        other => panic!("a prompt, got {other:?}"),
    }

    let prompt = Entry {
        id: EntryId(41),
        kind: EntryKind::User {
            text: "One more question".into(),
            files: 0,
            note: None,
            guest: None,
        },
    };
    send(
        &mut stream,
        &change(Change::Push { entry: prompt }, cursor(1, 1)),
    );
    let reply = agent(42, &"The next reply.\n\n".repeat(12));
    send(
        &mut stream,
        &change(Change::Push { entry: reply }, cursor(1, 2)),
    );
    wait_until(|| {
        poll(&view, &program, cx);
        view.read_with(cx, |view, _| {
            view.chats
                .pane("w1:p1")
                .unwrap()
                .session
                .transcript()
                .entries
                .len()
                == 42
        })
    });
    redraw(&view, cx);

    assert!(behind(&view, cx) <= 1., "the next reply stays in view");
    assert!(!away(&view, cx));
}
