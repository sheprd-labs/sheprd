use super::super::{Operation, SettingsWindow};
use super::*;
use crate::settings_window::host::{HostIo, HostPlace, TestIo};
use gpui::{Context, Entity};
use sheprd_client::{ConnectTarget, RemoteHost};

const HOST: &str = "team@build.invalid";

pub(in crate::settings_window::pages::models) fn attach(
    view: &mut SettingsWindow,
    source: &Entity<crate::SheprdWindow>,
    cx: &mut Context<SettingsWindow>,
) {
    source.update(cx, |main, cx| {
        let first = main.selected_endpoint;
        main.endpoints[first].label = "Build server".into();
        main.endpoints[first].connection.target = ConnectTarget::Ssh {
            target: HOST.into(),
            session: "default".into(),
        };
        main.live.status = crate::state::ConnectionStatus::Connected;
        cx.notify();
    });
    cx.set_global(TestIo(HostIo {
        read: Arc::new(|_, _| Ok(None)),
        write: Arc::new(|_, _, _, _| panic!("model settings must never use the mirror")),
    }));
    view.show_host(
        HostPlace {
            host: RemoteHost::Ssh(HOST.into()),
            label: "Build server".into(),
        },
        cx,
    );
    view.open_host(cx);
    view.section = Section::Models;
    view.open_models(cx);
}

#[gpui::test]
fn host_navigation_does_not_grant_provider_access(cx: &mut TestAppContext) {
    let (main, _) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    let (view, cx) = cx.add_window_view(|_, cx| SettingsWindow::new(main.downgrade(), cx));
    view.update(cx, |view, cx| {
        attach(view, &main, cx);
        assert!(view.models.running.is_none());
        assert!(view.models.grant.is_none());
        assert!(!view.permits_models(&Operation::Snapshot, cx));
    });
    cx.run_until_parked();
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-authorize").is_some());
    assert!(cx.debug_bounds("models-key").is_none());
    assert!(cx.debug_bounds("models-reload").is_none());
}

// Run the production remote client without permitting a real ssh executable
// or any user profile to be discovered, even on failure.
#[cfg(unix)]
#[gpui::test]
fn synthetic_ssh_approval_private_input_and_revocation(cx: &mut TestAppContext) {
    use std::fs;
    const SSH: &str = r#"#!/bin/sh
set -eu
case "$*" in
    *"-G -- team@build.invalid")
      printf 'pubkeyauthentication yes\nhostkeyalgorithms ssh-ed25519\n'
      printf 'user team\nhostname build.invalid\nport 22\nuserknownhostsfile %s/known\n' "$HOME"
      exit ;;
    *"fake-secret"*|*"fake-return"*) exit 3 ;;
    *" -l team -- build.invalid "*) ;;
    *) exit 4 ;;
esac
for arg; do last=$arg; done
exec /bin/sh -c "$last"
"#;
    const CHILD: &str = "SHEPRD_MODELS_TEST_HOST";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        crate::test_executable::write(root.join("ssh"), SSH, 0o700).unwrap();
        crate::test_executable::write(
            root.join("ssh-keygen"),
            "#!/bin/sh\n/bin/cat \"$HOME/known\"\n",
            0o700,
        )
        .unwrap();
        fs::write(root.join("known"), "build.invalid ssh-ed25519 synthetic\n").unwrap();
        let mut saved = accounts::with_accounts();
        saved.catalog[0].endpoint = saved.providers[0].endpoint.clone();
        let result = serde_json::json!({"version":1,"event":"result","snapshot":saved});
        let helper = format!(
            r#"#!/bin/sh
set -eu
[ "$SHEPRD_PROVIDER_REMOTE_PROFILE" = sheprd ] && [ "$SHEPRD_PROVIDER_REMOTE" = 1 ] || exit 2
printf '{{"version":1,"capability":"manage-providers","profile":"sheprd","nonce":"%s"}}\n' "$SHEPRD_PROVIDER_REMOTE_NONCE"
IFS= read -r line
case "$line" in
  *'"profile":"sheprd"'*'"op":"snapshot"'*) : > "$HOME/loaded" ;;
  *'"op":"test"'*'"key":"fake-secret"'*) : > "$HOME/tested" ;;
  *'"op":"oauth_manual"'*)
    echo '{{"version":1,"event":"login","url":"https://auth.openai.com/oauth/authorize?state=fixture","code":"","expires_in":300}}'
    IFS= read -r input
    [ "$input" = '{{"op":"callback","input":"fake-return"}}' ] || exit 4
    : > "$HOME/callback"
    echo '{{"version":1,"event":"error","code":"cancelled","message":"fixture-private"}}'
    exit ;;
  *) exit 5 ;;
esac
echo '{result}'
"#
        );
        crate::test_executable::write(root.join("sheprd-acp"), helper, 0o700).unwrap();
        let output = sheprd_client::new_command(std::env::current_exe().unwrap())
            .env_clear()
            .env(CHILD, "1")
            .env("HOME", &root)
            .env("SHEPRD_TEST_HOME", &root)
            .env("PATH", &root)
            .env("TMPDIR", &root)
            .env("RUST_MIN_STACK", "16777216")
            .current_dir(&root)
            .args([
                "synthetic_ssh_approval_private_input_and_revocation",
                "--test-threads=1",
                "--nocapture",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(root.join("callback").is_file());
        return;
    }
    let root = std::env::current_dir().unwrap();
    assert_eq!(std::env::var_os("PATH").as_deref(), Some(root.as_os_str()));
    assert_eq!(std::env::var_os("HOME").as_deref(), Some(root.as_os_str()));
    assert_eq!(fs::read_to_string("ssh").unwrap(), SSH);
    let (main, _) = cx.add_window_view(crate::sidebar::layout_tests::fixture_window);
    let (view, cx) = cx.add_window_view(|_, cx| SettingsWindow::new(main.downgrade(), cx));
    cx.simulate_resize(size(px(1000.), px(1600.)));
    view.update(cx, |view, cx| attach(view, &main, cx));
    cx.run_until_parked();
    assert!(!root.join("loaded").exists());
    click(cx, "models-authorize");
    let settled =
        |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.models.running.is_none());
    wait_until(cx, settled);
    assert!(root.join("loaded").is_file());
    let grant = view.read_with(cx, |view, _| {
        assert!(view.models.saved.as_ref().unwrap().imports.is_empty());
        let client = view.models.grant.as_ref().unwrap().client.clone();
        assert_eq!(client.target(), HOST);
        assert_eq!(client.profile(), "sheprd");
        client
    });
    click(cx, "models-add");
    click(cx, "models-connect-0");
    let key = view.update(cx, |view, cx| {
        let key = view.models.form.as_ref().unwrap().key.clone();
        key.update(cx, |field, cx| field.set_text_quiet("fake-secret", cx));
        key
    });
    click(cx, "models-test");
    wait_until(cx, settled);
    assert!(root.join("tested").is_file());
    click(cx, "models-discard");
    assert!(key.read_with(cx, |k, _| k.text().is_empty()));
    click(cx, "models-add");
    click(cx, "models-connect-1");
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-save").is_none());
    assert!(cx.debug_bounds("models-import-0").is_none());
    click(cx, "models-manual");
    let login = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| {
            view.models
                .running
                .as_ref()
                .is_some_and(|j| j.login.is_some())
        })
    };
    wait_until(cx, login);
    let fill = |cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            let field = view
                .models
                .running
                .as_ref()
                .unwrap()
                .callback
                .as_ref()
                .unwrap()
                .input
                .clone();
            field.update(cx, |input, cx| input.set_text_quiet("fake-return", cx));
            field
        })
    };
    let field = fill(cx);
    click(cx, "models-callback-submit");
    wait_until(cx, settled);
    assert!(field.read_with(cx, |f, _| f.text().is_empty()));
    assert!(root.join("callback").is_file());
    view.read_with(cx, |view, _| {
        assert!(
            !view
                .models
                .notice
                .as_ref()
                .unwrap()
                .contains("fixture-private")
        )
    });
    click(cx, "models-manual");
    wait_until(cx, login);
    let field = fill(cx);
    let token = view.read_with(cx, |view, _| {
        view.models.running.as_ref().unwrap().cancel.clone()
    });
    main.update(cx, |main, cx| {
        main.endpoints[main.selected_endpoint].connection.target = ConnectTarget::Local;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(token.load(Ordering::Acquire));
    assert!(field.read_with(cx, |f, _| f.text().is_empty()));
    view.read_with(cx, |view, _| {
        assert!(view.models.grant.is_none());
        assert!(view.models.form.is_none());
        assert!(view.models.saved.is_none());
        assert!(!view.models.current(&token));
    });
    assert!(matches!(
        grant.run(
            &super::super::Request::new("sheprd", Operation::Snapshot),
            &AtomicBool::new(false),
            |_| {}
        ),
        Err(super::super::Error::Cancelled)
    ));
}
