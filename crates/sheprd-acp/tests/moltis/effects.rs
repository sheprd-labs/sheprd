//! Deliberately stop a real worker between a workspace effect and the
//! end of a batch. An outstanding third approval keeps the batch open.
use super::{
    children::{call, calls, fixture, permission, unused},
    continuity::respond,
    restart::{kill, record, reject_stale},
    *,
};
use std::{fs, os::unix::fs::MetadataExt};

fn changed(root: &Path, path: &str, expected: &str) {
    let start = Instant::now();
    while fs::read_to_string(root.join(path)).as_deref().ok() != Some(expected) {
        assert!(start.elapsed() < WAIT, "missing effect: {path}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn write(index: usize, path: &str) -> Value {
    call(
        index,
        "write_file",
        json!({"path":path,"content":"sensitive file contents"}),
    )
}

fn notice(transcript: &Transcript) -> bool {
    transcript.entries.iter().any(|entry|
        matches!(&entry.kind,EntryKind::Notice{text,..} if text.contains("effects are uncertain")))
}

fn review(chat: &mut Chat, listener: &TcpListener, prompt: &str) {
    chat.prompt(prompt);
    chat.until(|t| !t.permissions.is_empty());
    let question = &chat.transcript.permissions[0];
    assert!(question.title.contains("effects are uncertain"));
    assert!(question.title.contains("created.txt"));
    assert!(!question.title.contains("sensitive file contents"));
    assert!(question.allow_option().is_none());
    unused(listener);
}

// Use a separate worker subprocess here so killing it cannot merely
// close the parent's stdin and give the worker a chance to clean up.
fn crash(root: &Path, listener: &TcpListener, id: &str) {
    let mut worker = Process(
        binary(root)
            .arg("moltis-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stdin = worker.0.stdin.take().unwrap();
    let stdout = worker.0.stdout.take().unwrap();
    let (tx, rx) = crossbeam_channel::bounded(16);
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                break;
            };
            if tx.send(frame).is_err() {
                break;
            }
        }
    });
    let mut send = |frame: Value| {
        writeln!(stdin, "{frame}").unwrap();
        stdin.flush().unwrap()
    };
    let next = || rx.recv_timeout(WAIT).unwrap();
    send(
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}),
    );
    assert!(next()["result"].is_object());
    send(
        json!({"jsonrpc":"2.0","id":2,"method":"session/load","params":{"sessionId":id,"cwd":root,"mcpServers":[]}}),
    );
    loop {
        let frame = next();
        if frame["id"] == 2 {
            assert!(frame["result"].is_object());
            break;
        }
    }
    send(
        json!({"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"sessionId":id,"prompt":[{"type":"text","text":"interrupted request"}]}}),
    );
    let (socket, _) = completion(listener);
    calls(
        socket,
        vec![
            write(0, "created.txt"),
            call(
                1,
                "multi_edit",
                json!({"path":"edited.txt","edits":[{"old":"original","new":"changed"}]}),
            ),
            write(2, "unapproved.txt"),
        ],
    );
    let mut asked = 0;
    while asked < 3 {
        let frame = next();
        if frame["method"] != "session/request_permission" {
            continue;
        }
        asked += 1;
        let p = &frame["params"];
        if p["toolCall"]["title"]
            .as_str()
            .unwrap()
            .contains("unapproved.txt")
        {
            continue;
        }
        let allow = p["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == "Allow once")
            .unwrap();
        send(
            json!({"jsonrpc":"2.0","id":frame["id"],"result":{"outcome":{"outcome":"selected","optionId":allow["optionId"]}}}),
        );
    }
    changed(root, "created.txt", "sensitive file contents");
    changed(root, "edited.txt", "changed");
    assert!(!root.join("unapproved.txt").exists());
    unused(listener);
    worker.0.kill().unwrap();
    assert!(!worker.0.wait().unwrap().success());
    drop(rx);
    reader.join().unwrap();
}

// Optionally verify downgrade safety using an actual pre-marker binary.
fn check_downgrade(root: &Path, id: &str) {
    let Some(executable) = std::env::var_os("SHEPRD_ACP_TEST_PREVIOUS_HELPER") else {
        return;
    };
    let mut child = binary_at(root, executable)
        .arg("moltis-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for frame in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"session/load","params":{"sessionId":id,"cwd":root,"mcpServers":[]}}),
    ] {
        writeln!(input, "{frame}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<_> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter::<Value>()
        .map(Result::unwrap)
        .collect();
    assert_eq!(replies[0]["id"], 1);
    assert!(replies[0]["result"].is_object());
    assert_eq!(replies[1]["id"], 2);
    assert!(replies[1]["error"].is_object());
}

#[test]
fn killed_parallel_batch_requires_manual_review_even_after_denial_and_restart() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    fs::write(root.join("edited.txt"), "original").unwrap();
    let (mut chat, listener) = fixture(root);
    chat.prompt("known history");
    let (socket, _) = completion(&listener);
    respond(&mut chat, socket);
    let id = kill(chat, root);
    let saved = record(root, &id);
    let previous = fs::read(&saved).unwrap();
    crash(root, &listener, &id);
    let paused = saved.with_extension("paused");
    let pending = saved.with_extension("pending");
    assert!(!saved.exists());
    check_downgrade(root, &id);
    assert_eq!(fs::read(&paused).unwrap(), previous);
    let marker = fs::read_to_string(&pending).unwrap();
    assert_eq!(fs::metadata(&pending).unwrap().mode() & 0o077, 0);
    assert!(marker.contains("created.txt") && marker.contains("edited.txt"));
    for value in [
        "sensitive file contents",
        "original",
        "changed",
        "unapproved.txt",
        "interrupted request",
        "call-0",
    ] {
        assert!(!marker.contains(value));
    }
    let mut chat = Chat::open(root, Some(&id));
    chat.until(notice);
    assert_eq!(answer(&chat.transcript), "Complete.");
    assert!(chat.transcript.permissions.is_empty());
    chat.select("tools", "off");
    assert!(!saved.exists());
    review(&mut chat, &listener, "denied recovery");
    assert!(chat.transcript.permissions[0].title.contains("edited.txt"));
    permission(&mut chat, false);
    chat.until(|t| t.status == Status::Idle);
    unused(&listener);
    review(&mut chat, &listener, "cancelled recovery");
    let old = chat.transcript.permissions[0].clone();
    let option = old
        .options
        .iter()
        .find(|o| o.kind == chat::PermissionKind::Other)
        .unwrap()
        .id
        .clone();
    chat.send(chat::Command::Cancel);
    chat.until(|t| t.status == Status::Idle && t.permissions.is_empty());
    let id = kill(chat, root);
    assert!(!saved.exists());
    // Leave an observable difference so replay of either mutation fails the test.
    fs::remove_file(root.join("created.txt")).unwrap();
    fs::write(root.join("edited.txt"), "original").unwrap();
    let mut chat = Chat::open(root, Some(&id));
    chat.until(notice);
    review(&mut chat, &listener, "only this new question");
    reject_stale(&mut chat, old.id, option);
    unused(&listener);
    permission(&mut chat, true);
    let (socket, body) = completion(&listener);
    assert!(body.get("tools").is_none());
    let text = body["messages"].to_string();
    assert!(text.contains("known history") && text.contains("only this new question"));
    for hidden in [
        "interrupted request",
        "denied recovery",
        "cancelled recovery",
        "created.txt",
        "edited.txt",
        "sensitive file contents",
    ] {
        assert!(!text.contains(hidden), "{hidden}");
    }
    respond(&mut chat, socket);
    assert!(saved.exists() && !pending.exists() && !paused.exists());
    assert!(!root.join("created.txt").exists() && !root.join("unapproved.txt").exists());
    assert_eq!(
        fs::read_to_string(root.join("edited.txt")).unwrap(),
        "original"
    );
    let id = kill(chat, root);
    let chat = Chat::open(root, Some(&id));
    assert!(!notice(&chat.transcript));
    unused(&listener);
}

#[test]
fn cancelling_a_partial_batch_gates_the_live_chat_and_resumed_chat() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (mut chat, listener) = fixture(root);
    chat.prompt("partial batch");
    let (socket, _) = completion(&listener);
    calls(
        socket,
        vec![write(0, "created.txt"), write(1, "unapproved.txt")],
    );
    chat.until(|t| t.permissions.len() == 2);
    assert!(chat.transcript.permissions[0].title.contains("created.txt"));
    permission(&mut chat, true);
    changed(root, "created.txt", "sensitive file contents");
    chat.send(chat::Command::Cancel);
    chat.until(|t| t.status == Status::Idle);
    assert!(!root.join("unapproved.txt").exists());
    review(&mut chat, &listener, "live");
    permission(&mut chat, false);
    chat.until(|t| t.status == Status::Idle);
    let id = kill(chat, root);
    let mut chat = Chat::open(root, Some(&id));
    review(&mut chat, &listener, "resumed");
    permission(&mut chat, true);
    let (socket, body) = completion(&listener);
    assert!(!body["messages"].to_string().contains("partial batch"));
    respond(&mut chat, socket);
}

#[test]
fn denied_or_unrecordable_writes_never_execute_or_create_recovery_obligations() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (mut chat, listener) = fixture(root);
    let path = record(root, &chat.transcript.session.as_ref().unwrap().id);
    let marker = path.with_extension("pending");
    for allow in [false, true] {
        if allow {
            fs::create_dir(&marker).unwrap();
        }
        chat.prompt("attempt");
        let (socket, _) = completion(&listener);
        calls(socket, vec![write(0, "created.txt")]);
        permission(&mut chat, allow);
        let (socket, body) = completion(&listener);
        assert!(body["messages"].to_string().contains(if allow {
            "Could not record"
        } else {
            "Permission denied"
        }));
        respond(&mut chat, socket);
        assert!(!root.join("created.txt").exists());
        assert!(!path.with_extension("paused").exists());
        if allow {
            fs::remove_dir(&marker).unwrap();
        }
        assert!(!marker.exists());
    }
    let id = kill(chat, root);
    assert!(!notice(&Chat::open(root, Some(&id)).transcript));
    unused(&listener);
}

#[test]
fn completed_parallel_writes_reopen_as_paired_results_after_a_later_interruption() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (mut chat, listener) = fixture(root);
    chat.prompt("complete two edits");
    let (socket, _) = completion(&listener);
    calls(socket, vec![write(0, "first"), write(1, "second")]);
    chat.until(|t| t.permissions.len() == 2);
    permission(&mut chat, true);
    permission(&mut chat, true);
    let (next, _) = completion(&listener);
    let id = kill(chat, root);
    drop(next);
    let path = record(root, &id);
    assert!(
        path.exists()
            && !path.with_extension("pending").exists()
            && !path.with_extension("paused").exists()
    );
    for name in ["first", "second"] {
        assert_eq!(
            fs::read_to_string(root.join(name)).unwrap(),
            "sensitive file contents"
        );
        fs::remove_file(root.join(name)).unwrap();
    }
    let mut chat = Chat::open(root, Some(&id));
    assert!(!notice(&chat.transcript));
    unused(&listener);
    chat.prompt("continue without repeating");
    let (socket, body) = completion(&listener);
    let messages = body["messages"].as_array().unwrap();
    for id in ["call-0", "call-1"] {
        assert_eq!(
            messages
                .iter()
                .filter(|m| m["role"] == "tool" && m["tool_call_id"] == id)
                .count(),
            1
        );
    }
    respond(&mut chat, socket);
    assert!(!root.join("first").exists() && !root.join("second").exists());
}
