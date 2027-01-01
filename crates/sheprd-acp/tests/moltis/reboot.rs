//! Kill the actual stdio worker without giving it a chance to handle EOF.
use std::{fs, os::unix::fs::MetadataExt};

use super::{
    children::{fixture, unused},
    continuity::{check_tool, read_note, respond},
    restart::{kill, record},
    *,
};

const QUESTION: &str = "original active prompt";
const PARTIAL: &str = "the first line\nunfinished 🪐";

fn interrupted(t: &Transcript) -> bool {
    t.entries.iter().any(|e| matches!(&e.kind, EntryKind::Notice { text, .. } if text.contains("previous turn was interrupted")))
}

#[derive(Clone, Copy, PartialEq)]
enum Boundary {
    BeforeOutput,
    Streaming,
    AfterTool,
    Finished,
}

fn terminate(root: &Path, listener: &TcpListener, id: &str, boundary: Boundary) {
    let mut worker = Process(
        binary(root)
            .arg("moltis-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut input = worker.0.stdin.take().unwrap();
    let stdout = worker.0.stdout.take().unwrap();
    let (tx, rx) = crossbeam_channel::bounded(16);
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx
                .send(serde_json::from_str::<Value>(&line).unwrap())
                .is_err()
            {
                break;
            }
        }
    });
    let mut send = |id: i32, method: &str, params: Value| {
        let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        writeln!(input, "{frame}").unwrap();
        input.flush().unwrap();
    };
    send(
        1,
        "initialize",
        json!({"protocolVersion":1,"clientCapabilities":{}}),
    );
    assert!(rx.recv_timeout(WAIT).unwrap()["result"].is_object());
    send(
        2,
        "session/load",
        json!({"sessionId":id,"cwd":root,"mcpServers":[]}),
    );
    loop {
        let event = rx.recv_timeout(WAIT).unwrap();
        if event["id"] == 2 {
            assert!(event["result"].is_object());
            break;
        }
    }
    send(
        3,
        "session/prompt",
        json!({"sessionId":id,"prompt":[{"type":"text","text":QUESTION}]}),
    );
    let (mut socket, body) = completion(listener);
    assert!(body["messages"].to_string().contains(QUESTION));
    if boundary == Boundary::AfterTool {
        read_note(socket);
        loop {
            let event = rx.recv_timeout(WAIT).unwrap();
            if event["method"] != "session/request_permission" {
                continue;
            }
            let option = event["params"]["options"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["name"] == "Allow once")
                .unwrap();
            let response = json!({"jsonrpc":"2.0","id":event["id"],"result":{"outcome":{"outcome":"selected","optionId":option["optionId"]}}});
            writeln!(input, "{response}").unwrap();
            input.flush().unwrap();
            break;
        }
        let (next, request) = completion(listener);
        check_tool(&request, true);
        socket = next;
    }
    if boundary == Boundary::Finished {
        delta(&mut socket, json!({"content":"acknowledged answer"}));
        finish(socket, "stop");
        loop {
            let event = rx.recv_timeout(WAIT).unwrap();
            if event["id"] == 3 {
                assert_eq!(event["result"]["stopReason"], "end_turn");
                break;
            }
        }
    } else if boundary != Boundary::BeforeOutput {
        delta(&mut socket, json!({"reasoning_content":"private thought"}));
        delta(&mut socket, json!({"content":"the first line\n"}));
        delta(&mut socket, json!({"content":"unfinished 🪐"}));
        let mut seen = String::new();
        while seen != PARTIAL {
            let event = rx.recv_timeout(WAIT).unwrap();
            let update = &event["params"]["update"];
            if update["sessionUpdate"] == "agent_message_chunk" {
                seen.push_str(update["content"]["text"].as_str().unwrap());
                assert!(PARTIAL.starts_with(&seen));
            }
        }
    }
    worker.0.kill().unwrap();
    assert!(!worker.0.wait().unwrap().success());
    drop(rx);
    reader.join().unwrap();
    unused(listener);
}

#[test]
fn killed_worker_restores_only_public_visible_output_and_never_resubmits() {
    for stream in [false, true] {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let root = tmp.path();
        let (chat, listener) = fixture(root);
        let id = kill(chat, root);
        terminate(
            root,
            &listener,
            &id,
            if stream {
                Boundary::Streaming
            } else {
                Boundary::BeforeOutput
            },
        );
        let path = record(root, &id);
        let turn = path.with_extension("turn");
        let journal = fs::read_to_string(&turn).unwrap();
        assert_eq!(fs::metadata(&turn).unwrap().mode() & 0o077, 0);
        assert!(journal.contains(QUESTION));
        assert!(!journal.contains("private thought"));
        assert!(!fs::read_to_string(&path).unwrap().contains(QUESTION));
        let mut chat = Chat::open(root, Some(&id));
        for _ in 0..2 {
            assert!(interrupted(&chat.transcript));
            assert!(chat.transcript.permissions.is_empty());
            assert_eq!(
                chat.transcript
                    .entries
                    .iter()
                    .filter(
                        |entry| matches!(&entry.kind,EntryKind::User{text,..} if text==QUESTION)
                    )
                    .count(),
                1
            );
            assert_eq!(answer(&chat.transcript), if stream { PARTIAL } else { "" });
            unused(&listener);
            kill(chat, root);
            chat = Chat::open(root, Some(&id));
        }
        chat.prompt("new request");
        let (socket, body) = completion(&listener);
        let messages = body["messages"].to_string();
        assert!(messages.contains("new request"));
        for excluded in [QUESTION, "unfinished", "private thought"] {
            assert!(!messages.contains(excluded));
        }
        respond(&mut chat, socket);
        kill(chat, root);
        assert!(!turn.exists());
        // Simulate death after publishing the answer but before cleanup.
        fs::write(&turn, journal).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&turn, fs::Permissions::from_mode(0o600)).unwrap();
        let chat = Chat::open(root, Some(&id));
        assert_eq!(answer(&chat.transcript), "Complete.");
        assert!(!interrupted(&chat.transcript));
        assert!(!format!("{:?}", chat.transcript.entries).contains(QUESTION));
        unused(&listener);
    }
}

#[test]
fn invalid_active_record_preserves_history_and_blocks_new_dispatch_if_not_private() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (mut chat, listener) = fixture(root);
    chat.prompt("completed");
    let (socket, _) = completion(&listener);
    respond(&mut chat, socket);
    let id = kill(chat, root);
    let turn = record(root, &id).with_extension("turn");
    let victim = root.join("victim");
    fs::write(&victim, "do not read").unwrap();
    std::os::unix::fs::symlink(&victim, &turn).unwrap();
    let mut chat = Chat::open(root, Some(&id));
    assert_eq!(answer(&chat.transcript), "Complete.");
    assert!(!format!("{:?}", chat.transcript.entries).contains("do not read"));
    chat.prompt("must not run");
    chat.until(|t| t.status == Status::Idle);
    unused(&listener);
    assert_eq!(fs::read_to_string(&victim).unwrap(), "do not read");
}

#[test]
fn kill_after_tool_checkpoint_or_terminal_ack_never_loses_or_repeats_a_step() {
    for boundary in [Boundary::AfterTool, Boundary::Finished] {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let root = tmp.path();
        fs::write(root.join("note"), "public result").unwrap();
        let (chat, listener) = fixture(root);
        let id = kill(chat, root);
        terminate(root, &listener, &id, boundary);
        fs::remove_file(root.join("note")).unwrap();
        let mut chat = Chat::open(root, Some(&id));
        assert!(chat.transcript.permissions.is_empty());
        let rendered = format!("{:?}", chat.transcript.entries);
        assert_eq!(rendered.matches(QUESTION).count(), 1);
        for excluded in [
            "private thought",
            "private-wire-id",
            "private-signature",
            "private-reasoning",
        ] {
            assert!(!rendered.contains(excluded));
        }
        if boundary == Boundary::AfterTool {
            assert!(interrupted(&chat.transcript));
            assert_eq!(answer(&chat.transcript), PARTIAL);
            let completed = chat.transcript.entries.iter().filter(|e| {
                matches!(&e.kind, EntryKind::Tool(tool) if tool.status == chat::ToolStatus::Completed)
            });
            assert_eq!(completed.count(), 1);
        } else {
            assert!(!interrupted(&chat.transcript));
            assert_eq!(answer(&chat.transcript), "acknowledged answer");
        }
        unused(&listener);
        chat.prompt("explicit new follow-up");
        let (socket, body) = completion(&listener);
        let history = body["messages"].to_string();
        assert_eq!(history.matches(QUESTION).count(), 1);
        assert!(!history.contains("unfinished"));
        if boundary == Boundary::AfterTool {
            check_tool(&body, true);
        } else {
            assert_eq!(history.matches("acknowledged answer").count(), 1);
        }
        respond(&mut chat, socket);
    }
}

#[test]
fn torn_last_character_and_mismatched_session_never_fabricate_a_reply() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (chat, listener) = fixture(root);
    let id = kill(chat, root);
    terminate(root, &listener, &id, Boundary::Streaming);
    let turn = record(root, &id).with_extension("turn");
    let bytes = fs::read(&turn).unwrap();
    fs::write(&turn, &bytes[..bytes.len() - 1]).unwrap();
    let chat = Chat::open(root, Some(&id));
    assert!(interrupted(&chat.transcript));
    assert_eq!(answer(&chat.transcript), PARTIAL.trim_end_matches('🪐'));
    kill(chat, root);

    let wrong = String::from_utf8(bytes)
        .unwrap()
        .replacen(&id, "different-session", 1);
    fs::write(&turn, wrong).unwrap();
    let chat = Chat::open(root, Some(&id));
    assert!(answer(&chat.transcript).is_empty());
    let entries = format!("{:?}", chat.transcript.entries);
    assert!(entries.contains("could not be read"));
    assert!(!entries.contains(QUESTION));
    unused(&listener);
}
