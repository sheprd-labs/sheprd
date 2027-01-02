//! Private Moltis composer recovery across actual process exit, including
//! the boundary between accepted turns and the latest unsent edit.

use super::*;
use sheprd_chat_protocol::{DeliveryTarget, Device, DraftSync, EditorId, Origin, Via};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn opening(dir: &Path, id: ThreadId, load: Option<&str>) -> Harness {
    let mut h = harness_with(Config {
        agent: "Moltis".into(),
        choices: load.is_none().then(|| vec![Agent::Moltis]),
        harness: Some(Agent::Moltis),
        cwd: work(),
        load: load.map(str::to_owned),
        thread: Some(reopen(dir, id)),
        ..config()
    });
    h.session.start();
    let initialize = h.last_request("initialize")["id"].as_i64().unwrap();
    h.respond(
        initialize,
        json!({"protocolVersion":1,"agentCapabilities":{"loadSession":true}}),
    );
    h
}

fn open(dir: &Path, id: ThreadId, load: Option<&str>) -> Harness {
    let mut h = opening(dir, id, load);
    if load.is_some() {
        let req = h.last_request("session/load")["id"].as_i64().unwrap();
        assert!(
            h.transcript()
                .draft
                .as_ref()
                .is_none_or(|d| d == &Draft::default())
        );
        h.respond(req, json!({}));
    } else {
        let req = h.last_request("session/new")["id"].as_i64().unwrap();
        h.respond(req, json!({"sessionId":"s1"}));
    }
    h
}

fn edit(text: &str, editor: EditorId) -> Command {
    Command::SetDraft {
        text: text.into(),
        editor,
    }
}

fn typed(text: &str) -> Command {
    Command::Prompt {
        text: text.into(),
        attachments: vec![],
        origin: None,
    }
}

fn delivery(h: &Harness, editor: EditorId) -> Command {
    let chat = h.transcript();
    Command::DeliverPrompt {
        target: Box::new(DeliveryTarget {
            epoch: h.session.cursor().epoch,
            agent: chat.agent.clone(),
            model: chat
                .current_choice(sheprd_chat_protocol::OptionCategory::Model)
                .map(str::to_owned),
            auto_accept: chat.auto_accept,
            seq: None,
        }),
        draft_editor: Some(editor),
        text: "words".into(),
        origin: Origin::new(Device::PhoneApp, Via::Lan),
        attachments: Vec::new(),
    }
}

fn settled(dir: &Path, id: ThreadId) -> Harness {
    let mut h = open(dir, id, None);
    let turn = prompt(&mut h, 1, "start");
    h.respond(turn, json!({"stopReason":"end_turn"}));
    h
}

fn complete_writes(h: &mut Harness) {
    let until = Instant::now() + Duration::from_secs(5);
    while let Some(due) = h.session.draft_deadline() {
        assert!(Instant::now() < until);
        h.session.tick_drafts(due);
        std::thread::sleep(Duration::from_millis(1));
    }
}

const CHILD: &str = "SHEPRD_TEST_PRIVATE_DRAFT_DIR";
const THREAD: &str = "SHEPRD_TEST_PRIVATE_DRAFT_THREAD";

#[test]
fn abrupt_exit_after_ack_restores_only_the_last_shared_edit_and_holds_work() {
    if let Some(dir) = std::env::var_os(CHILD) {
        let id = std::env::var(THREAD).unwrap().parse().unwrap();
        let mut h = settled(Path::new(&dir), id);
        prompt(&mut h, 1, "uncertain");
        h.command(1, typed("waiting"));
        let client = h.subscribe(1, false, None);
        let editor = EditorId::random();
        let first = h.command(1, edit("earlier", editor));
        let deadline = h.session.draft_deadline().unwrap();
        let last = h.command(1, edit("private unsent", editor));
        assert_eq!(h.session.draft_deadline(), Some(deadline));
        assert!(
            !drain(&client)
                .iter()
                .any(|m| matches!(m, ServerMessage::Ack { .. }))
        );
        complete_writes(&mut h);
        let messages = drain(&client);
        for id in [first, last] {
            assert!(messages.iter().any(
                |m| matches!(m, ServerMessage::Ack { id: seen, rejected: None } if *seen == id)
            ));
        }
        // Deliberately skip all destructors, the shutdown handler and the
        // display-history checkpoint.
        std::process::exit(0);
    }
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let status = sheprd_client::new_command(std::env::current_exe().unwrap())
        .env(CHILD, dir.path())
        .env(THREAD, id.to_string())
        .args(["--exact", "session::tests::kept::drafts::abrupt_exit_after_ack_restores_only_the_last_shared_edit_and_holds_work"])
        .status().unwrap();
    assert!(status.success());
    let path = dir.path().join(format!("{id}.turns"));
    let journal = fs::read_to_string(&path).unwrap();
    assert!(journal.contains("private unsent"));
    assert!(!journal.contains("earlier"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    }
    for path in [
        thread::record_path(dir.path(), &id),
        thread::transcript_path(dir.path(), &id),
    ] {
        assert!(!fs::read_to_string(path).unwrap().contains("private unsent"));
    }
    let h = open(dir.path(), id, Some("s1"));
    let chat = h.transcript();
    assert_eq!(chat.draft.as_ref().unwrap().text, "private unsent");
    assert_eq!(
        chat.queued
            .iter()
            .map(|q| q.text.as_str())
            .collect::<Vec<_>>(),
        ["uncertain", "waiting"]
    );
    assert!(chat.queued.iter().all(|q| q.held && !q.steered));
    assert!(h.prompts.borrow().is_empty());
    assert!(h.sent().is_empty());
}

#[test]
fn a_clear_survives_restart_and_deduplicates_the_lost_ack_of_an_older_edit() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    let editor = EditorId::random();
    let old = h.command(1, edit("discarded", editor));
    h.session.tick_drafts(h.session.draft_deadline().unwrap());
    h.command(1, edit("", editor));
    h.input(Input::Shutdown);
    drop(h);
    let mut h = open(dir.path(), id, Some("s1"));
    h.input(Input::Command {
        conn: ConnId(2),
        id: old,
        command: edit("discarded", editor),
    });
    let mut sync = DraftSync::new();
    sync.restored("discarded");
    assert_eq!(
        sync.observe(h.transcript().draft.as_ref(), "discarded"),
        Some(String::new())
    );
    assert!(
        !fs::read_to_string(dir.path().join(format!("{id}.turns")))
            .unwrap()
            .contains("discarded")
    );
    assert!(h.prompts.borrow().is_empty());
    assert!(!crate::session::durable::pending(dir.path(), id).unwrap());
}

#[test]
fn a_dispatch_racing_a_draft_write_retires_only_its_own_composer() {
    for (client, same_editor, expected) in [(1, true, ""), (2, true, ""), (2, false, "words")] {
        let dir = tempfile::tempdir().unwrap();
        let id = ThreadId::random();
        let mut h = settled(dir.path(), id);
        let editor = EditorId::random();
        h.command(1, edit("words", editor));
        h.session.tick_drafts(h.session.draft_deadline().unwrap());
        let command = if client == 1 {
            typed("words")
        } else {
            delivery(
                &h,
                if same_editor {
                    editor
                } else {
                    EditorId::random()
                },
            )
        };
        let sent = h.command(client, command);
        assert_eq!(h.transcript().draft.as_ref().unwrap().text, expected);
        let disk: Value =
            serde_json::from_slice(&fs::read(dir.path().join(format!("{id}.turns"))).unwrap())
                .unwrap();
        assert_eq!(disk["active"]["row"]["id"], json!(sent));
        assert_eq!(disk["draft"]["draft"]["text"], expected);
        drop(h);
        let h = open(dir.path(), id, Some("s1"));
        assert_eq!(h.transcript().draft.as_ref().unwrap().text, expected);
        assert!(h.transcript().queued.iter().any(|q| q.id == sent && q.held));
        assert!(h.prompts.borrow().is_empty());
    }
}

#[test]
fn a_timed_prompt_retires_only_the_draft_with_the_full_command() {
    for (draft, expected) in [("/timer 1h words", ""), ("words", "words")] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = settled(dir.path(), ThreadId::random());
        h.command(1, edit(draft, EditorId::random()));
        h.command(1, typed("/timer 1h words"));
        assert!(h.transcript().time_limit.is_some());
        assert_eq!(h.prompts.borrow().last().unwrap(), "words");
        assert_eq!(h.transcript().draft.as_ref().unwrap().text, expected);
    }
}

#[test]
fn rejected_delivery_and_another_clients_plain_prompt_keep_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    let editor = EditorId::random();
    h.command(1, edit("words", editor));
    let mut command = delivery(&h, editor);
    if let Command::DeliverPrompt { attachments, .. } = &mut command {
        attachments.push(sheprd_chat_protocol::Attachment {
            path: dir.path().join("gone").display().to_string(),
        });
    }
    h.command(1, command);
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::UnknownFile)
    );
    h.command(2, typed("words"));
    drop(h);
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "words");
}

#[test]
fn unstarted_temporary_and_sign_in_composers_leave_no_new_saved_text() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let path = dir.path().join(format!("{id}.turns"));
    let mut h = open(dir.path(), id, None);
    h.command(1, edit("not started", EditorId::random()));
    assert!(!path.exists());
    let turn = prompt(&mut h, 1, "start");
    h.session.sign_in = sign_in::State::Waiting(Instant::now());
    h.command(1, edit("sensitive", EditorId::random()));
    assert_eq!(
        h.session.handled.back().unwrap().1,
        Some(Rejection::NotReady)
    );
    h.session.sign_in = sign_in::State::Idle;
    h.session.make_temporary(Instant::now());
    h.command(1, edit("temporary", EditorId::random()));
    h.respond(turn, json!({"stopReason":"end_turn"}));
    drop(h);
    let journal = fs::read_to_string(path).unwrap();
    for text in ["not started", "sensitive", "temporary"] {
        assert!(!journal.contains(text));
    }
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft, Some(Draft::default()));
}

#[test]
fn a_different_session_cannot_adopt_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    h.command(1, edit("private", EditorId::random()));
    drop(h);
    let h = open(dir.path(), id, Some("s2"));
    assert_eq!(h.transcript().draft, Some(Draft::default()));
}

#[test]
fn failed_draft_write_never_acknowledges_success_or_prints_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    let path = dir.path().join(format!("{id}.turns"));
    fs::remove_file(&path).unwrap();
    fs::create_dir(path).unwrap();
    let edit = h.command(1, edit("private", EditorId::random()));
    complete_writes(&mut h);
    assert_eq!(
        h.session.handled.back(),
        Some(&(edit, Some(Rejection::NotReady)))
    );
    assert!(
        h.notices()
            .iter()
            .any(|(_, s)| s.contains("Could not save"))
    );
    assert!(h.notices().iter().all(|(_, s)| !s.contains("private")));
}

#[test]
fn a_pending_oversized_encoding_cannot_prevent_stop_or_displace_held_work() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    let turn = prompt(&mut h, 1, "running");
    // JSON escaping takes six bytes per control character, while both
    // queued messages are individually legal prompts.
    let large = format!(
        "x{}",
        "\0".repeat(sheprd_chat_protocol::MAX_PROMPT_SIZE - 1)
    );
    let first = h.command(1, typed(&large));
    let second = h.command(1, typed(&large));
    let edit = h.command(1, edit(&large, EditorId::random()));
    let cancel = h.command(1, Command::Cancel);
    assert!(
        h.session
            .handled
            .contains(&(edit, Some(Rejection::QueueFull)))
    );
    assert!(h.session.handled.contains(&(cancel, None)));
    h.respond(turn, json!({"stopReason":"cancelled"}));
    drop(h);
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft, Some(Draft::default()));
    let rows = &h.transcript().queued;
    assert_eq!(
        rows.iter().map(|row| row.id).collect::<Vec<_>>(),
        [first, second]
    );
    assert!(rows.iter().all(|row| row.held));
}

#[test]
fn a_different_profile_cannot_adopt_the_draft() {
    if let Some(dir) = std::env::var_os(CHILD) {
        let id = std::env::var(THREAD).unwrap().parse().unwrap();
        let mut h = opening(Path::new(&dir), id, Some("s1"));
        h.session.config.require_load = true;
        let request = h.last_request("session/load")["id"].as_i64().unwrap();
        h.fail(request, wire::Error::internal_error());
        assert!(matches!(h.transcript().status, Status::Failed { .. }));
        assert_eq!(h.transcript().draft, Some(Draft::default()));
        drop(h);
        let h = open(Path::new(&dir), id, Some("s1"));
        assert_eq!(h.transcript().draft, Some(Draft::default()));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    prompt(&mut h, 1, "interrupted");
    h.command(1, edit("profile specific", EditorId::random()));
    drop(h);
    let other = if std::env::var("SHEPRD_PROVIDER_PROFILE").as_deref() == Ok("simple") {
        "sheprd"
    } else {
        "simple"
    };
    let status = sheprd_client::new_command(std::env::current_exe().unwrap())
        .env(CHILD, dir.path())
        .env(THREAD, id.to_string())
        .env("SHEPRD_PROVIDER_PROFILE", other)
        .args([
            "--exact",
            "session::tests::kept::drafts::a_different_profile_cannot_adopt_the_draft",
        ])
        .status()
        .unwrap();
    assert!(status.success());
    // Rewriting the held queue on failure must preserve the original draft.
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().queued.len(), 1);
    assert!(h.transcript().queued[0].held);
    assert_eq!(h.transcript().queued[0].text, "interrupted");
    assert_eq!(
        h.transcript().draft.as_ref().unwrap().text,
        "profile specific"
    );
}

#[test]
fn a_reconnecting_client_waits_for_load_before_reconciling_a_saved_clear() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    h.command(1, edit("", EditorId::random()));
    drop(h);
    let mut h = opening(dir.path(), id, Some("s1"));
    let mut sync = DraftSync::new();
    sync.restored("older local copy");
    assert_eq!(
        sync.observe(h.transcript().draft.as_ref(), "older local copy"),
        None
    );
    assert!(sync.edited("older local copy").is_none());
    let req = h.last_request("session/load")["id"].as_i64().unwrap();
    h.respond(req, json!({}));
    assert_eq!(
        sync.observe(h.transcript().draft.as_ref(), "older local copy"),
        Some(String::new())
    );
}

#[test]
fn sending_a_recovered_draft_to_the_queue_retires_it_in_the_same_commit() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    h.command(1, edit("words", EditorId::random()));
    drop(h);
    let mut h = open(dir.path(), id, Some("s1"));
    prompt(&mut h, 2, "separate");
    let queued = h.command(2, typed("words"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "");
    drop(h);
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "");
    assert!(
        h.transcript()
            .queued
            .iter()
            .any(|q| q.id == queued && q.held)
    );
    assert!(h.prompts.borrow().is_empty());
}

#[test]
fn other_harnesses_keep_their_original_live_only_draft_behavior() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = kept(dir.path(), id, None);
    prompt(&mut h, 1, "start");
    let receipt = h.command(1, edit("live only", EditorId::random()));
    assert_eq!(h.session.handled.back(), Some(&(receipt, None)));
    assert!(h.session.draft_deadline().is_none());
    drop(h);
    let journal = fs::read_to_string(dir.path().join(format!("{id}.turns"))).unwrap();
    assert!(!journal.contains("live only"));
    let h = kept(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft, Some(Draft::default()));
}

#[test]
fn rejecting_a_large_queue_addition_still_commits_the_pending_draft() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    prompt(&mut h, 1, "running");
    let large = format!(
        "x{}",
        "\0".repeat(sheprd_chat_protocol::MAX_PROMPT_SIZE - 1)
    );
    h.command(1, typed(&large));
    h.command(1, typed(&large));
    let saved = h.command(1, edit("keep", EditorId::random()));
    let rejected = h.command(1, typed(&large));
    assert!(h.session.handled.contains(&(saved, None)));
    assert!(
        h.session
            .handled
            .contains(&(rejected, Some(Rejection::QueueFull)))
    );
    drop(h);
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "keep");
    assert!(
        h.transcript()
            .queued
            .iter()
            .all(|q| q.id != rejected && q.held)
    );
}

#[cfg(unix)]
#[test]
fn warm_turn_stages_an_idle_receipt_without_retiring_the_active_prompt() -> anyhow::Result<()> {
    use anyhow::Context;
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir()?;
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    let turn = prompt(&mut h, 1, "follow up");
    let path = dir.path().join(format!("{id}.turns"));
    let active = fs::read(&path)?;
    h.session.agent(Inbound::Notification {
        method: crate::session::durable::PREPARE_END.into(),
        params: json!({"sessionId":"s1"}),
    });
    assert_eq!(active, fs::read(&path)?);
    let staged = fs::read_dir(dir.path())?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().starts_with(".tmp"))
        .context("staged receipt")?;
    let inode = staged.metadata()?.ino();
    h.respond(turn, json!({"stopReason":"end_turn"}));
    assert_eq!(inode, fs::metadata(&path)?.ino());
    assert!(!crate::session::durable::pending(dir.path(), id)?);
    Ok(())
}

#[test]
fn same_session_restart_preserves_the_acknowledged_draft() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    h.command(1, edit("kept", EditorId::random()));
    complete_writes(&mut h);
    let segments = h.transcript().thread.as_ref().unwrap().segments.len();
    h.input(Input::AgentExited {
        code: Some(1),
        harness: HarnessId(0),
        stderr: Vec::new(),
    });
    h.command(1, Command::Restart);
    let (_agent, load) = threads::start(&mut h, 1, json!({"loadSession":true}));
    assert_eq!(load["method"], "session/load");
    assert_eq!(load["params"]["sessionId"], "s1");
    respond_as(&mut h, 1, load["id"].as_i64().unwrap(), json!({}));
    assert!(h.transcript().thread.as_ref().unwrap().segments.len() > segments);
    drop(h);
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "kept");
}

#[test]
fn unavailable_journal_during_edit_preserves_the_previous_draft_on_next_turn() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    let editor = EditorId::random();
    let first = h.command(1, edit("saved", editor));
    complete_writes(&mut h);
    assert!(h.session.handled.contains(&(first, None)));
    let journal = dir.path().join(format!("{id}.turns"));
    let backup = dir.path().join("unavailable");
    fs::rename(&journal, &backup).unwrap();
    fs::create_dir(&journal).unwrap();
    let second = h.command(1, edit("rejected", editor));
    complete_writes(&mut h);
    assert!(
        h.session
            .handled
            .contains(&(second, Some(Rejection::NotReady)))
    );
    fs::remove_dir(&journal).unwrap();
    fs::rename(backup, journal).unwrap();
    prompt(&mut h, 1, "unrelated");
    drop(h);
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "saved");
}

#[test]
fn full_duplicate_waiter_batch_rejects_only_the_extra_connection() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = settled(dir.path(), ThreadId::random());
    let client = h.subscribe(1, false, None);
    let command = edit("draft", EditorId::random());
    let id = h.command(1, command.clone());
    let extra = HANDLED as u64 + 1;
    let overflow = h.subscribe(extra, false, None);
    for conn in 2..=extra {
        h.input(Input::Command {
            conn: ConnId(conn),
            id,
            command: command.clone(),
        });
    }
    assert!(drain(&overflow).iter().any(|m| matches!(m,
        ServerMessage::Ack { id: seen, rejected: Some(Rejection::NotReady) } if *seen == id)));
    assert!(!h.session.handled.iter().any(|(seen, _)| *seen == id));
    complete_writes(&mut h);
    assert!(drain(&client).iter().any(|m| matches!(m,
        ServerMessage::Ack { id: seen, rejected: None } if *seen == id)));
}

#[test]
fn legacy_segment_binding_migrates_on_the_next_queue_commit() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    h.command(1, edit("old draft", EditorId::random()));
    drop(h);
    let journal = dir.path().join(format!("{id}.turns"));
    let read = || serde_json::from_slice::<Value>(&fs::read(&journal).unwrap()).unwrap();
    let mut saved = read();
    let stable = saved["draft"]["binding"].clone();
    let profile = std::env::var("SHEPRD_PROVIDER_PROFILE").unwrap_or_else(|_| "sheprd".into());
    let identity = serde_json::to_vec(&(id, 1, "s1", profile, work())).unwrap();
    let legacy = Uuid::new_v5(&Uuid::NAMESPACE_URL, &identity);
    saved["draft"]["binding"] = json!(legacy);
    fs::write(&journal, serde_json::to_vec(&saved).unwrap()).unwrap();
    let mut h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "old draft");
    prompt(&mut h, 1, "another turn");
    assert_eq!(read()["draft"]["binding"], stable);
}

#[test]
fn delayed_launch_discard_keeps_a_lumen_edit_with_the_same_editor() {
    let dir = tempfile::tempdir().unwrap();
    let id = ThreadId::random();
    let mut h = settled(dir.path(), id);
    h.session.continue_from(thread::continuation::Launch {
        fork: None,
        parent: None,
        agent: Agent::Moltis,
        cwd: work(),
        quote: String::new(),
        draft: Some("original".into()),
    });
    let editor = h.transcript().draft.as_ref().unwrap().editor;
    let edit_id = h.command(1, edit("edited", editor));
    h.command(2, Command::DiscardLaunchDraft { editor });
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "edited");
    complete_writes(&mut h);
    assert!(h.session.handled.contains(&(edit_id, None)));
    drop(h);
    let h = open(dir.path(), id, Some("s1"));
    assert_eq!(h.transcript().draft.as_ref().unwrap().text, "edited");
}
