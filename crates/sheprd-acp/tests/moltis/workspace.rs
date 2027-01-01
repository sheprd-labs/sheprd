//! Permission and workspace boundaries through the real ACP helper.
use super::*;

fn fixture(root: &Path) -> (Chat, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let copy = listener.try_clone().unwrap();
    let discovery = thread::spawn(move || discover(&copy));
    setup(
        root,
        format!("http://{}/v1", listener.local_addr().unwrap()),
    );
    discovery.join().unwrap();
    let mut chat = Chat::open(root, None);
    chat.prompt("Check the workspace fixture.");
    (chat, listener)
}

fn propose(chat: &mut Chat, listener: &TcpListener, name: &str, args: Value) {
    let (mut socket, body) = completion(listener);
    assert!(
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == name),
        "Tool {name} missing"
    );
    delta(
        &mut socket,
        json!({"tool_calls":[{
            "index":0, "id":"workspace-call", "type":"function",
            "function":{"name":name, "arguments":args.to_string()}
        }]}),
    );
    finish(socket, "tool_calls");
    chat.until(|t| !t.permissions.is_empty());
    assert!(chat.transcript.permissions[0].allow_option().is_none());
}

fn respond(chat: &mut Chat, listener: &TcpListener, allow: bool) -> String {
    chat.send(chat::Command::Answer {
        permission: chat.transcript.permissions[0].id,
        option: if allow { "allow" } else { "deny" }.into(),
    });
    let (mut reply, body) = completion(listener);
    let result = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool" && m["tool_call_id"] == "workspace-call")
        .expect("Missing workspace result")["content"]
        .as_str()
        .unwrap()
        .to_owned();
    delta(
        &mut reply,
        json!({"content":"The workspace check is complete."}),
    );
    finish(reply, "stop");
    chat.until(|t| t.status == Status::Idle);
    assert!(chat.transcript.permissions.is_empty());
    assert_eq!(answer(&chat.transcript), "The workspace check is complete.");
    result
}

#[test]
fn command_requires_an_explicit_grant_and_denial_has_no_side_effects() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(tmp.path());
    let target = tmp.path().join("unapproved.txt");
    let command = "printf denied > unapproved.txt";
    propose(
        &mut chat,
        &listener,
        "run_command",
        json!({"command":command}),
    );
    assert!(chat.transcript.permissions[0].title.contains(command));
    assert!(!target.exists());
    assert!(respond(&mut chat, &listener, false).contains("Permission denied"));
    assert!(!target.exists());
}

#[test]
fn a_grant_cannot_fall_back_to_the_host_shell_when_isolation_is_unavailable() {
    // This fixture deliberately uses HOME as the working directory. It
    // cannot be copied into a shell sandbox, even after approval.
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(tmp.path());
    propose(
        &mut chat,
        &listener,
        "run_command",
        json!({"command":"printf ran > unexpected.txt"}),
    );
    let result = respond(&mut chat, &listener, true);
    assert!(!tmp.path().join("unexpected.txt").exists());
    assert!(!result.contains("exitCode"), "{result}");
    assert!(chat.transcript.entries.iter().any(|entry| {
        matches!(&entry.kind, EntryKind::Tool(tool) if tool.status == chat::ToolStatus::Failed)
    }));
}

#[test]
fn multi_edit_is_reviewed_as_one_operation_without_partial_writes() {
    for (grant, second, expected) in [
        (false, "blue", "red blue"),
        (true, "missing", "red blue"),
        (true, "blue", "green gold"),
    ] {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let path = tmp.path().join("palette.txt");
        std::fs::write(&path, "red blue").unwrap();
        let (mut chat, listener) = fixture(tmp.path());
        propose(
            &mut chat,
            &listener,
            "multi_edit",
            json!({
                "path":"palette.txt","edits":[
                    {"old":"red","new":"green"},{"old":second,"new":"gold"}
                ]
            }),
        );
        let permission = &chat.transcript.permissions[0];
        assert!(permission.title.contains("palette.txt"));
        let preview = chat
            .transcript
            .entries
            .iter()
            .find_map(|entry| match &entry.kind {
                EntryKind::Tool(tool) if Some(&tool.call_id) == permission.call_id.as_ref() => {
                    Some(&tool.content)
                }
                _ => None,
            })
            .expect("Missing multi-edit preview");
        assert!(
            preview.iter().any(|item| matches!(item,
                chat::ToolContent::Diff { old: Some(old), new, path }
                    if path == "palette.txt" && old.contains("red") && old.contains(second)
                        && new.contains("green") && new.contains("gold")
            )),
            "{preview:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "red blue");
        let result = respond(&mut chat, &listener, grant);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        if !grant {
            assert!(result.contains("Permission denied"));
        } else if second == "blue" {
            assert!(result.contains("edits_applied"), "{result}");
        } else {
            assert!(!result.contains("edits_applied"), "{result}");
        }
    }
}

#[test]
fn workspace_search_respects_ignored_files_and_read_ranges() {
    for (name, args, visible) in [
        (
            "glob",
            json!({"pattern":"**/*.rs","path":"src"}),
            "fixture.rs",
        ),
        (
            "grep",
            json!({"pattern":r"fn\s+sample","path":"src","output_mode":"content"}),
            "fn sample",
        ),
        (
            "read_file",
            json!({"path":"src/fixture.rs","offset":2,"limit":1}),
            "fn sample",
        ),
    ] {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join(".gitignore"), "ignored.rs\n").unwrap();
        std::fs::write(src.join("ignored.rs"), "fn sample_ignored() {}").unwrap();
        std::fs::write(
            src.join("fixture.rs"),
            "// outside range\nfn sample() {}\n// outside range\n",
        )
        .unwrap();
        let (mut chat, listener) = fixture(tmp.path());
        propose(&mut chat, &listener, name, args);
        let result = respond(&mut chat, &listener, true);
        assert!(result.contains(visible), "{name}: {result}");
        assert!(!result.contains("ignored"), "{name}: {result}");
        assert!(!result.contains("outside range"), "{name}: {result}");
    }
}

#[test]
fn incomplete_command_stream_cannot_prompt_or_execute() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(tmp.path());
    let (mut socket, _) = completion(&listener);
    delta(
        &mut socket,
        json!({"tool_calls":[{
            "index":0, "id":"partial", "type":"function",
            "function":{"name":"run_command","arguments":json!({"command":"touch forbidden"}).to_string()}
        }]}),
    );
    // A syntactically complete tool is still uncommitted before the terminal event.
    drop(socket);
    chat.until(|t| !t.permissions.is_empty() || t.status == Status::Idle);
    assert!(chat.transcript.permissions.is_empty());
    assert!(chat.transcript.entries.iter().any(|entry| {
        matches!(&entry.kind, EntryKind::Turn(turn) if turn.end == TurnEnd::Failed)
    }));
    assert!(!tmp.path().join("forbidden").exists());
    listener.set_nonblocking(true).unwrap();
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
}
