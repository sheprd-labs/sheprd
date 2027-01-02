//! Exercise Models and the chat inventory together, including rollback while
//! the window is open. All SSH and daemon state belongs to disposable homes.
use super::*;
use crate::settings_window::SettingsWindow;
use sheprd_chat_protocol::Agent;
use sheprd_client::{
    ConnectTarget,
    providers::{Draft, Operation},
};
use std::{fs, path::Path};

#[gpui::test]
fn only_new_answers_on_this_host_clear_the_catalog_and_cancel_login(cx: &mut TestAppContext) {
    let (main, _) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    let (view, cx) = cx.add_window_view(|_, cx| SettingsWindow::new(main.downgrade(), cx));
    let record = |cx: &mut VisualTestContext, local: bool| {
        main.update(cx, |main, cx| {
            let ep = &mut main.endpoints[main.selected_endpoint];
            ep.connection.target = ConnectTarget::Local;
            let id = if local { &ep.id[..] } else { "another-host" };
            main.chats.agents.record(id, vec![Agent::Opencode]);
            cx.notify();
        })
    };
    record(cx, true);
    let token = Arc::new(AtomicBool::new(false));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.inventory_revision = main.read(cx).chats.agents.revision();
        view.models.accept(fixture(), cx);
        view.models.running = Some(job(&token));
        cx.notify();
    });
    record(cx, false);
    cx.run_until_parked();
    assert!(!token.load(Ordering::Acquire));
    record(cx, true);
    cx.run_until_parked();
    assert!(token.load(Ordering::Acquire));
    view.read_with(cx, |view, _| {
        assert!(view.models.saved.is_none());
        assert!(view.models.notice.is_some());
    });
}

// Only the private fixture executable can be found on PATH. The remote
// script uses a second home and can only see that host's own switch.
const SSH: &str = r#"#!/bin/sh
set -eu
case "$*" in
  *"-G "*team@build.invalid*)
    printf 'pubkeyauthentication yes\nhostkeyalgorithms ssh-ed25519\n'
    printf 'user team\nhostname build.invalid\nport 22\ncontrolpath synthetic\nuserknownhostsfile %s/known\n' "$HOME"
    exit ;;
  *"-O check -- team@build.invalid") exit 0 ;;
  *" -l team -- build.invalid "*|*" -- team@build.invalid "*) ;;
  *) exit 4 ;;
esac
for arg; do last=$arg; done
export HOME="$HOME/remote"
exec /bin/sh -c "$last"
"#;

fn private_process() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    let binary = std::path::PathBuf::from(std::env::var_os("SHEPRD_TEST_MOLTIS_ACP").unwrap());
    assert!(binary.is_absolute() && binary.is_file());
    crate::test_executable::write(root.join("ssh"), SSH, 0o700).unwrap();
    crate::test_executable::write(
        root.join("ssh-keygen"),
        "#!/bin/sh\n/bin/cat \"$HOME/known\"\n",
        0o700,
    )
    .unwrap();
    fs::write(root.join("known"), "build.invalid ssh-ed25519 synthetic\n").unwrap();
    for host in [root.clone(), root.join("remote")] {
        let bin = host.join(".herdr/bin");
        fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(&binary, host.join("installed")).unwrap();
        std::os::unix::fs::symlink("/bin/false", bin.join("opencode")).unwrap();
        crate::test_executable::write(
            bin.join("sheprd-acp"),
            r#"#!/bin/sh
set -eu
export XDG_CONFIG_HOME="$HOME/config" XDG_STATE_HOME="$HOME/state" PATH="$HOME/.herdr/bin"
if [ -f "$HOME/disabled" ]; then export SHEPRD_DISABLE_MOLTIS=1; fi
exec "$HOME/installed" "$@"
"#,
            0o700,
        )
        .unwrap();
    }
    let result = sheprd_client::new_command(std::env::current_exe().unwrap())
        .env_clear()
        .env("HOME", &root)
        .env("SHEPRD_TEST_HOME", &root)
        .env("TMPDIR", &root)
        .env("PATH", &root)
        .env("RUST_MIN_STACK", "16777216")
        .env("SHEPRD_ROLLBACK_FIXTURE", "1")
        .current_dir(&root)
        .args([
            "--ignored",
            "runtime_rollback_refreshes_models_and_agents",
            "--nocapture",
            "--test-threads=1",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(root.join("finished").exists());
}

#[gpui::test]
#[ignore = "needs private SHEPRD_TEST_MOLTIS_ACP with runtime rollback"]
fn runtime_rollback_refreshes_models_and_agents(cx: &mut TestAppContext) {
    if std::env::var_os("SHEPRD_ROLLBACK_FIXTURE").is_none() {
        return private_process();
    }
    let root = std::env::current_dir().unwrap();
    assert_eq!(std::env::var_os("HOME").as_deref(), Some(root.as_os_str()));
    assert_eq!(std::env::var_os("PATH").as_deref(), Some(root.as_os_str()));
    assert_eq!(fs::read_to_string("ssh").unwrap(), SSH);
    check_host(cx, &root, false);
    check_host(cx, &root.join("remote"), true);
    fs::write("finished", []).unwrap();
}

fn check_host(cx: &mut TestAppContext, host: &Path, ssh: bool) {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    let (main, _) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    let (view, cx) = cx.add_window_view(|_, cx| SettingsWindow::new(main.downgrade(), cx));
    cx.simulate_resize(size(px(1050.), px(1800.)));
    let program = host.join(".herdr/bin/sheprd-acp");
    let id = main.update(cx, |main, _| {
        main.config.features.lumen = true;
        main.chats.program = crate::chat::Program::Found(program.clone());
        let ep = &mut main.endpoints[main.selected_endpoint];
        ep.connection.target = ConnectTarget::Local;
        ep.id.clone()
    });
    view.update(cx, |view, cx| {
        if ssh {
            remote::attach(view, &main, cx);
            cx.notify();
        } else {
            view.section = Section::Models;
            view.models.helper = Some(program);
            view.open_models(cx);
        }
    });
    let settled = |cx: &mut VisualTestContext| {
        wait_until(cx, |cx| {
            view.read_with(cx, |view, _| view.models.running.is_none())
                && main.read_with(cx, |main, _| !main.chats.agents.is_probing(&id))
        });
    };
    let check = |cx: &mut VisualTestContext, expected| {
        settled(cx);
        main.read_with(cx, |main, _| {
            let agents = main
                .probed_chat_agents()
                .unwrap_or_else(|| panic!("inventory on ssh={ssh}"));
            assert!(agents.contains(&Agent::Opencode));
            assert_eq!(agents.contains(&Agent::Moltis), expected);
        });
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.models.saved.is_some(),
                expected,
                "ssh={ssh}: {:?}",
                view.models.notice
            );
            assert_eq!(view.models.grant.is_some(), ssh && expected);
        });
    };
    let reload = if ssh {
        "models-authorize"
    } else {
        "models-reload"
    };
    if ssh {
        // Opening a host loads its settings mirror asynchronously. Wait
        // for the host page before clicking the provider access button.
        wait_until(cx, |cx| cx.debug_bounds("models-authorize").is_some());
        click(cx, reload);
    }
    settled(cx);
    let provider = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", provider.local_addr().unwrap());
    let listener = provider.try_clone().unwrap();
    let response = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /v1/models "));
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
        }
        let body = r#"{"data":[{"id":"fixture"}]}"#;
        write!(reader.get_mut(),"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    view.update(cx, |view, cx| {
        let saved = view.models.saved.as_ref().unwrap();
        assert!(saved.providers.is_empty());
        view.run_models(
            Operation::Save {
                revision: saved.revision,
                draft: Draft {
                    id: None,
                    alias: "Disposable".into(),
                    endpoint: endpoint.clone(),
                    kind: "custom".into(),
                    key: None,
                    models: vec![],
                },
            },
            cx,
        );
    });
    check(cx, true);
    let saved = view.read_with(cx, |view, _| view.models.saved.clone().unwrap());
    assert_eq!(saved.providers[0].endpoint, endpoint);
    assert!(saved.default_choice.is_some());
    response.join().unwrap();
    let marker = host.join("disabled");
    for inventory_first in [true, false] {
        fs::write(&marker, []).unwrap();
        if inventory_first {
            main.update(cx, |main, cx| main.probe_chat_agents_for(&id, true, cx));
        } else {
            click(cx, "models-reload");
        }
        check(cx, false);
        assert!(cx.debug_bounds("models-edit-0").is_none());
        fs::remove_file(&marker).unwrap();
        click(cx, reload);
        check(cx, true);
        view.read_with(cx, |view, _| {
            let current = view.models.saved.as_ref().unwrap();
            assert_eq!(current.default_choice, saved.default_choice);
            assert_eq!(current.revision, saved.revision);
            assert_eq!(current.providers[0].endpoint, endpoint);
        });
    }
    provider.set_nonblocking(true).unwrap();
    assert_eq!(
        provider.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
