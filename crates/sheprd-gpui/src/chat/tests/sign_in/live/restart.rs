//! Replace the helper under a still-open native chat. A model with the same
//! display name on a different server must not inherit a conversation.
use super::*;
use sheprd_client::providers::{self, Draft, Operation, Request, Snapshot};

pub(super) fn install(root: &Path, variable: &str) {
    let binary = PathBuf::from(std::env::var_os(variable).expect("select a private helper"));
    assert!(binary.is_absolute() && binary.is_file());
    let path = root.join("installed");
    if path.is_symlink() {
        std::fs::remove_file(&path).unwrap();
    }
    std::os::unix::fs::symlink(binary, path).unwrap();
    crate::test_executable::write(
        root.join("sheprd-acp"),
        r#"#!/bin/sh
set -eu
root=${0%/*}
if [ -f "$root/disabled" ]; then export SHEPRD_DISABLE_MOLTIS=1; fi
exec "$root/installed" "$@"
"#,
        0o700,
    )
    .unwrap();
    crate::test_executable::write(root.join("isolated"),r#"#!/bin/sh
set -eu
root=${0%/*}
exec /usr/bin/env -i HOME="$root" XDG_CONFIG_HOME="$root/config" XDG_STATE_HOME="$root/state" PATH="$root/bin" SHEPRD_PROVIDER_PROFILE=sheprd "$root/sheprd-acp" "$@"
"#,0o700).unwrap();
}

pub(super) fn manage(root: &Path, op: Operation) -> Result<Snapshot, providers::Error> {
    providers::run(
        &root.join("isolated"),
        &Request::new("sheprd", op),
        &AtomicBool::new(false),
        |_| {},
    )
}

pub(super) fn save(root: &Path, previous: Option<&Snapshot>) -> (Snapshot, TcpListener) {
    save_with_models(root, previous, r#"{"data":[{"id":"fixture-b"}]}"#)
}

pub(super) fn save_with_models(
    root: &Path,
    previous: Option<&Snapshot>,
    body: &'static str,
) -> (Snapshot, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let discovery = listener.try_clone().unwrap();
    let serve = std::thread::spawn(move || {
        let (stream, _) = discovery.accept().unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        stream.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /v1/models "));
        loop {
            line.clear();
            assert_ne!(stream.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
        }
        write!(stream.get_mut(),"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let saved = manage(
        root,
        Operation::Save {
            revision: previous.map_or(0, |s| s.revision),
            draft: Draft {
                id: previous.map(|s| s.providers[0].id.clone()),
                alias: "Test account".into(),
                endpoint,
                kind: "custom".into(),
                models: Vec::new(),
                key: None,
            },
        },
    )
    .unwrap();
    serve.join().unwrap();
    assert!(saved.default_choice.is_some());
    (saved, listener)
}

pub(super) fn unused(listener: &TcpListener) {
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[gpui::test]
#[ignore = "needs SHEPRD_TEST_MOLTIS_ACP with a private, enabled helper"]
fn relaunch_keeps_draft_and_asks_before_sending_history_to_a_replacement(cx: &mut TestAppContext) {
    check_resume(cx, false);
}

#[gpui::test]
#[ignore = "needs SHEPRD_TEST_MOLTIS_ACP with runtime rollback"]
fn runtime_rollback_preserves_history_and_blocks_stale_sends(cx: &mut TestAppContext) {
    check_resume(cx, true);
}

fn check_resume(cx: &mut TestAppContext, disable: bool) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let root = home.path();
    install(root, "SHEPRD_TEST_MOLTIS_ACP");
    let (first, origin) = save(root, None);
    let endpoint = EndpointId::random();
    let path = endpoint_path(root, &endpoint);
    let worker = launch(root, &endpoint, None);
    let (view, _peer, cx) = overlay::open(cx, ConnectTarget::Local);
    let poll = |cx: &mut VisualTestContext| overlay::poll_path(&view, path.clone(), cx);
    wait_until(|| {
        poll(cx);
        view.read_with(cx, |w, _| {
            w.chats.pane("w1:p1").is_some_and(|pane| {
                let t = pane.session.transcript();
                t.status == Status::Idle
                    && t.session.is_some()
                    && t.current_choice(OptionCategory::Model) == first.default_choice.as_deref()
            })
        })
    });
    let (id, epoch) = view.read_with(cx, |w, _| {
        let s = &w.chats.pane("w1:p1").unwrap().session;
        (
            s.transcript().session.as_ref().unwrap().id.clone(),
            s.since().unwrap().epoch,
        )
    });
    let server = origin.try_clone().unwrap();
    let (finish, gate) = mpsc::channel();
    let provider = std::thread::spawn(move || stream_answer(server, gate));
    type_in(&view, "test my setup", cx);
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    wait_until(|| {
        poll(cx);
        cx.debug_bounds("chat-prose").is_some()
    });
    finish.send(()).unwrap();
    provider.join().unwrap();
    wait_until(|| {
        poll(cx);
        view.read_with(cx, |w, _| {
            let t = w.chats.pane("w1:p1").unwrap().session.transcript();
            t.status == Status::Idle
                && t.entries
                    .iter()
                    .any(|e| matches!(&e.kind,EntryKind::Agent{text} if text=="First answer"))
        })
    });
    let thread = view.read_with(cx, |w, _| {
        w.chats
            .pane("w1:p1")
            .unwrap()
            .session
            .transcript()
            .thread
            .as_ref()
            .map(|t| t.id)
    });
    let draft = "Review the account before sending";
    type_in(&view, draft, cx);
    drop(worker);
    wait_until(|| {
        poll(cx);
        view.read_with(cx, |w, _| !w.chats.pane("w1:p1").unwrap().attached())
    });
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    assert_eq!(composer_text(&view, cx), draft);
    if disable {
        let marker = root.join("disabled");
        std::fs::write(&marker, []).unwrap();
        assert!(matches!(
            manage(root, Operation::Snapshot),
            Err(providers::Error::Incompatible)
        ));
        let mut resume = Worker(
            sheprd_client::new_command(root.join("sheprd-acp"))
                .current_dir(root)
                .env_clear()
                .env("HOME", root)
                .env("PATH", root.join("bin"))
                .env("XDG_CONFIG_HOME", root.join("config"))
                .env("XDG_STATE_HOME", root.join("state"))
                .envs(launch_env(chat::Agent::Moltis, &Default::default()))
                .env(chat::ENDPOINT_ENV, endpoint.as_str())
                .args(["--headless", "--no-gateway", "--resume", &id, "moltis"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        wait_until(|| resume.0.try_wait().unwrap().is_some());
        assert!(!resume.0.wait().unwrap().success());
        poll(cx);
        view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
        assert_eq!(composer_text(&view, cx), draft);
        unused(&origin);
        std::fs::remove_file(marker).unwrap();
        assert_eq!(
            manage(root, Operation::Snapshot).unwrap().default_choice,
            first.default_choice
        );
    }
    let (new, other) = save(root, Some(&first));
    assert_ne!(first.default_choice, new.default_choice);
    view.update(cx, |w, cx| w.models_changed(None, &new, cx));
    let _resumed = launch_in_thread(root, &endpoint, Some(&id), thread);
    wait_until(|| {
        poll(cx);
        view.read_with(cx, |w, _| {
            let p = w.chats.pane("w1:p1").unwrap();
            let t = p.session.transcript();
            p.attached()
                && p.session.since().is_some_and(|c| c.epoch != epoch)
                && t.status == Status::Idle
                && t.session.as_ref().is_some_and(|s| s.id == id)
                && t.current_choice(OptionCategory::Model) == Some("")
        })
    });
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    assert_eq!(composer_text(&view, cx), draft);
    unused(&origin);
    unused(&other);
    for selector in ["chat-setting-model", "chat-menu-row-0"] {
        let button = cx.debug_bounds(selector).unwrap();
        cx.simulate_click(button.center(), Modifiers::default());
        poll(cx);
    }
    wait_until(|| {
        poll(cx);
        view.read_with(cx, |w, _| {
            let p = w.chats.pane("w1:p1").unwrap();
            p.model_warning().is_none()
                && p.session.transcript().current_choice(OptionCategory::Model)
                    == new.default_choice.as_deref()
        })
    });
    assert_eq!(composer_text(&view, cx), draft);
    unused(&other);
    view.update(cx, |w, cx| w.send_chat_composer("w1:p1", cx));
    wait_until(|| {
        poll(cx);
        cx.debug_bounds("chat-permission").is_some()
    });
    let deny = view.read_with(cx, |w, _| {
        let p = &w
            .chats
            .pane("w1:p1")
            .unwrap()
            .session
            .transcript()
            .permissions[0];
        assert!(
            p.title.contains(&first.providers[0].endpoint)
                && p.title.contains(&new.providers[0].endpoint)
        );
        p.options
            .iter()
            .position(|o| o.kind == chat::PermissionKind::RejectOnce)
            .unwrap()
    });
    unused(&other);
    let button = cx
        .debug_bounds(["chat-answer-0", "chat-answer-1"][deny])
        .unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    wait_until(|| {
        poll(cx);
        view.read_with(cx, |w, _| {
            let t = w.chats.pane("w1:p1").unwrap().session.transcript();
            t.status == Status::Idle && t.permissions.is_empty()
        })
    });
    unused(&origin);
    unused(&other);
}
