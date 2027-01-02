//! Create through SheprdBackend and control the same chat over multiplex v3.
use super::*;
use sheprd_chat_protocol::{
    self as chat, Agent, ClientMessage, CommandId, EditorId, ServerMessage,
};
use sheprd_daemon::client::{ByteStream, CreateChatRequest};
use std::{process::Command, sync::mpsc};

fn private_helper(paths: &DaemonPaths) -> Command {
    let mut cmd = new_command(env!("CARGO_BIN_EXE_sheprd-acp"));
    cmd.env_clear()
        .env("HOME", paths.root())
        .env("PATH", "/usr/bin:/bin")
        .env("SHEPRD_DAEMON_STATE_DIR", paths.root())
        .env("XDG_STATE_HOME", paths.root().join("state"))
        .env("XDG_CONFIG_HOME", paths.root().join("config"));
    cmd
}

fn interact(mut stream: ByteStream, previous: &str, next: &str) -> String {
    chat::write_frame(
        &mut stream.writer,
        &ClientMessage::Hello {
            client: ClientKind::Gui,
            version: chat::VERSION,
            revision: chat::REVISION,
            since: None,
            drafts: true,
            auth: false,
            initial_tail: 0,
            lazy_media: false,
            viewed: false,
            reports: false,
            roles: false,
            time_limits: false,
            private_notes: false,
        },
    )
    .unwrap();
    let (tx, rx) = mpsc::sync_channel(8);
    let reader = std::thread::spawn(move || {
        while let Ok(Some(frame)) = chat::read_frame::<_, ServerMessage>(&mut stream.reader) {
            if tx.send(frame).is_err() {
                break;
            }
        }
    });
    let until = Instant::now() + Duration::from_secs(10);
    let receive = || {
        rx.recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap()
    };
    let mut transcript = chat::Transcript::new("");
    while transcript.session.is_none() || transcript.status != chat::Status::Idle {
        match receive() {
            ServerMessage::Snapshot { transcript: t, .. } => transcript = *t,
            ServerMessage::Change { change, .. } => transcript.apply(&change).unwrap(),
            _ => {}
        }
    }
    assert_eq!(transcript.harnesses.unwrap().current, Some(Agent::Moltis));
    assert_eq!(transcript.draft.unwrap().text, previous);
    let id = CommandId::random();
    chat::write_frame(
        &mut stream.writer,
        &ClientMessage::Command {
            id,
            command: chat::Command::SetDraft {
                text: next.into(),
                editor: EditorId::random(),
            },
        },
    )
    .unwrap();
    loop {
        if let ServerMessage::Ack { id: ack, rejected } = receive() {
            assert_eq!(ack, id);
            assert!(rejected.is_none());
            break;
        }
    }
    drop(rx);
    (stream.closer)();
    reader.join().unwrap();
    transcript.session.unwrap().id
}

#[test]
fn local_creation_and_multiplex_wake_share_a_moltis_session() {
    let dir = short_tempdir();
    let paths = DaemonPaths::from_root(dir.path().join("d"));
    let _daemon = DaemonGuard(
        private_helper(&paths)
            .args(["daemon", "serve", "--state-dir"])
            .arg(paths.root())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    let local = loop {
        match DaemonClient::connect_local(
            paths.clone(),
            ConnectOptions {
                client: ClientKind::Gui,
                auto_start: false,
                ..ConnectOptions::default()
            },
        ) {
            Ok(client) => break SheprdBackend::new(client, 1000),
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
            Err(error) => panic!("{error}"),
        }
    };
    let record = local
        .create_chat(CreateChatRequest {
            workspace_id: None,
            cwd: dir.path().display().to_string(),
            agent: Agent::Moltis,
            model: None,
            mode: None,
            auto_accept: false,
            prompt: None,
            title: None,
            resume_session_id: None,
            continue_from: None,
            find_file: None,
            pi_program: None,
        })
        .unwrap();
    struct Cleanup<'a>(&'a SheprdBackend, chat::thread::ThreadId);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = self.0.client().delete_chat(self.1);
        }
    }
    let _cleanup = Cleanup(&local, record.thread_id);
    let mut cmd = private_helper(&paths);
    cmd.arg("multiplex").env(CHAT_MUX_VERSION_ENV, "3");
    let mux = Arc::new(MuxV3Client::spawn_command(cmd, Duration::from_secs(5)).unwrap());
    let remote = SheprdBackend::new(
        DaemonClient::connect_mux_v3(Arc::clone(&mux), ClientKind::Cli).unwrap(),
        1000,
    );
    let attach = || {
        remote
            .client()
            .open_chat_stream(&record.endpoint_id)
            .unwrap()
    };
    let session = interact(attach(), "", "unsent");
    assert_eq!(interact(attach(), "unsent", ""), session);
    // The daemon's observer and the attached clients are independent readers.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !local
        .list_chats()
        .unwrap()
        .iter()
        .any(|row| row.thread_id == record.thread_id && row.session_id.as_ref() == Some(&session))
    {
        assert!(Instant::now() < deadline, "daemon missed the session ID");
        std::thread::sleep(Duration::from_millis(10));
    }
    let woken = remote.client().wake_chat(record.thread_id).unwrap();
    assert_eq!(woken.endpoint_id, record.endpoint_id);
    assert_eq!(woken.worker_pid, record.worker_pid);
    assert_eq!(woken.agent, Agent::Moltis);
    assert_eq!(woken.session_id.as_deref(), Some(session.as_str()));
    mux.shutdown();
}
