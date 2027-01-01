//! Private histories through the real worker, including abrupt restarts.
use super::{
    children::{call, calls, permission},
    routing::Endpoint,
    *,
};

pub(super) fn respond(chat: &mut Chat, mut socket: TcpStream) {
    delta(&mut socket, json!({"content":"Complete."}));
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
}

pub(super) fn check_tool(body: &Value, private: bool) {
    let messages = body["messages"].as_array().unwrap();
    let assistant = messages
        .iter()
        .find(|m| m["tool_calls"].is_array())
        .unwrap();
    let tool = messages.iter().find(|m| m["role"] == "tool").unwrap();
    let request = &assistant["tool_calls"][0];
    assert_eq!(tool["tool_call_id"], request["id"]);
    assert!(tool["content"].as_str().unwrap().contains("public result"));
    if private {
        assert_eq!(request["id"], "private-wire-id");
        assert_eq!(request["thought_signature"], "private-signature");
        assert_eq!(assistant["reasoning_content"], "private-reasoning");
    } else {
        assert!(request["id"].as_str().is_some_and(|id| !id.is_empty()));
        let serialized = body.to_string();
        for field in [
            "private-wire-id",
            "private-signature",
            "private-reasoning",
            "denied prompt",
            "stale approval",
        ] {
            assert!(!serialized.contains(field), "{field}");
        }
        assert!(serialized.contains("public prompt"));
    }
}

pub(super) fn read_note(mut socket: TcpStream) {
    delta(
        &mut socket,
        json!({"reasoning_content":"private-reasoning"}),
    );
    let mut read = call(0, "read_file", json!({"path":"note"}));
    read["id"] = "private-wire-id".into();
    read["thought_signature"] = "private-signature".into();
    calls(socket, vec![read]);
}

#[test]
fn private_tool_state_survives_resume_but_never_follows_a_model_switch() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    std::fs::write(root.join("note"), "public result").unwrap();
    let first = Endpoint::save(root, "First");
    let second = Endpoint::save(root, "Second");
    let mut chat = Chat::open(root, None);
    let session = chat.transcript.session.as_ref().unwrap().id.clone();
    chat.select("model", &first.choice);
    chat.prompt("public prompt");
    let (socket, _) = completion(&first.listener);
    read_note(socket);
    permission(&mut chat, true);
    let (socket, body) = completion(&first.listener);
    check_tool(&body, true);
    respond(&mut chat, socket);
    drop(chat);

    let mut chat = Chat::open(root, Some(&session));
    let replay = format!("{:?}", chat.transcript.entries);
    assert!(!replay.contains("private-signature") && !replay.contains("private-wire-id"));
    chat.prompt("same account");
    let (socket, body) = completion(&first.listener);
    check_tool(&body, true);
    respond(&mut chat, socket);
    chat.select("model", &second.choice);
    drop(chat);

    let mut chat = Chat::open(root, Some(&session));
    chat.prompt("denied prompt");
    chat.until(|t| !t.permissions.is_empty());
    let title = &chat.transcript.permissions[0].title;
    assert!(
        title.contains(&first.url) && title.contains(&second.url) && title.contains("tool data")
    );
    first.unused();
    second.unused();
    permission(&mut chat, false);
    chat.until(|t| t.status == Status::Idle);
    second.unused();

    chat.prompt("stale approval");
    chat.until(|t| !t.permissions.is_empty());
    second.tune(root, json!({"tool_mode":"off"}));
    permission(&mut chat, true);
    chat.until(|t| t.status == Status::Idle);
    second.unused();

    chat.prompt("transfer now");
    permission(&mut chat, true);
    let (socket, body) = completion(&second.listener);
    check_tool(&body, false);
    respond(&mut chat, socket);
    drop(chat);
    let mut chat = Chat::open(root, Some(&session));
    chat.prompt("continue here");
    let (socket, body) = completion(&second.listener);
    check_tool(&body, false);
    respond(&mut chat, socket);
    first.unused();
}

pub(super) fn refresh(chat: &mut Chat, choice: &str) {
    chat.send(chat::Command::SetOption {
        id: "refresh_models".into(),
        value: chat::OptionValue::Toggle { value: true },
    });
    chat.until(|t| {
        t.options
            .iter()
            .any(|o| o.id == "model" && o.find_choice(choice).is_some())
    });
    assert!(
        chat.transcript
            .options
            .iter()
            .any(|o| o.id == "refresh_models"
                && matches!(o.kind, chat::OptionKind::Toggle { current: false }))
    );
}

#[test]
fn refresh_after_endpoint_edit_leaves_history_pinned_until_consent() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let mut chat = Chat::open(root, None);
    let first = Endpoint::save(root, "Original");
    refresh(&mut chat, &first.choice);
    first.unused();
    chat.prompt("before moving");
    let (socket, _) = completion(&first.listener);
    respond(&mut chat, socket);

    let snapshot = manage(root, json!({"op":"snapshot"}));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let copy = listener.try_clone().unwrap();
    let discovery = thread::spawn(move || discover(&copy));
    let updated = manage(
        root,
        json!({"op":"save","revision":snapshot["revision"],"draft":{
            "id":snapshot["providers"][0]["id"],"kind":"custom","alias":"Original","endpoint":url
        }}),
    );
    discovery.join().unwrap();
    let choice = updated["default_choice"].as_str().unwrap();
    assert_ne!(choice, first.choice);
    refresh(&mut chat, choice);
    let model = chat
        .transcript
        .options
        .iter()
        .find(|o| o.id == "model")
        .unwrap();
    assert!(matches!(&model.kind,chat::OptionKind::Select{current,..} if current.is_empty()));
    assert_eq!(
        model.find_choice(choice).unwrap().description.as_ref(),
        Some(&url)
    );
    chat.prompt("invalid destination");
    chat.until(|t| t.status == Status::Idle);
    children::unused(&listener);
    chat.select("model", choice);
    chat.prompt("reviewed destination");
    chat.until(|t| !t.permissions.is_empty());
    let title = &chat.transcript.permissions[0].title;
    assert!(title.contains(&first.url) && title.contains(&url));
    children::unused(&listener);
    permission(&mut chat, true);
    let (socket, body) = completion(&listener);
    assert!(body.to_string().contains("before moving"));
    assert!(!body.to_string().contains("invalid destination"));
    respond(&mut chat, socket);
    first.unused();
}

fn interrupt(cancel: bool) {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (mut chat, listener) = children::fixture(root);
    let session = chat.transcript.session.as_ref().unwrap().id.clone();
    chat.prompt("write once");
    let (socket, _) = completion(&listener);
    steer(&mut chat);
    calls(
        socket,
        vec![call(
            0,
            "write_file",
            json!({"path":"wrote.txt","content":"once"}),
        )],
    );
    permission(&mut chat, true);
    let (mut next, body) = completion(&listener);
    assert_eq!(body.to_string().matches("steering message").count(), 1);
    let path = root.join("wrote.txt");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "once");
    std::fs::remove_file(&path).unwrap();
    delta(&mut next, json!({"content":"unfinished answer"}));
    chat.until(|t| answer(t).contains("unfinished answer") && t.queued.is_empty());
    if cancel {
        chat.send(chat::Command::Cancel);
        chat.until(|t| t.status == Status::Idle);
    }
    drop(chat);
    next.set_read_timeout(Some(WAIT)).unwrap();
    assert_eq!(next.read(&mut [0; 1]).unwrap(), 0);
    let mut chat = Chat::open(root, Some(&session));
    children::unused(&listener);
    assert_eq!(
        answer(&chat.transcript).contains("unfinished answer"),
        !cancel
    );
    assert!(
        chat.transcript.entries.iter().any(
            |e| matches!(&e.kind,EntryKind::Notice{text,..} if text.contains("Completed steps"))
        )
    );
    assert!(chat.transcript.entries.iter().any(
        |e| matches!(&e.kind,EntryKind::Tool(tool) if tool.status==chat::ToolStatus::Completed)
    ));
    chat.prompt("continue explicitly");
    let (socket, body) = completion(&listener);
    assert_eq!(body.to_string().matches("steering message").count(), 1);
    assert!(!body.to_string().contains("unfinished answer"));
    assert!(
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "tool" && m["tool_call_id"] == "call-0")
    );
    respond(&mut chat, socket);
    assert!(!path.exists());
    assert!(chat.transcript.permissions.is_empty());
}

#[test]
fn cancellation_after_steering_keeps_completed_steps_only() {
    interrupt(true);
}
#[test]
fn abrupt_exit_does_not_resubmit_writes_or_partial_answers() {
    interrupt(false);
}

fn steer(chat: &mut Chat) {
    chat.send(chat::Command::Prompt {
        text: "steering message".into(),
        attachments: Vec::new(),
        origin: None,
    });
    chat.until(|t| !t.queued.is_empty());
    let id = chat.transcript.queued[0].id;
    chat.send(chat::Command::SteerIfReady { id });
    chat.until(|t| t.queued.iter().any(|q| q.steered));
}

#[test]
fn cancelling_before_a_tool_step_holds_the_unused_steer() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = children::fixture(tmp.path());
    chat.prompt("preserved question");
    let (socket, _) = completion(&listener);
    respond(&mut chat, socket);
    chat.prompt("interrupted question");
    let (mut socket, _) = completion(&listener);
    steer(&mut chat);
    delta(&mut socket, json!({"content":"partial stream"}));
    chat.until(|t| answer(t).contains("partial stream"));
    chat.send(chat::Command::Cancel);
    chat.until(|t| t.status == Status::Idle);
    assert!(
        chat.transcript
            .queued
            .iter()
            .any(|q| q.held && !q.steered && q.text == "steering message")
    );
    children::unused(&listener);
    let id = chat.transcript.queued[0].id;
    chat.send(chat::Command::SendNow { id });
    let (socket, body) = completion(&listener);
    let text = body["messages"].to_string();
    assert!(text.contains("preserved question"));
    assert_eq!(text.matches("steering message").count(), 1);
    assert!(!text.contains("interrupted question") && !text.contains("partial stream"));
    respond(&mut chat, socket);
}
