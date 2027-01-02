//! On-disk compatibility and permission boundaries across distinct helpers.
//! The original process is killed without asking it to close the session.
use super::{
    children::{call, calls, permission, unused},
    continuity::{check_tool, read_note, respond},
    routing::Endpoint,
    *,
};
use std::{fs, os::unix::fs::MetadataExt, path::PathBuf};

pub(super) fn record(root: &Path, session: &str) -> PathBuf {
    chat::state_layout::APP
        .resolve(&root.join("state"))
        .join("moltis/simple")
        .join(format!("{session}.json"))
}

pub(super) fn kill(chat: Chat, root: &Path) -> String {
    let session = chat.transcript.session.as_ref().unwrap().id.clone();
    drop(chat);
    // The stdio worker is a separate process. The parent can exit before
    // stdin closes there. Wait for its lock, never a fixed grace period.
    let path = record(root, &session);
    let lock = fs::File::open(path.with_extension("lock")).unwrap();
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < WAIT => {
                thread::sleep(Duration::from_millis(5))
            }
            Err(error) => panic!("worker did not release the session: {error}"),
        }
    }
    let saved = if path.exists() {
        path
    } else {
        path.with_extension("paused")
    };
    assert_eq!(fs::metadata(saved).unwrap().mode() & 0o077, 0);
    session
}

fn attempt_write(chat: &mut Chat, listener: &TcpListener) {
    chat.prompt("write the marker");
    let (socket, _) = completion(listener);
    calls(
        socket,
        vec![call(
            0,
            "write_file",
            json!({"path":"marker","content":"changed"}),
        )],
    );
    chat.until(|t| !t.permissions.is_empty());
    assert!(chat.transcript.permissions[0].allow_option().is_none());
}

#[test]
fn restart_does_not_reissue_or_approve_an_interrupted_write() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let (mut chat, listener) = children::fixture(root);
    attempt_write(&mut chat, &listener);
    for _ in 0..2 {
        let previous = &chat.transcript.permissions[0];
        let stale = previous.id;
        let option = previous
            .options
            .iter()
            .find(|o| o.kind == chat::PermissionKind::Other)
            .unwrap()
            .id
            .clone();
        let session = kill(chat, root);
        chat = Chat::open(root, Some(&session));
        assert!(chat.transcript.permissions.is_empty());
        unused(&listener);
        attempt_write(&mut chat, &listener);
        reject_stale(&mut chat, stale, option);
        assert!(!root.join("marker").exists());
        unused(&listener);
    }
    chat.send(chat::Command::Cancel);
    chat.until(|t| t.status == Status::Idle && t.permissions.is_empty());
    unused(&listener);
    assert!(!root.join("marker").exists());
}

#[test]
fn old_session_with_unproven_origin_requires_consent_and_portable_pairing() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    fs::write(root.join("note"), "public result").unwrap();
    let endpoint = Endpoint::save(root, "Same");
    let mut chat = Chat::open(root, None);
    chat.prompt("public prompt");
    let (socket, _) = completion(&endpoint.listener);
    read_note(socket);
    permission(&mut chat, true);
    let (socket, body) = completion(&endpoint.listener);
    check_tool(&body, true);
    respond(&mut chat, socket);
    let session = kill(chat, root);
    let path = record(root, &session);
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(old["version"], 1);
    // Version 1 before routing and continuation fingerprints.
    for key in [
        "route",
        "history_origin",
        "history_choice",
        "history_scope",
        "interrupted",
        "title",
        "mode",
    ] {
        old.as_object_mut().unwrap().remove(key);
    }
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut chat = Chat::open(root, Some(&session));
    assert_eq!(answer(&chat.transcript), "Complete.");
    assert!(!format!("{:?}", chat.transcript.entries).contains("private-signature"));
    chat.prompt("denied prompt");
    permission(&mut chat, false);
    chat.until(|t| t.status == Status::Idle);
    endpoint.unused();
    chat.prompt("transfer");
    permission(&mut chat, true);
    let (socket, body) = completion(&endpoint.listener);
    check_tool(&body, false);
    respond(&mut chat, socket);
    let session = kill(chat, root);
    let mut chat = Chat::open(root, Some(&session));
    chat.prompt("continued");
    let (socket, body) = completion(&endpoint.listener);
    check_tool(&body, false);
    respond(&mut chat, socket);
}

#[test]
fn one_message_legacy_history_is_not_a_fresh_chat() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    let root = tmp.path();
    let endpoint = Endpoint::save(root, "New");
    let session = kill(Chat::open(root, None), root);
    fs::write(
        record(root, &session),
        serde_json::to_vec(&json!({
            "version":1,"cwd":root.canonicalize().unwrap(),"choice":endpoint.choice,
            "history":[{"User":{"content":{"Text":"sensitive draft"}}}]
        }))
        .unwrap(),
    )
    .unwrap();
    let mut chat = Chat::open(root, Some(&session));
    chat.prompt("send something");
    chat.until(|t| !t.permissions.is_empty());
    endpoint.unused();
    permission(&mut chat, false);
    chat.until(|t| t.status == Status::Idle);
    endpoint.unused();
}

#[cfg(target_os = "linux")]
mod credentials {
    use super::*;
    use crate::continuity::refresh;

    // Share the existing disposable bus + Secret Service fixture. The
    // service PID is verified before it exposes the address to this test.
    struct Keyring<'a> {
        root: &'a Path,
        address: String,
        service: Child,
    }
    impl<'a> Keyring<'a> {
        fn new(root: &'a Path) -> Self {
            let script = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../scripts/test-provider-keyring.py");
            let mut service = sheprd_client::new_command("/usr/bin/python3")
                .env_clear()
                .env("HOME", root)
                .env("PATH", "/usr/bin:/bin")
                .current_dir(root)
                .args([
                    "-I",
                    "-B",
                    "-c",
                    r#"
import runpy, sys
from pathlib import Path
with runpy.run_path(sys.argv[1])["keyring"](Path.cwd()) as env:
    print(env["DBUS_SESSION_BUS_ADDRESS"], flush=True)
    sys.stdin.read(1)
"#,
                ])
                .arg(script)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut address = String::new();
            BufReader::new(service.stdout.take().unwrap())
                .read_line(&mut address)
                .unwrap();
            let ring = Self {
                root,
                address: address.trim().to_owned(),
                service,
            };
            assert!(ring.address.starts_with("unix:"));
            ring
        }
        fn command(&self) -> Command {
            self.isolated(binary(self.root))
        }
        fn isolated(&self, mut cmd: Command) -> Command {
            cmd.env("DBUS_SESSION_BUS_ADDRESS", &self.address)
                .env("XDG_RUNTIME_DIR", self.root.join("runtime"))
                .env("XDG_DATA_HOME", self.root.join("data"))
                .env("XDG_CACHE_HOME", self.root.join("cache"));
            cmd
        }
        fn open(&self, session: Option<&str>) -> Chat {
            // Optionally exercise an actual upgrade. Only the interrupted
            // chat uses the prior build. Every reopen uses the new worker.
            let cmd = match (session, std::env::var_os("SHEPRD_ACP_TEST_PREVIOUS_HELPER")) {
                (None, Some(old)) => self.isolated(binary_at(self.root, old)),
                _ => self.command(),
            };
            Chat::open_with(cmd, self.root, session)
        }
        fn rotate(&self, listener: &TcpListener, key: &'static str) -> String {
            let saved = manage_with(self.command(), json!({"op":"snapshot"}));
            let copy = listener.try_clone().unwrap();
            let discovery = thread::spawn(move || discover_with_key(&copy, Some(key)));
            let result = manage_with(
                self.command(),
                json!({"op":"save","revision":saved["revision"],"draft":{
                    "id":saved["providers"][0]["id"],"kind":"custom","alias":"Same",
                    "endpoint":format!("http://{}/v1",listener.local_addr().unwrap()),"key":key
                }}),
            );
            discovery.join().unwrap();
            assert!(!result.to_string().contains(key));
            result["default_choice"].as_str().unwrap().into()
        }
    }
    impl Drop for Keyring<'_> {
        fn drop(&mut self) {
            drop(self.service.stdin.take());
            let status = self.service.wait().unwrap();
            if !thread::panicking() {
                assert!(status.success());
            }
        }
    }

    #[test]
    #[ignore = "requires Linux dbus-daemon, gdbus, gnome-keyring-daemon and Python 3"]
    fn replacing_credentials_at_the_same_url_invalidates_pending_and_saved_grants() {
        let tmp = tempfile::tempdir_in("/tmp").unwrap();
        let root = tmp.path();
        let ring = Keyring::new(root);
        fs::write(root.join("note"), "public result").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let key = "fixture-only-key-A";
        let first = ring.rotate(&listener, key);
        let mut chat = ring.open(None);
        chat.prompt("public prompt");
        let (socket, _) = completion_with_key(&listener, Some(key));
        read_note(socket);
        permission(&mut chat, true);
        let (mut socket, body) = completion_with_key(&listener, Some(key));
        check_tool(&body, true);
        delta(&mut socket, json!({"content":"unfinished answer"}));
        chat.until(|t| answer(t).contains("unfinished answer"));
        let session = kill(chat, root);
        assert_eq!(socket.read(&mut [0; 1]).unwrap(), 0);
        let mut chat = ring.open(Some(&session));
        unused(&listener);
        if std::env::var_os("SHEPRD_ACP_TEST_PREVIOUS_HELPER").is_none() {
            assert!(answer(&chat.transcript).contains("unfinished answer"));
        }
        chat.prompt("explicit continuation");
        let (socket, body) = completion_with_key(&listener, Some(key));
        check_tool(&body, true);
        assert!(!body.to_string().contains("unfinished answer"));
        respond(&mut chat, socket);
        let session = kill(chat, root);
        let second = ring.rotate(&listener, "fixture-only-key-B");
        assert_ne!(first, second);
        let mut chat = ring.open(Some(&session));
        chat.prompt("stale account");
        chat.until(|t| t.status == Status::Idle);
        unused(&listener);
        chat.select("model", &second);
        chat.prompt("stale approval");
        chat.until(|t| !t.permissions.is_empty());
        let title = &chat.transcript.permissions[0].title;
        assert!(
            title.contains("account may be different")
                && title.contains("fixture-chat")
                && title.contains(&listener.local_addr().unwrap().to_string())
        );
        let key = "fixture-only-key-C";
        let third = ring.rotate(&listener, key);
        assert_ne!(second, third);
        permission(&mut chat, true);
        chat.until(|t| t.status == Status::Idle);
        unused(&listener);
        refresh(&mut chat, &third);
        chat.select("model", &third);
        chat.prompt("denied prompt");
        permission(&mut chat, false);
        chat.until(|t| t.status == Status::Idle);
        unused(&listener);
        chat.prompt("reviewed grant");
        permission(&mut chat, true);
        let (socket, body) = completion_with_key(&listener, Some(key));
        check_tool(&body, false);
        assert!(!body.to_string().contains("stale account"));
        respond(&mut chat, socket);
        assert!(!format!("{:?}", chat.transcript.entries).contains("fixture-only-key-"));
        let session = kill(chat, root);
        let state = fs::read_to_string(record(root, &session)).unwrap();
        for private in [
            "fixture-only-key-",
            "private-signature",
            "private-wire-id",
            "private-reasoning",
        ] {
            assert!(!state.contains(private));
        }
    }
}

pub(super) fn reject_stale(chat: &mut Chat, stale: chat::PermissionId, option: String) {
    let current = chat.transcript.permissions[0].id;
    let id = CommandId::random();
    chat::write_frame(
        &mut chat.writer,
        &ClientMessage::Command {
            id,
            command: chat::Command::Answer {
                permission: stale,
                option,
            },
        },
    )
    .unwrap();
    loop {
        let frame = chat::read_frame::<_, ServerMessage>(&mut chat.reader)
            .unwrap()
            .unwrap();
        match frame {
            ServerMessage::Ack { id: ack, rejected } if ack == id => {
                assert!(matches!(
                    rejected,
                    Some(chat::Rejection::UnknownPermission | chat::Rejection::UnknownOption)
                ));
                break;
            }
            ServerMessage::Change { change, .. } => chat.transcript.apply(&change).unwrap(),
            ServerMessage::Snapshot { transcript, .. } => chat.transcript = *transcript,
            _ => {}
        }
    }
    assert_eq!(chat.transcript.permissions[0].id, current);
}
