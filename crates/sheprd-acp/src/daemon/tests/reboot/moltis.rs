use super::*;

#[test]
fn recovered_create_reopens_the_session_that_accepted_the_prompt() {
    use sheprd_daemon::protocol::CommandId;

    let (_temp, paths, launcher) = seeded(&[]);
    let command = CommandId::random();
    let thread_id = ThreadId::random();
    let endpoint = EndpointId::random();
    {
        let store = Store::open(&paths.db_path()).unwrap();
        let pending = serde_json::json!({
            command.0.to_string(): {
                "kind": "chat",
                "thread_id": thread_id,
                "endpoint_id": endpoint,
                "boot_id": "boot-old",
                "moltis_prompt_session": "original-session",
                "prompt_acked": true,
            }
        });
        store
            .set_meta("pending_creates", &pending.to_string())
            .unwrap();
    }
    let daemon = recover(&paths, &launcher, "boot-new");
    let mut client = connect_client(&paths, None);
    let ReplyBody::Chat(chat) = client
        .call_with_id(
            command,
            Op::CreateChat {
                workspace_id: None,
                cwd: "/tmp".into(),
                agent: Agent::Moltis,
                model: None,
                mode: None,
                auto_accept: false,
                prompt: Some("already accepted".into()),
                title: None,
                resume_session_id: None,
                continue_from: None,
                find_file: None,
                pi_program: None,
            },
        )
        .unwrap()
        .result
        .unwrap()
    else {
        panic!("expected restored chat")
    };
    assert_eq!(chat.thread_id, thread_id);
    assert_eq!(chat.session_id.as_deref(), Some("original-session"));

    // A loss of the most recent WAL frames must not orphan the native
    // session. Inspect just the checkpointed database before shutdown
    // can flush the WAL. The fake worker is idle and has no pending writes.
    let snapshot = paths.db_path().with_file_name("checkpoint.sqlite");
    std::fs::copy(paths.db_path(), &snapshot).unwrap();
    let checkpoint = Store::open(&snapshot).unwrap();
    let saved = checkpoint.get_chat(&thread_id).unwrap().unwrap();
    assert_eq!(saved.session_id, chat.session_id);
    assert!(checkpoint.get_receipt(&command).unwrap().is_some());

    assert_eq!(launcher.spawn_count(), 1);
    let state = launcher.worker_state(&endpoint).unwrap();
    assert!(state.received_commands.lock().unwrap().is_empty());
    client.close();
    daemon.shutdown(ShutdownKind::Graceful);
}

fn saved(state: RunState) -> ChatRecord {
    let mut chat = make_chat("boot-old", state, true, None, Some("edit"), vec!["waiting"]);
    chat.agent = Agent::Moltis;
    chat
}

fn seeded(chats: &[ChatRecord]) -> (tempfile::TempDir, DaemonPaths, Arc<FakeChatLauncher>) {
    let temp = short_tempdir();
    let paths = DaemonPaths::from_root(temp.path().join("d"));
    paths.ensure_layout().unwrap();
    let store = Store::open(&paths.db_path()).unwrap();
    store
        .set_boot_id(&BootId::new("boot-old").unwrap())
        .unwrap();
    for chat in chats {
        store.upsert_chat(chat).unwrap();
    }
    let launcher = FakeChatLauncher::new(temp.path().join("c"));
    (temp, paths, launcher)
}

fn recover(paths: &DaemonPaths, launcher: &Arc<FakeChatLauncher>, boot: &str) -> DaemonHandle {
    let mut cfg = fast_revival_config();
    cfg.network_probe = Arc::new(|| panic!("native recovery should work offline"));
    start_test_daemon(
        paths.clone(),
        boot,
        FakePtyLauncher::new(),
        Arc::clone(launcher),
        cfg,
    )
}

#[test]
fn interrupted_turn_and_queue_reopen_offline_without_synthetic_prompts() {
    for boot in ["boot-old", "boot-new"] {
        let chat = saved(RunState::Working);
        let (_temp, paths, launcher) = seeded(std::slice::from_ref(&chat));
        *launcher.initial_queued.lock().unwrap() = vec!["interrupted".into(), "waiting".into()];
        let daemon = recover(&paths, &launcher, boot);
        let mut client = connect_client(&paths, None);
        let ReplyBody::Chat(restored) = client
            .call(Op::WakeChat {
                thread_id: chat.thread_id,
            })
            .unwrap()
            .result
            .unwrap()
        else {
            panic!("expected chat")
        };
        assert_eq!(restored.session_id, chat.session_id);
        assert_eq!(restored.queued_prompts, ["interrupted", "waiting"]);
        assert_eq!(restored.run_state, RunState::Idle);
        assert_eq!(restored.auto_resume_count, 0);
        assert_eq!(launcher.spawn_count(), 1);
        assert_eq!(
            launcher.spawns.lock().unwrap()[0].resume_session_id,
            chat.session_id
        );
        let state = launcher.worker_state(&chat.endpoint_id).unwrap();
        assert!(state.received_commands.lock().unwrap().is_empty());
        client.close();
        daemon.shutdown(ShutdownKind::Graceful);
    }
}

#[test]
fn failed_native_recovery_never_starts_another_session_and_can_be_retried() {
    for post_welcome in [false, true] {
        let chat = saved(RunState::Working);
        let (_temp, paths, launcher) = seeded(std::slice::from_ref(&chat));
        let fail = if post_welcome {
            &launcher.fail_post_welcome_resume_once
        } else {
            &launcher.fail_native_resume_once
        };
        fail.store(true, Ordering::Release);
        let daemon = recover(&paths, &launcher, "boot-new");
        let mut client = connect_client(&paths, None);
        assert_eq!(launcher.spawn_count(), 1);
        let ReplyBody::State(state) = client.call(Op::ListState).unwrap().result.unwrap() else {
            panic!("expected state")
        };
        let record = state
            .chats
            .iter()
            .find(|r| r.thread_id == chat.thread_id)
            .unwrap();
        assert_eq!(record.session_id, chat.session_id);
        assert_eq!(record.run_state, RunState::Crashed);
        assert_eq!(record.queued_prompts, chat.queued_prompts);
        assert_eq!(record.worker_pid, None);
        let wake = client
            .call(Op::WakeChat {
                thread_id: chat.thread_id,
            })
            .unwrap();
        assert!(matches!(wake.result, Ok(ReplyBody::Chat(_))));
        assert_eq!(launcher.spawn_count(), 2);
        assert!(
            launcher
                .spawns
                .lock()
                .unwrap()
                .iter()
                .all(|s| s.resume_session_id == chat.session_id)
        );
        client.close();
        daemon.shutdown(ShutdownKind::Graceful);
    }
}

#[test]
fn reboot_keeps_approval_and_opt_out_chats_dormant() {
    let blocked = saved(RunState::Blocked);
    let mut opted_out = saved(RunState::Working);
    opted_out.auto_continue = false;
    let (_temp, paths, launcher) = seeded(&[blocked.clone(), opted_out]);
    let daemon = recover(&paths, &launcher, "boot-new");
    let mut client = connect_client(&paths, None);
    let ReplyBody::State(state) = client.call(Op::ListState).unwrap().result.unwrap() else {
        panic!("expected state")
    };
    let record = state
        .chats
        .iter()
        .find(|r| r.thread_id == blocked.thread_id)
        .unwrap();
    assert_eq!(
        record.blocked_reason.as_deref(),
        Some(INTERRUPTED_APPROVAL_NOTICE)
    );
    assert!(
        state
            .chats
            .iter()
            .all(|r| r.worker_pid.is_none() && r.run_state == RunState::Idle)
    );
    assert_eq!(launcher.spawn_count(), 0);
    client.close();
    daemon.shutdown(ShutdownKind::Graceful);

    // The first reboot parked the approval as Idle with a queued prompt.
    // A second reboot must still wait for an explicit wake.
    let daemon = recover(&paths, &launcher, "boot-again");
    assert_eq!(launcher.spawn_count(), 0);
    daemon.shutdown(ShutdownKind::Graceful);
}

#[test]
fn missing_thread_and_session_id_never_wake_as_a_blank_chat() {
    let mut chat = saved(RunState::Working);
    chat.session_id = None;
    let (_temp, paths, launcher) = seeded(std::slice::from_ref(&chat));
    let daemon = recover(&paths, &launcher, "boot-new");
    let mut client = connect_client(&paths, None);
    let wake = client
        .call(Op::WakeChat {
            thread_id: chat.thread_id,
        })
        .unwrap();
    assert!(wake.result.is_err());
    assert_eq!(launcher.spawn_count(), 0);
    client.close();
    daemon.shutdown(ShutdownKind::Graceful);
}

#[test]
fn thread_record_bridges_a_missing_daemon_session_without_crossing_folders() {
    use sheprd_chat_protocol::thread::{Record, Thread};
    let mut chat = saved(RunState::Working);
    chat.session_id = None;
    let (_temp, paths, launcher) = seeded(std::slice::from_ref(&chat));
    let dir = _temp.path().join("threads");
    let mut thread = Thread::new(chat.thread_id, Agent::Codex);
    thread.opened("previous");
    thread.switch(Agent::Moltis, None);
    thread.opened("original-session");
    let saved = Record {
        created_ms: 1,
        updated_ms: 2,
        cwd: chat.cwd.clone().into(),
        title: "Work".into(),
        thread,
    };
    saved.write(&dir).unwrap();
    let mut different = chat.clone();
    different.cwd = "/another/project".into();
    assert!(crate::daemon::chat::identity::recover(&mut different, Some(&dir)).is_err());
    assert!(different.session_id.is_none());
    let cfg = RevivalConfig {
        threads_dir: Some(dir),
        ..fast_revival_config()
    };
    let daemon = start_test_daemon(
        paths,
        "boot-new",
        FakePtyLauncher::new(),
        Arc::clone(&launcher),
        cfg,
    );
    assert_eq!(launcher.spawn_count(), 1);
    assert_eq!(
        launcher.spawns.lock().unwrap()[0]
            .resume_session_id
            .as_deref(),
        Some("original-session")
    );
    daemon.shutdown(ShutdownKind::Graceful);
}

#[test]
fn reboot_reconciles_idle_and_crashed_chats_with_the_native_turn_journal() {
    use sheprd_daemon::protocol::CommandId;

    let idle = || {
        let mut chat = saved(RunState::Idle);
        chat.queued_prompts.clear();
        chat
    };
    let active = idle();
    let mut crashed = idle();
    crashed.run_state = RunState::Crashed;
    let quiet = idle();
    let mut quiet_crash = idle();
    quiet_crash.run_state = RunState::Crashed;
    let invalid = idle();
    let blocked = saved(RunState::Blocked);
    let mut disabled = idle();
    disabled.auto_continue = false;
    let (tmp, paths, launcher) = seeded(&[
        active.clone(),
        crashed.clone(),
        quiet,
        quiet_crash,
        invalid.clone(),
        blocked.clone(),
        disabled.clone(),
    ]);
    let dir = tmp.path().join("threads");
    std::fs::create_dir(&dir).unwrap();
    let journal = |chat: &ChatRecord| dir.join(format!("{}.turns", chat.thread_id));
    for chat in [&active, &crashed, &blocked, &disabled] {
        let data = serde_json::json!({
            "thread": chat.thread_id,
            "version": 1,
            "active": {
                "row": {"id": CommandId::random(), "text": "interrupted"},
                "origin": null,
            },
            "waiting": [],
            "accepted": [],
        });
        std::fs::write(journal(chat), data.to_string()).unwrap();
    }
    std::fs::write(journal(&invalid), b"{").unwrap();
    let daemon = start_test_daemon(
        paths,
        "boot-new",
        FakePtyLauncher::new(),
        Arc::clone(&launcher),
        RevivalConfig {
            threads_dir: Some(dir),
            ..fast_revival_config()
        },
    );
    assert_eq!(launcher.spawn_count(), 2);
    for chat in [active, crashed] {
        let state = launcher.worker_state(&chat.endpoint_id).unwrap();
        assert!(state.received_commands.lock().unwrap().is_empty());
        assert!(launcher.spawns.lock().unwrap().iter().any(|spec| {
            spec.thread_id == chat.thread_id && spec.resume_session_id == chat.session_id
        }));
    }
    daemon.shutdown(ShutdownKind::Graceful);
}

#[test]
fn observer_start_failure_leaves_the_original_record_retryable() {
    let mut chat = saved(RunState::Idle);
    chat.auto_continue = false;
    let (_temp, paths, launcher) = seeded(std::slice::from_ref(&chat));
    let daemon = recover(&paths, &launcher, "boot-new");
    let shared = &daemon.shared;
    let id = chat.thread_id;
    let record = || shared.lock_state().store.get_chat(&id).unwrap().unwrap();
    let before = record();
    let fail_start = || {
        let _guard = shared.claim_chat_launch(id);
        let result = shared.wake_chat_with_observer(before.clone(), |_| {
            Err(Error::Io(std::io::Error::other("observer unavailable")))
        });
        assert!(result.is_err());
        assert!(!shared.lock_state().chats.contains_key(&id));
        assert_eq!(record(), before);
    };
    fail_start();
    assert_eq!(launcher.stop_call_count(), 1);

    // A retry may instead find an existing worker. Losing its observer
    // must only detach this connection, leaving the worker available.
    let spec = launcher.spawns.lock().unwrap()[0].clone();
    let existing = launcher.spawn(&spec).unwrap();
    fail_start();
    assert_eq!(launcher.stop_call_count(), 1);
    assert!(shared.op_wake_chat(id).is_ok());
    assert_eq!(launcher.spawn_count(), 2);
    assert_eq!(record().worker_pid, existing.pid);
    assert!(shared.lock_state().chats.contains_key(&id));
    daemon.shutdown(ShutdownKind::Graceful);
}
