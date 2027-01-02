//! Real ACP lifecycle, including stopping just one nested stream.
use super::*;
use sheprd_chat_protocol::{ActivityKind, ActivityState};

pub(super) fn fixture(root: &Path) -> (Chat, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let copy = listener.try_clone().unwrap();
    let server = thread::spawn(move || discover(&copy));
    setup(
        root,
        format!("http://{}/v1", listener.local_addr().unwrap()),
    );
    server.join().unwrap();
    (Chat::open(root, None), listener)
}

pub(super) fn call(index: usize, name: &str, args: Value) -> Value {
    json!({"index":index,"id":format!("call-{index}"),"type":"function",
        "function":{"name":name,"arguments":args.to_string()}})
}
pub(super) fn calls(mut socket: TcpStream, tools: Vec<Value>) {
    delta(&mut socket, json!({"tool_calls":tools}));
    finish(socket, "tool_calls");
}
pub(super) fn permission(chat: &mut Chat, allow: bool) {
    chat.until(|t| !t.permissions.is_empty());
    let p = &chat.transcript.permissions[0];
    assert!(p.allow_option().is_none());
    let permission = p.id;
    let kind = if allow {
        chat::PermissionKind::Other
    } else {
        chat::PermissionKind::RejectOnce
    };
    let option = p
        .options
        .iter()
        .find(|o| o.kind == kind)
        .unwrap()
        .id
        .clone();
    chat.send(chat::Command::Answer { permission, option });
    chat.until(|t| t.permissions.iter().all(|p| p.id != permission));
}
fn start(chat: &mut Chat, listener: &TcpListener) {
    chat.prompt("private parent history");
    let (socket, body) = completion(listener);
    assert!(
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "spawn_agent")
    );
    calls(
        socket,
        vec![call(
            0,
            "spawn_agent",
            json!({"task":"check note","context":"child context","allow_tools":["read_file","run_command","spawn_agent"]}),
        )],
    );
    chat.until(|t| !t.permissions.is_empty());
    let title = &chat.transcript.permissions[0].title;
    assert!(
        title.contains("check note")
            && title.contains("child context")
            && title.contains("fixture-chat")
            && title.contains(&listener.local_addr().unwrap().to_string())
    );
    assert!(chat.transcript.activities.is_empty());
    unused(listener);
}
pub(super) fn unused(listener: &TcpListener) {
    listener.set_nonblocking(true).unwrap();
    assert!(matches!(listener.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    listener.set_nonblocking(false).unwrap();
}
fn child(chat: &mut Chat, listener: &TcpListener) -> (String, TcpStream) {
    start(chat, listener);
    permission(chat, true);
    chat.until(|t| {
        t.activities
            .iter()
            .any(|a| a.kind == ActivityKind::Subagent && a.stoppable && a.is_running())
    });
    let id = chat
        .transcript
        .activities
        .iter()
        .find(|a| a.kind == ActivityKind::Subagent)
        .unwrap()
        .call_id
        .clone();
    let (socket, body) = completion(listener);
    assert!(!body.to_string().contains("private parent history"));
    assert!(body.to_string().contains("child context"));
    let names: Vec<_> = body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["read_file"]);
    (id, socket)
}
fn done(chat: &mut Chat, mut socket: TcpStream) {
    // After three tools Moonkit automatically continues short replies.
    let response = "The parent has reviewed all available results and finished the task.";
    delta(&mut socket, json!({"content":response}));
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
    assert_eq!(answer(&chat.transcript), response);
    assert!(chat.transcript.permissions.is_empty());
    assert!(!chat.transcript.activities.iter().any(|a| a.is_running()));
}

#[test]
fn child_activity_tracks_steps_and_usage_without_merging_private_deltas() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::write(root.path().join("note"), "test note").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, socket) = child(&mut chat, &listener);
    calls(socket, vec![call(0, "read_file", json!({"path":"note"}))]);
    chat.until(|t| !t.permissions.is_empty());
    assert!(chat.transcript.permissions[0].title.contains("Subagent"));
    unused(&listener);
    permission(&mut chat, true);
    let (mut socket, body) = completion(&listener);
    assert!(body.to_string().contains("test note"));
    delta(
        &mut socket,
        json!({"reasoning_content":"child private reasoning","content":"Child result"}),
    );
    finish(socket, "stop");
    chat.until(|t| {
        t.activity(&id)
            .is_some_and(|a| a.state == ActivityState::Finished)
    });
    assert!(chat.transcript.entries.iter().any(|e|matches!(&e.kind,EntryKind::Tool(tool) if tool.parent.as_deref()==Some(&id) && tool.status==chat::ToolStatus::Completed)));
    let (socket, body) = completion(&listener);
    assert!(body.to_string().contains("Child result"));
    assert!(!body.to_string().contains("child private reasoning"));
    done(&mut chat, socket);
    assert!(!chat.transcript.entries.iter().any(|entry| matches!(
        &entry.kind, EntryKind::Thought { text } if text.contains("child private reasoning")
    )));
    assert!(
        chat.transcript
            .entries
            .iter()
            .any(|e| matches!(&e.kind,EntryKind::Turn(t) if t.tokens.is_some_and(|u|u.total==36)))
    );
}

#[test]
fn denied_spawn_makes_no_child_request_or_activity() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    start(&mut chat, &listener);
    permission(&mut chat, false);
    let (socket, body) = completion(&listener);
    assert!(body.to_string().contains("Permission denied"));
    done(&mut chat, socket);
    assert!(chat.transcript.activities.is_empty());
}

#[test]
fn stopping_a_child_withdraws_its_pending_permission_and_parent_can_continue() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, socket) = child(&mut chat, &listener);
    calls(socket, vec![call(0, "read_file", json!({"path":"note"}))]);
    chat.until(|t| !t.permissions.is_empty());
    chat.send(chat::Command::StopActivity {
        call_id: id.clone(),
    });
    chat.until(|t| {
        t.permissions.is_empty()
            && t.activity(&id)
                .is_some_and(|a| a.state == ActivityState::Killed)
    });
    let (socket, body) = completion(&listener);
    assert!(body.to_string().contains("cancelled"));
    done(&mut chat, socket);
}

#[test]
fn cancelling_parent_kills_live_child_without_another_model_request() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, mut socket) = child(&mut chat, &listener);
    delta(&mut socket, json!({"content":"in progress"}));
    chat.send(chat::Command::Cancel);
    chat.until(|t| {
        t.status == Status::Idle
            && t.activity(&id)
                .is_some_and(|a| a.state == ActivityState::Killed)
    });
    assert_eq!(answer(&chat.transcript), "");
    assert!(
        chat.transcript
            .entries
            .iter()
            .any(|e| matches!(&e.kind,EntryKind::Turn(t) if t.end==TurnEnd::Cancelled))
    );
    unused(&listener);
}

#[test]
fn parallel_limit_and_stopping_one_child_preserve_the_other() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    chat.prompt("parallel tasks");
    let (socket, _) = completion(&listener);
    calls(
        socket,
        (0..3)
            .map(|i| call(i, "spawn_agent", json!({"task":format!("independent {i}")})))
            .collect(),
    );
    chat.until(|t| t.permissions.len() == 3);
    permission(&mut chat, true);
    let (_first, _) = completion(&listener);
    chat.until(|t| t.activities.iter().any(|a| a.is_running()));
    let first = chat.transcript.activities[0].call_id.clone();
    permission(&mut chat, true);
    let (mut second, _) = completion(&listener);
    permission(&mut chat, true);
    chat.until(|t| {
        t.entries.iter().any(
            |e| matches!(&e.kind,EntryKind::Tool(tool) if tool.status==chat::ToolStatus::Failed),
        )
    });
    assert_eq!(
        chat.transcript
            .activities
            .iter()
            .filter(|a| a.is_running())
            .count(),
        2
    );
    unused(&listener);
    chat.send(chat::Command::StopActivity {
        call_id: first.clone(),
    });
    chat.until(|t| {
        t.activity(&first)
            .is_some_and(|a| a.state == ActivityState::Killed)
    });
    delta(&mut second, json!({"content":"Surviving result"}));
    finish(second, "stop");
    let (socket, body) = completion(&listener);
    let body = body.to_string();
    assert!(
        body.contains("Surviving result")
            && body.contains("limit reached")
            && body.contains("cancelled")
    );
    done(&mut chat, socket);
    assert!(
        chat.transcript
            .activities
            .iter()
            .any(|a| a.state == ActivityState::Finished)
    );
    unused(&listener);
}

#[test]
fn unauthorized_child_call_cannot_grant_writes_or_nested_spawns() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, socket) = child(&mut chat, &listener);
    calls(
        socket,
        vec![
            call(0, "write_file", json!({"path":"blocked","content":"write"})),
            call(1, "spawn_agent", json!({"task":"go deeper"})),
        ],
    );
    let (mut socket, body) = completion(&listener);
    let results: Vec<_> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .collect();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|m| m.to_string().contains("error")));
    delta(&mut socket, json!({"content":"No grants."}));
    finish(socket, "stop");
    let (socket, _) = completion(&listener);
    done(&mut chat, socket);
    assert_eq!(
        chat.transcript.activity(&id).unwrap().state,
        ActivityState::Finished
    );
    assert!(!root.path().join("blocked").exists());
    unused(&listener);
}

#[test]
fn interrupted_child_is_failed_and_its_partial_text_is_not_a_result() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, mut socket) = child(&mut chat, &listener);
    delta(&mut socket, json!({"content":"Partial child text"}));
    drop(socket);
    chat.until(|t| {
        t.activity(&id)
            .is_some_and(|a| a.state == ActivityState::Failed)
    });
    let (socket, body) = completion(&listener);
    assert!(!body.to_string().contains("Partial child text"));
    done(&mut chat, socket);
    assert_eq!(
        chat.transcript.activity(&id).unwrap().state,
        ActivityState::Failed
    );
    unused(&listener);
}
