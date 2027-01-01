//! End-to-end routing tests. The management helper, ACP worker, MCP
//! subprocesses, attach socket, and provider transports are all real.
use super::*;

pub(super) struct Endpoint {
    pub(super) listener: TcpListener,
    pub(super) url: String,
    pub(super) choice: String,
    pub(super) other: String,
}

impl Endpoint {
    pub(super) fn save(root: &Path, alias: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let copy = listener.try_clone().unwrap();
        let discovery = thread::spawn(move || discover(&copy));
        let snapshot = manage(root, json!({"op":"snapshot"}));
        assert_eq!(snapshot["supports_routing"], true);
        let result = manage(
            root,
            json!({"op":"save","revision":snapshot["revision"],"draft":{
                "kind":"custom","alias":alias,"endpoint":url
            }}),
        );
        discovery.join().unwrap();
        let models = &result["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["alias"] == alias)
            .unwrap()["models"];
        Self {
            listener,
            url,
            choice: models[0]["choice"].as_str().unwrap().into(),
            other: models[1]["choice"].as_str().unwrap().into(),
        }
    }

    pub(super) fn tune(&self, root: &Path, tuning: Value) {
        let snapshot = manage(root, json!({"op":"snapshot"}));
        manage(
            root,
            json!({"op":"tune","revision":snapshot["revision"],"choice":self.choice,"tuning":tuning}),
        );
    }

    pub(super) fn unused(&self) {
        self.listener.set_nonblocking(true).unwrap();
        assert!(
            matches!(self.listener.accept(), Err(error) if error.kind()==std::io::ErrorKind::WouldBlock)
        );
        self.listener.set_nonblocking(false).unwrap();
    }
}

use super::children::permission as decide;

fn rate_limited(listener: &TcpListener) {
    let (mut stream, body) = request(listener, "POST /v1/chat/completions ");
    assert_eq!(body["stream"], true);
    write!(
        stream,
        "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
}

fn notices(t: &Transcript) -> String {
    t.entries
        .iter()
        .filter_map(|entry| match &entry.kind {
            EntryKind::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn verified_responses_websocket_streams_a_fallback_before_completion() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Original");
    let fallback = Endpoint::save(root, "Backup");
    primary.tune(
        root,
        json!({"tool_mode":"off","fallbacks":[fallback.choice]}),
    );
    fallback.tune(
        root,
        json!({"wire_api":"responses","stream_transport":"websocket"}),
    );
    let mut chat = Chat::open(root, None);
    chat.prompt("use a fallback");
    chat.until(|t| !t.permissions.is_empty());
    assert!(chat.transcript.permissions[0].allow_option().is_none());
    let title = &chat.transcript.permissions[0].title;
    assert!(
        title.contains(&primary.url)
            && title.contains(&fallback.url)
            && title.contains("fixture-chat")
            && title.contains("tool data")
    );
    primary.unused();
    fallback.unused();
    let (release, gate) = crossbeam_channel::bounded(1);
    let url = fallback.url.clone();
    let server = thread::spawn(move || {
        rate_limited(&primary.listener);
        let socket = accept(&fallback.listener);
        let mut ws = tungstenite::accept(socket).unwrap();
        let message = ws.read().unwrap();
        let frame: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
        assert_eq!(frame["type"], "response.create");
        assert_eq!(frame["store"], false);
        assert!(frame.get("stream").is_none());
        assert!(frame.get("response").is_none());
        assert!(frame["input"].is_array());
        assert!(frame["tools"].as_array().is_none_or(Vec::is_empty));
        assert!(frame.to_string().contains("use a fallback"));
        let mut send = |event: Value| {
            ws.send(tungstenite::Message::text(event.to_string()))
                .unwrap()
        };
        send(json!({"type":"response.output_text.delta","delta":"First"}));
        gate.recv_timeout(WAIT).unwrap();
        send(json!({"type":"response.output_text.delta","delta":" second."}));
        send(
            json!({"type":"response.completed","response":{"usage":{"input_tokens":4,"output_tokens":2}}}),
        );
    });
    decide(&mut chat, true);
    chat.until(|t| answer(t) == "First");
    assert!(notices(&chat.transcript).contains(&format!("Trying fallback 1 · {url}")));
    release.send(()).unwrap();
    chat.until(|t| t.status == Status::Idle);
    assert_eq!(answer(&chat.transcript), "First second.");
    assert!(
        notices(&chat.transcript).contains(&format!("Answered by fallback · {url} · fixture-chat"))
    );
    server.join().unwrap();
}

#[test]
fn consent_survives_resume_but_a_changed_route_requires_confirmation() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "A");
    let mut chat = Chat::open(root, None);
    let session = chat.transcript.session.as_ref().unwrap().id.clone();
    let fallback = Endpoint::save(root, "B");
    primary.tune(root, json!({"fallbacks":[fallback.choice]}));
    chat.prompt("decline");
    decide(&mut chat, false);
    chat.until(|t| t.status == Status::Idle);
    primary.unused();
    fallback.unused();
    chat.prompt("approve");
    decide(&mut chat, true);
    let (mut reply, _) = completion(&primary.listener);
    delta(&mut reply, json!({"content":"OK"}));
    finish(reply, "stop");
    chat.until(|t| t.status == Status::Idle);
    drop(chat);
    let mut chat = Chat::open(root, Some(&session));
    chat.prompt("continue");
    let listener = primary.listener.try_clone().unwrap();
    let server = thread::spawn(move || {
        let (mut reply, _) = completion(&listener);
        delta(&mut reply, json!({"content":"Again"}));
        finish(reply, "stop");
    });
    chat.until(|t| t.status == Status::Idle || !t.permissions.is_empty());
    assert_eq!(answer(&chat.transcript), "OKAgain");
    server.join().unwrap();
    primary.tune(root, json!({"fallbacks":[fallback.other]}));
    chat.prompt("changed model");
    chat.until(|t| !t.permissions.is_empty());
    assert!(chat.transcript.permissions[0].title.contains("other"));
    // The old consent must fail if settings change during approval.
    primary.tune(root, json!({"fallbacks":[fallback.choice,fallback.other]}));
    decide(&mut chat, true);
    chat.until(|t| t.status == Status::Idle);
    assert!(notices(&chat.transcript).contains("settings changed"));
    primary.unused();
    fallback.unused();
    chat.prompt("cancel route");
    chat.until(|t| !t.permissions.is_empty());
    chat.send(chat::Command::Cancel);
    chat.until(|t| t.status == Status::Idle);
    primary.unused();
    fallback.unused();
}

// No visible text does not prove that the model did no work. In particular,
// a gateway can lose the upstream response after accepting the full prompt.
#[test]
fn uncertain_delivery_before_output_stops_even_with_an_approved_fallback() {
    for response in [
        "",
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    ] {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let root = tmp.path();
        let primary = Endpoint::save(root, "Primary");
        let fallback = Endpoint::save(root, "Backup");
        primary.tune(root, json!({"fallbacks":[fallback.choice]}));
        let mut chat = Chat::open(root, None);
        chat.prompt("deliver this once");
        decide(&mut chat, true);
        let (mut socket, body) = request(&primary.listener, "POST /v1/chat/completions ");
        assert!(body["messages"].to_string().contains("deliver this once"));
        socket.write_all(response.as_bytes()).unwrap();
        drop(socket);
        chat.until(|t| t.status == Status::Idle);
        assert!(chat.transcript.entries.iter().any(|entry| {
            matches!(&entry.kind, EntryKind::Turn(turn) if turn.end == TurnEnd::Failed)
        }));
        assert!(answer(&chat.transcript).is_empty());
        assert!(!notices(&chat.transcript).contains("Trying fallback"));
        primary.unused();
        fallback.unused();
    }
}

#[test]
fn interrupted_primary_cannot_restart_on_a_fallback() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let fallback = Endpoint::save(root, "Backup");
    primary.tune(root, json!({"fallbacks":[fallback.choice]}));
    let mut chat = Chat::open(root, None);
    chat.prompt("interrupted");
    decide(&mut chat, true);
    let (mut socket, _) = completion(&primary.listener);
    delta(&mut socket, json!({"content":"Already shown"}));
    chat.until(|t| answer(t) == "Already shown");
    drop(socket);
    chat.until(|t| t.status == Status::Idle);
    assert!(
        chat.transcript
            .entries
            .iter()
            .any(|e| matches!(&e.kind,EntryKind::Turn(turn) if turn.end==TurnEnd::Failed))
    );
    primary.unused();
    fallback.unused();
}

#[test]
fn ordered_fallback_keeps_its_tool_loop_and_does_not_replay_side_effects() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let first = Endpoint::save(root, "First");
    let second = Endpoint::save(root, "Second");
    let last = Endpoint::save(root, "Last");
    primary.tune(
        root,
        json!({"fallbacks":[first.choice,second.choice,last.choice]}),
    );
    let mut chat = Chat::open(root, None);
    chat.prompt("try once");
    chat.until(|t| !t.permissions.is_empty());
    assert!(chat.transcript.permissions[0].allow_option().is_none());
    let title = &chat.transcript.permissions[0].title;
    assert!(title.find(&first.url).unwrap() < title.find(&second.url).unwrap());
    decide(&mut chat, true);
    rate_limited(&primary.listener);
    rate_limited(&first.listener);
    let (mut socket, _) = completion(&second.listener);
    delta(&mut socket, json!({"content":"Writing."}));
    chat.until(|t| answer(t) == "Writing.");
    delta(
        &mut socket,
        json!({"tool_calls":[{"index":0,"id":"only","type":"function",
        "function":{"name":"write_file","arguments":json!({"path":"one.txt","content":"one"}).to_string()}}]}),
    );
    finish(socket, "tool_calls");
    chat.until(|t| !t.permissions.is_empty());
    assert!(chat.transcript.permissions[0].title.contains("one.txt"));
    assert!(!root.join("one.txt").exists());
    decide(&mut chat, true);
    let (mut reply, body) = request(&second.listener, "POST /v1/chat/completions ");
    assert!(
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "tool" && m["tool_call_id"] == "only")
    );
    write!(
        reply,
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    drop(reply);
    chat.until(|t| t.status == Status::Idle);
    assert!(
        chat.transcript
            .entries
            .iter()
            .any(|e| matches!(&e.kind,EntryKind::Turn(turn) if turn.end==TurnEnd::Failed))
    );
    assert_eq!(
        std::fs::read_to_string(root.join("one.txt")).unwrap(),
        "one"
    );
    primary.unused();
    first.unused();
    second.unused();
    last.unused();
}

#[test]
fn fallback_history_excludes_private_call_ids_and_reasoning_in_both_directions() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let fallback = Endpoint::save(root, "Backup");
    let mut chat = Chat::open(root, None);
    chat.prompt("initial question");
    let (mut socket, _) = completion(&primary.listener);
    delta(
        &mut socket,
        json!({"reasoning_content":"private-primary-thought"}),
    );
    delta(
        &mut socket,
        json!({"tool_calls":[{"index":0,"id":"private-wire-id","type":"function",
        "function":{"name":"list_files","arguments":"{\"path\":\".\"}"}}]}),
    );
    finish(socket, "tool_calls");
    decide(&mut chat, true);
    let (mut socket, body) = completion(&primary.listener);
    assert!(body.to_string().contains("private-wire-id"));
    delta(&mut socket, json!({"content":"Listed."}));
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
    primary.tune(root, json!({"fallbacks":[fallback.choice]}));
    chat.prompt("continue this chat");
    decide(&mut chat, true);
    rate_limited(&primary.listener);
    let (mut socket, body) = completion(&fallback.listener);
    let body_str = body.to_string();
    assert!(!body_str.contains("private-wire-id") && !body_str.contains("private-primary-thought"));
    assert!(body_str.contains("Listed."));
    let messages = body["messages"].as_array().unwrap();
    let call = messages
        .iter()
        .find_map(|m| m["tool_calls"][0]["id"].as_str())
        .unwrap();
    assert!(
        messages
            .iter()
            .any(|m| m["role"] == "tool" && m["tool_call_id"] == call)
    );
    delta(
        &mut socket,
        json!({"reasoning_content":"private-backup-thought"}),
    );
    delta(&mut socket, json!({"content":"Fallback answer."}));
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
    chat.prompt("back to primary");
    let (mut socket, body) = completion(&primary.listener);
    assert!(body.to_string().contains("Fallback answer."));
    assert!(!body.to_string().contains("private-backup-thought"));
    delta(&mut socket, json!({"content":"Primary answer."}));
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
    assert_eq!(
        answer(&chat.transcript),
        "Listed.Fallback answer.Primary answer."
    );
}

#[test]
fn changing_a_route_while_a_write_is_pending_revokes_dispatch() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let fallback = Endpoint::save(root, "Backup");
    primary.tune(root, json!({"fallbacks":[fallback.choice]}));
    let mut chat = Chat::open(root, None);
    chat.prompt("write");
    decide(&mut chat, true);
    rate_limited(&primary.listener);
    let (mut tool, _) = completion(&fallback.listener);
    delta(
        &mut tool,
        json!({"tool_calls":[{"index":0,"id":"write","type":"function",
        "function":{"name":"write_file","arguments":json!({"path":"revoked.txt","content":"no"}).to_string()}}]}),
    );
    finish(tool, "tool_calls");
    chat.until(|t| !t.permissions.is_empty());
    primary.tune(root, json!({"fallbacks":[]}));
    decide(&mut chat, true);
    chat.until(|t| t.status == Status::Idle);
    assert!(!root.join("revoked.txt").exists());
    assert!(notices(&chat.transcript).contains("settings changed"));
    primary.unused();
    fallback.unused();
}

fn reject_context(listener: &TcpListener) {
    let (mut socket, _) = request(listener, "POST /v1/chat/completions ");
    let body = json!({"error":{"code":"context_length_exceeded"}}).to_string();
    write!(
        socket,
        "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

#[test]
fn context_errors_distinguish_a_rejected_prompt_from_an_incomplete_answer() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let fallback = Endpoint::save(root, "Backup");
    primary.tune(root, json!({"fallbacks":[fallback.choice]}));
    let mut chat = Chat::open(root, None);
    for partial in [true, false] {
        chat.prompt("a question");
        if partial {
            decide(&mut chat, true);
        }
        if partial {
            let (mut socket, _) = completion(&primary.listener);
            delta(&mut socket, json!({"content":"First chunk"}));
            chat.until(|t| answer(t) == "First chunk");
            write!(
                socket,
                "data: {}\n\n",
                json!({"error":{"code":"context_length_exceeded"}})
            )
            .unwrap();
        } else {
            reject_context(&primary.listener);
        }
        chat.until(|t| t.status == Status::Idle);
        let warning = notices(&chat.transcript);
        assert!(
            warning.contains(if partial {
                "reply is incomplete"
            } else {
                "Shorten the prompt"
            }),
            "{warning}"
        );
        assert!(warning.contains("larger context window"));
        assert_eq!(answer(&chat.transcript), "First chunk");
        assert!(
            chat.transcript
                .entries
                .iter()
                .rev()
                .find_map(|e| match &e.kind {
                    EntryKind::Turn(t) => Some(t.end),
                    _ => None,
                })
                .is_some_and(|end| end == TurnEnd::Failed)
        );
        primary.unused();
        fallback.unused();
    }
}

#[path = "auxiliary.rs"]
mod auxiliary;
