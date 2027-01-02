//! Background task approval, scoped results and recovery through the private ACP worker.
use super::{
    children::{call, calls, fixture, permission, unused},
    *,
};
use sheprd_chat_protocol::{ActivityKind, ActivityState};

const PRIVATE_RESULT: &str = "Private apple result";
const PRIVATE_THOUGHT: &str = "hidden thought";
const MODEL_RESULT: &str = "Private to the original model";

fn assert_private_history(body: &Value) {
    let history = body["messages"].as_array().unwrap();
    for message in history {
        let text = message.to_string();
        for private in [PRIVATE_RESULT, PRIVATE_THOUGHT, MODEL_RESULT] {
            assert!(
                !text.contains(private),
                "private job data in provider history"
            );
        }
    }
}

fn review(chat: &mut Chat, listener: &TcpListener, tool: &str, args: Value) {
    chat.prompt("Private parent-only history");
    let (socket, body) = completion(listener);
    assert_private_history(&body);
    assert!(
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == tool)
    );
    calls(socket, vec![call(0, tool, args)]);
    chat.until(|t| !t.permissions.is_empty());
    let title = &chat.transcript.permissions[0].title;
    assert!(
        title.contains(&listener.local_addr().unwrap().to_string()),
        "{title}"
    );
    if tool == "spawn_background" {
        assert!(
            title.contains("charges")
                && title.contains("fixture-chat")
                && title.contains("No tools")
        );
    }
    unused(listener);
}

fn close_turn(chat: &mut Chat, mut socket: TcpStream) {
    delta(
        &mut socket,
        json!({"content":"Parent completed its own turn without waiting."}),
    );
    finish(socket, "stop");
    chat.until(|t| t.status == Status::Idle);
}

fn outcome(body: &Value) -> Value {
    let msg = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .unwrap();
    serde_json::from_str(msg["content"].as_str().unwrap()).unwrap()
}

fn request_tool(
    chat: &mut Chat,
    listener: &TcpListener,
    tool: &str,
    args: Value,
    allow: bool,
) -> Value {
    review(chat, listener, tool, args);
    permission(chat, allow);
    let (socket, body) = completion(listener);
    assert_private_history(&body);
    let result = outcome(&body);
    close_turn(chat, socket);
    result
}

// The parent's receipt and the child's request may arrive in either order.
fn launch(chat: &mut Chat, listener: &TcpListener, task: &str) -> (String, TcpStream) {
    review(chat, listener, "spawn_background", json!({"task":task}));
    assert!(chat.transcript.permissions[0].title.contains(task));
    permission(chat, true);
    let first = completion(listener);
    let second = completion(listener);
    let ((parent, history), (child, input)) =
        if first.1["tools"].as_array().is_some_and(|t| !t.is_empty()) {
            (first, second)
        } else {
            (second, first)
        };
    let receipt = outcome(&history);
    let id = receipt["result"]["task_id"].as_str().unwrap().to_owned();
    assert_eq!(receipt["result"]["status"], "running");
    assert_eq!(input["model"], "fixture-chat");
    assert!(input["tools"].as_array().is_none_or(Vec::is_empty));
    assert!(!input.to_string().contains("Private parent-only history"));
    assert!(!input.to_string().contains("<sheprd"));
    assert_eq!(
        input["messages"].as_array().unwrap().last().unwrap()["content"],
        task
    );
    close_turn(chat, parent);
    let a = chat.transcript.activity(&id).unwrap();
    assert!(a.stoppable && a.is_running() && a.kind == ActivityKind::Subagent);
    assert_eq!(a.label, format!("Background · {task}"));
    (id, child)
}

fn terminal(chat: &mut Chat, id: &str, state: ActivityState) {
    chat.until(|t| t.activity(id).is_some_and(|a| !a.is_running()));
    let activity = chat.transcript.activity(id).unwrap();
    assert_eq!(activity.state, state);
    assert!(!activity.stoppable);
}

#[test]
fn completion_is_private_and_result_requires_separate_approval_even_after_resume() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, mut child) = launch(&mut chat, &listener, "Summarize an apple");
    delta(
        &mut child,
        json!({"reasoning_content":PRIVATE_THOUGHT,"content":PRIVATE_RESULT}),
    );
    finish(child, "stop");
    terminal(&mut chat, &id, ActivityState::Finished);
    assert!(!format!("{:?}", chat.transcript.entries).contains(PRIVATE_RESULT));
    assert!(
        chat.transcript
            .activity(&id)
            .unwrap()
            .detail
            .as_ref()
            .unwrap()
            .contains("9 tokens")
    );
    unused(&listener);
    let session = restart::kill(chat, root.path());
    let mut chat = Chat::open(root.path(), Some(&session));
    unused(&listener);
    let task = json!({"task_id":id});
    let list = request_tool(&mut chat, &listener, "spawn_list", json!({}), true);
    assert_eq!(list["result"]["tasks"][0]["task_id"], id);
    let status = request_tool(&mut chat, &listener, "spawn_status", task.clone(), true);
    assert_eq!(status["result"]["status"], "completed");
    assert!(status["result"]["text"].is_null());
    let denied = request_tool(&mut chat, &listener, "spawn_result", task.clone(), false);
    assert!(
        denied["error"]
            .as_str()
            .unwrap()
            .contains("Permission denied")
    );
    // Only this approved request may include the saved answer.
    review(&mut chat, &listener, "spawn_result", task.clone());
    permission(&mut chat, true);
    let (socket, body) = completion(&listener);
    assert_eq!(outcome(&body)["result"]["text"], PRIVATE_RESULT);
    assert!(!body["messages"].to_string().contains(PRIVATE_THOUGHT));
    close_turn(&mut chat, socket);
    let mut other = Chat::open(root.path(), None);
    let inaccessible = request_tool(&mut other, &listener, "spawn_result", task, true);
    assert!(
        inaccessible["error"]
            .as_str()
            .unwrap()
            .contains("No such task")
    );
    unused(&listener);
}

#[test]
fn omitted_usage_stays_unknown_in_turns_and_background_reports() {
    fn without_usage(mut socket: TcpStream) {
        delta(
            &mut socket,
            json!({"content":"An answer without accounting."}),
        );
        write!(
            socket,
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
        )
        .unwrap();
    }
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    chat.prompt("First question");
    without_usage(completion(&listener).0);
    chat.until(|t| t.status == Status::Idle);
    assert_eq!(answer(&chat.transcript), "An answer without accounting.");
    assert!(chat.transcript.entries.iter().any(|entry| {
        matches!(&entry.kind, EntryKind::Turn(turn) if turn.end == TurnEnd::Done && turn.tokens.is_none())
    }));
    let (id, child) = launch(&mut chat, &listener, "Task without accounting");
    without_usage(child);
    terminal(&mut chat, &id, ActivityState::Finished);
    let detail = chat
        .transcript
        .activity(&id)
        .unwrap()
        .detail
        .as_deref()
        .unwrap();
    assert!(
        detail.contains("Completed") && !detail.contains("tokens"),
        "{detail}"
    );
    let status = request_tool(
        &mut chat,
        &listener,
        "spawn_status",
        json!({"task_id":id}),
        true,
    );
    assert_eq!(status["result"]["status"], "completed");
    assert!(status["result"]["tokens"].is_null());
    unused(&listener);
}

#[test]
fn denial_leaves_no_activity_or_job() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let denied = request_tool(
        &mut chat,
        &listener,
        "spawn_background",
        json!({"task":"Do not run"}),
        false,
    );
    assert!(
        denied["error"]
            .as_str()
            .unwrap()
            .contains("Permission denied")
    );
    assert!(chat.transcript.activities.is_empty());
    unused(&listener);
    let list = request_tool(&mut chat, &listener, "spawn_list", json!({}), true);
    assert_eq!(list["result"]["tasks"], json!([]));
}

#[test]
fn stop_when_idle_only_cancels_the_selected_task_and_concurrency_is_bounded() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (first, _one) = launch(&mut chat, &listener, "first");
    let (second, _two) = launch(&mut chat, &listener, "second");
    let rejected = request_tool(
        &mut chat,
        &listener,
        "spawn_background",
        json!({"task":"third"}),
        true,
    );
    assert!(
        rejected["error"]
            .as_str()
            .unwrap()
            .contains("already running")
    );
    unused(&listener);
    chat.send(chat::Command::StopActivity {
        call_id: first.clone(),
    });
    terminal(&mut chat, &first, ActivityState::Killed);
    assert!(chat.transcript.activity(&second).unwrap().is_running());
    let status = request_tool(
        &mut chat,
        &listener,
        "spawn_status",
        json!({"task_id":first}),
        true,
    );
    assert_eq!(status["result"]["status"], "cancelled");
    let cancelled = request_tool(
        &mut chat,
        &listener,
        "cancel_spawn",
        json!({"task_id":second}),
        true,
    );
    assert_eq!(cancelled["result"]["status"], "cancelling");
    terminal(&mut chat, &second, ActivityState::Killed);
    unused(&listener);
}

#[test]
fn restart_marks_work_interrupted_and_never_reissues_it() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (task_id, mut child) = launch(&mut chat, &listener, "Do this only once");
    delta(&mut child, json!({"content":"Unfinished answer"}));
    let session = restart::kill(chat, root.path());
    let mut byte = [0];
    match child.read(&mut byte) {
        Ok(0) => {}
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
        other => panic!("Background request did not close on worker exit: {other:?}"),
    }
    for _ in 0..2 {
        let mut chat = Chat::open(root.path(), Some(&session));
        assert!(!chat.transcript.activities.iter().any(|a| a.is_running()));
        unused(&listener);
        let outcome = request_tool(
            &mut chat,
            &listener,
            "spawn_result",
            json!({"task_id":task_id}),
            true,
        );
        assert_eq!(outcome["result"]["status"], "interrupted");
        assert!(outcome["result"]["text"].is_null());
        unused(&listener);
        assert_eq!(restart::kill(chat, root.path()), session);
    }
}

#[test]
fn interrupted_stream_discards_partial_output_and_never_retries() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, mut child) = launch(&mut chat, &listener, "Answer once");
    delta(&mut child, json!({"content":"unfinished bytes"}));
    drop(child);
    terminal(&mut chat, &id, ActivityState::Failed);
    unused(&listener);
    let outcome = request_tool(
        &mut chat,
        &listener,
        "spawn_result",
        json!({"task_id":id}),
        true,
    );
    assert_eq!(outcome["result"]["status"], "failed");
    assert!(outcome["result"]["text"].is_null());
}

#[test]
fn another_model_cannot_fetch_a_saved_answer() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, mut child) = launch(&mut chat, &listener, "Model specific");
    delta(&mut child, json!({"content":MODEL_RESULT}));
    finish(child, "stop");
    terminal(&mut chat, &id, ActivityState::Finished);
    let snapshot = manage(root.path(), json!({"op":"snapshot"}));
    let other = snapshot["providers"][0]["models"][1]["choice"]
        .as_str()
        .unwrap();
    chat.select("model", other);
    chat.prompt("Continue on the new model");
    permission(&mut chat, true);
    let (socket, body) = completion(&listener);
    assert_private_history(&body);
    close_turn(&mut chat, socket);
    let response = request_tool(
        &mut chat,
        &listener,
        "spawn_result",
        json!({"task_id":id}),
        true,
    );
    assert!(response["error"].as_str().unwrap().contains("No such task"));
    unused(&listener);
}

#[test]
fn stale_approval_never_starts_a_background_request() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    review(
        &mut chat,
        &listener,
        "spawn_background",
        json!({"task":"Outdated request"}),
    );
    let snapshot = manage(root.path(), json!({"op":"snapshot"}));
    manage(
        root.path(),
        json!({"op":"tune","choice":snapshot["default_choice"],"revision":snapshot["revision"],"tuning":{"tool_mode":"off"}}),
    );
    permission(&mut chat, true);
    chat.until(|t| t.status == Status::Idle);
    assert!(chat.transcript.activities.is_empty());
    unused(&listener);
}

#[test]
fn unattended_output_cannot_trigger_a_write_or_a_follow_up() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, child) = launch(&mut chat, &listener, "Never authorize effects");
    calls(
        child,
        vec![call(
            0,
            "write_file",
            json!({"path":"unapproved","content":"bad"}),
        )],
    );
    terminal(&mut chat, &id, ActivityState::Failed);
    assert!(chat.transcript.permissions.is_empty());
    assert!(!root.path().join("unapproved").exists());
    unused(&listener);
}

#[test]
fn cancel_background_during_a_different_prompt_leaves_that_prompt_alive() {
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let (mut chat, listener) = fixture(root.path());
    let (id, _child) = launch(&mut chat, &listener, "Independent work");
    chat.prompt("A different prompt");
    let (socket, _) = completion(&listener);
    chat.send(chat::Command::StopActivity {
        call_id: id.clone(),
    });
    terminal(&mut chat, &id, ActivityState::Killed);
    assert_eq!(chat.transcript.status, Status::Working);
    close_turn(&mut chat, socket);
    unused(&listener);
}
