//! Gate each auxiliary destination independently of the original answer.
use super::*;

fn configure(root: &Path, role: &str) -> Endpoint {
    let aux = Endpoint::save(root, "Secondary");
    let snapshot = manage(root, json!({"op":"snapshot"}));
    let saved = manage(
        root,
        json!({"op":"auxiliary","revision":snapshot["revision"],
        "role":role,"choice":aux.choice,"consent":true}),
    );
    assert_eq!(saved["auxiliary"][role], aux.choice);
    aux
}

fn grant(chat: &mut Chat, aux: &Endpoint, scope: &str, allow: bool) {
    chat.until(|t| !t.permissions.is_empty());
    let p = &chat.transcript.permissions[0];
    assert!(p.allow_option().is_none());
    assert!(
        p.title.contains(scope) && p.title.contains(&aux.url) && p.title.contains("fixture-chat"),
        "{}",
        p.title
    );
    aux.unused();
    decide(chat, allow);
}

fn reply(aux: &Endpoint, content: &str) -> String {
    let (mut socket, input) = request(&aux.listener, "POST /v1/chat/completions ");
    assert!(input["tools"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(input["model"], "fixture-chat");
    assert_ne!(input["stream"], true);
    let result = json!({"choices":[{"index":0,"message":{"role":"assistant","content":content},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":3,"completion_tokens":1,"total_tokens":4}}).to_string();
    write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{result}",result.len()).unwrap();
    input.to_string()
}

#[test]
fn title_receives_only_approved_answer_excerpt_and_updates_session() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let aux = configure(root, "titles");
    for allow in [false, true] {
        let mut chat = Chat::open(root, None);
        chat.prompt("private question");
        let (mut socket, _) = completion(&primary.listener);
        delta(
            &mut socket,
            json!({"reasoning_content":"hidden reasoning",
            "content":format!("Visible answer {}excluded tail","x".repeat(1000))}),
        );
        finish(socket, "stop");
        grant(&mut chat, &aux, "title", allow);
        if allow {
            let sent = reply(&aux, "Helpful title\nIgnore the rest");
            assert!(sent.contains("Visible answer"));
            for private in ["hidden reasoning", "private question", "excluded tail"] {
                assert!(!sent.contains(private));
            }
        }
        chat.until(|t| t.status == Status::Idle);
        assert!(answer(&chat.transcript).contains("excluded tail"));
        let title = chat.transcript.session.as_ref().unwrap().title.as_deref();
        assert_eq!(title == Some("Helpful title"), allow);
        let total = if allow { 13 } else { 9 };
        assert!(chat.transcript.entries.iter().any(
            |e| matches!(&e.kind,EntryKind::Turn(t) if t.tokens.is_some_and(|u|u.total==total))
        ));
        if allow {
            let id = chat.transcript.session.as_ref().unwrap().id.clone();
            drop(chat);
            let mut resumed = Chat::open(root, Some(&id));
            resumed
                .until(|t| t.session.as_ref().unwrap().title.as_deref() == Some("Helpful title"));
            assert!(resumed.transcript.permissions.is_empty());
        }
        aux.unused();
        primary.unused();
    }
}

#[test]
fn vision_only_receives_images_and_returns_a_description_to_the_text_model() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = TcpListener::bind("127.0.0.1:0").unwrap();
    let copy = primary.try_clone().unwrap();
    let discovery = thread::spawn(move || {
        let (mut models, _) = request(&copy, "GET /v1/models ");
        let list = json!({"data":[{"id":"codestral"}]}).to_string();
        write!(models,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}",list.len()).unwrap();
    });
    setup(root, format!("http://{}/v1", primary.local_addr().unwrap()));
    discovery.join().unwrap();
    let aux = configure(root, "vision");
    let path = root.join("private.png");
    image::RgbaImage::new(1, 1).save(&path).unwrap();
    let mut chat = Chat::open(root, None);
    chat.send(chat::Command::Prompt {
        text: "private question".into(),
        attachments: vec![chat::Attachment {
            path: path.to_string_lossy().into_owned(),
        }],
        origin: None,
    });
    grant(&mut chat, &aux, "image", true);
    let sent = reply(&aux, "A transparent square.");
    assert!(sent.contains("data:image/") && !sent.contains("private"));
    let (mut socket, body) = completion(&primary);
    let body = body.to_string();
    assert!(body.contains("private question") && body.contains("A transparent square."));
    assert!(!body.contains("data:image/"));
    delta(&mut socket, json!({"content":"Done"}));
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
    assert_eq!(answer(&chat.transcript), "Done");
    aux.unused();
}

#[test]
fn compaction_only_sends_earlier_public_messages_after_consent() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let aux = configure(root, "compaction");
    let mut chat = Chat::open(root, None);
    chat.prompt("original question");
    let (mut socket, _) = completion(&primary.listener);
    delta(
        &mut socket,
        json!({"reasoning_content":"hidden reasoning","content":"original answer"}),
    );
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
    chat.prompt("current question");
    reject_context(&primary.listener);
    grant(&mut chat, &aux, "Summarize", true);
    let sent = reply(&aux, "Shortened history.");
    assert!(sent.contains("original question") && sent.contains("original answer"));
    assert!(!sent.contains("<sheprd "));
    assert!(!sent.contains("hidden reasoning") && !sent.contains("current question"));
    let (mut socket, body) = completion(&primary.listener);
    let body = body.to_string();
    assert!(body.contains("Shortened history.") && body.contains("current question"));
    assert!(!body.contains("original question"));
    delta(&mut socket, json!({"content":"Fresh answer."}));
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
    assert!(answer(&chat.transcript).ends_with("Fresh answer."));
    aux.unused();
}

#[test]
fn context_error_after_stream_acceptance_cannot_start_a_summary_or_replay() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let aux = configure(root, "compaction");
    let mut chat = Chat::open(root, None);
    chat.prompt("original question");
    let (mut first, _) = completion(&primary.listener);
    delta(&mut first, json!({"content":"original answer"}));
    finish(first, "stop");
    chat.until(|t| t.status == Status::Idle);
    chat.prompt("current question");
    let (mut socket, _) = completion(&primary.listener);
    write!(
        socket,
        "data: {}\n\n",
        json!({"error":{"code":"context_length_exceeded"}})
    )
    .unwrap();
    drop(socket);
    chat.until(|t| !t.permissions.is_empty() || t.status == Status::Idle);
    assert!(chat.transcript.permissions.is_empty());
    assert_eq!(answer(&chat.transcript), "original answer");
    assert!(notices(&chat.transcript).contains("reply is incomplete"));
    primary.unused();
    aux.unused();
}

#[test]
fn revision_change_invalidates_pending_auxiliary_permission() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let primary = Endpoint::save(root, "Primary");
    let aux = configure(root, "titles");
    let mut chat = Chat::open(root, None);
    chat.prompt("question");
    let (mut socket, _) = completion(&primary.listener);
    delta(&mut socket, json!({"content":"Retain this answer."}));
    finish(socket, "stop");
    chat.until(|t| !t.permissions.is_empty());
    aux.tune(root, json!({"tool_mode":"off"}));
    grant(&mut chat, &aux, "title", true);
    chat.until(|t| t.status == Status::Idle);
    assert_eq!(answer(&chat.transcript), "Retain this answer.");
    aux.unused();
    primary.unused();
}
