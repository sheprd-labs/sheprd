#![allow(clippy::unwrap_used)]
// keep-sorted start
pub(super) mod accounts;
pub(super) mod remote;
#[cfg(unix)]
mod rollback;
mod routing;
mod safety;
// keep-sorted end
use super::{
    Event, Page, Running, Section, Snapshot, connect::trusted_login, render::default_model,
};
use crate::settings_window::tests::skill_fixture;
use gpui::{TestAppContext, VisualTestContext, px, size};
use sheprd_client::providers::{Model, ModelStatus, Preset, Provider};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) fn fixture() -> Snapshot {
    let preset = Preset {
        kind: "custom".into(),
        name: "OpenAI compatible".into(),
        auth: "optional_key".into(),
        available: true,
        ..Default::default()
    };
    let provider = |name: &str| Provider {
        id: name.into(),
        alias: name.into(),
        kind: "custom".into(),
        enabled: true,
        ready: true,
        endpoint: format!("https://{name}.invalid/v1"),
        models: vec![Model {
            id: "same-model".into(),
            choice: format!("opaque-{name}"),
            enabled: true,
            status: ModelStatus::Untested,
            ..Default::default()
        }],
        ..Default::default()
    };
    Snapshot {
        supports_routing: true,
        profile: "sheprd".into(),
        revision: 4,
        catalog: vec![preset],
        providers: vec![provider("one"), provider("two")],
        default_choice: Some("opaque-two".into()),
        ..Default::default()
    }
}

fn job(token: &Arc<AtomicBool>) -> Running {
    Running {
        cancel: token.clone(),
        message: String::new(),
        login: None,
        refresh_local: false,
        callback: None,
    }
}

#[test]
fn selection_uses_the_exact_provider_choice_and_never_substitutes_another() {
    let mut saved = fixture();
    assert_eq!(default_model(&saved).unwrap().0.alias, "two");
    saved.providers[1].models[0].enabled = false;
    assert!(default_model(&saved).is_none());
    saved.providers[1].models[0].enabled = true;
    saved.providers[1].ready = false;
    assert!(default_model(&saved).is_none());
}

#[test]
fn redirects_and_cross_provider_login_links_are_rejected() {
    let valid = "https://github.com/login/device";
    assert!(trusted_login("github-copilot", valid));
    assert!(trusted_login(
        "openai-codex",
        "https://auth.openai.com/oauth/authorize?state=fixture"
    ));
    assert!(!trusted_login("openai-codex", valid));
    for url in [
        "file:///tmp/example",
        "https://github.com.example/login/device",
        "https://github.com@bad.example/login/device",
        "https://x@github.com/login/device",
        "https://github.com:8443/login/device",
        "https://github.com/logout",
    ] {
        assert!(!trusted_login("github-copilot", url));
    }
}

#[gpui::test]
fn history_skips_disabled_models_in_both_directions(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.config.features.lumen = false;
            view.section = Section::General;
            view.nav_back = vec![Section::Tabs, Section::Models];
            view.nav_forward = vec![Section::Models];
            view.go_forward(window, cx);
            assert_eq!(view.section, Section::General);
            view.go_back(window, cx);
            assert_eq!(view.section, Section::Tabs);
            view.nav_forward.push(Section::Models);
            view.go_forward(window, cx);
            assert_eq!(view.section, Section::General);
            assert!(view.models.running.is_none());
        });
    });
}

#[gpui::test]
fn cancellation_invalidates_queued_progress_and_late_results(cx: &mut TestAppContext) {
    let mut page = Page::default();
    let token = Arc::new(AtomicBool::new(false));
    page.running = Some(job(&token));
    assert!(page.current(&token));
    cx.update(|cx| {
        page.progress(
            super::PrivateEvent(Event::Progress {
                message: "Checked 2 of 4 models".into(),
            }),
            cx,
        )
    });
    assert_eq!(
        page.running.as_ref().unwrap().message,
        "Checked 2 of 4 models"
    );
    page.running = Some(job(&Arc::new(AtomicBool::new(false))));
    assert!(token.load(Ordering::Acquire));
    assert!(!page.current(&token));
}

// GPUI's deterministic test scheduler rejects a wake from an OS thread.
// Only tests advance a virtual clock to drain the real helper's events.
pub(super) async fn next_event(
    incoming: &async_channel::Receiver<super::PrivateEvent>,
    cx: &gpui::AsyncApp,
) -> Option<super::PrivateEvent> {
    loop {
        match incoming.try_recv() {
            Ok(event) => return Some(event),
            Err(async_channel::TryRecvError::Closed) => return None,
            Err(async_channel::TryRecvError::Empty) => {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(5))
                    .await
            }
        }
    }
}

#[cfg(unix)]
pub(super) fn wait_until(
    cx: &mut VisualTestContext,
    ready: impl Fn(&mut VisualTestContext) -> bool,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(5));
        cx.run_until_parked();
        if ready(cx) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "provider helper did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub(super) fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    let point = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector}"))
        .center();
    cx.simulate_click(point, Default::default());
    cx.run_until_parked();
}

#[gpui::test]
fn tests_require_consent_and_cancel_without_launching_a_helper(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1000.), px(1400.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(fixture(), cx);
        cx.notify();
    });
    click(cx, "models-choice-test-0");
    view.read_with(cx,|view,_| {
        let pending = view.models.pending.as_ref().unwrap();
        assert!(matches!(&pending.operation, super::Operation::Detect { id, model:Some(model), revision:4, .. }
            if id == "one" && model == "same-model"));
        assert!(view.models.running.is_none());
    });
    click(cx, "models-reject");
    click(cx, "models-detect-1");
    view.read_with(cx, |view, _| {
        assert!(matches!(&view.models.pending.as_ref().unwrap().operation,
            super::Operation::Detect { id, model:None, .. } if id == "two"));
        assert!(view.models.running.is_none());
    });
}

#[gpui::test]
fn first_run_opens_a_masked_custom_form_and_leaving_cancels(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1000.), px(1200.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        let mut saved = fixture();
        saved.providers.clear();
        saved.default_choice = None;
        view.models.accept(saved, cx);
        cx.notify();
    });
    click(cx, "models-connect-0");
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    for id in [
        "models-key",
        "models-test",
        "models-save",
        "models-endpoint",
        "models-alias",
        "models-ids",
    ] {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    let token = Arc::new(AtomicBool::new(false));
    view.update(cx, |view, cx| {
        let field = view.models.form.as_ref().unwrap().key.clone();
        field.update(cx, |field, cx| field.set_text_quiet("fixture", cx));
        view.models.running = Some(job(&token));
        view.close_models(cx);
        assert!(field.read(cx).text().is_empty());
    });
    assert!(token.load(Ordering::Acquire));
}

/// Exercise GPUI, the production request encoder and the private child pipes
/// together. No account store, real helper, browser or provider is involved.
#[cfg(unix)]
#[gpui::test]
fn editing_tests_then_saves_only_to_the_local_profile(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("fixture");
    let mut saved = fixture();
    saved.providers[0].manual = vec!["manual-model".into()];
    let mut updated = saved.clone();
    updated.providers[0].models[0].id = "preview-model".into();
    updated.revision += 1;
    let result = serde_json::json!({"version":1, "event":"result", "snapshot":updated});
    let script = format!(
        r#"#!/bin/sh
set -eu
[ "$#" = 2 ] && [ "$1" = providers ] && [ "$2" = --json ] || exit 1
IFS= read -r line
case "$line" in
    *'"profile":"sheprd"'*'"revision":4'*'"id":"one"'*'"endpoint":"https://one.invalid/v1"'*'"models":["manual-model"]'*'"key":"fixture-only"'*) ;;
    *) exit 1 ;;
esac
echo '{{"version":1,"event":"progress","message":"Discovering"}}'
echo '{result}'
"#
    );
    crate::test_executable::write(&helper, script, 0o700).unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1000.), px(1500.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(helper);
        view.models.accept(saved.clone(), cx);
        cx.notify();
    });
    click(cx, "models-edit-0");
    let key = view.update(cx, |view, cx| {
        let key = view.models.form.as_ref().unwrap().key.clone();
        key.update(cx, |input, cx| input.set_text_quiet("fixture-only", cx));
        key
    });
    click(cx, "models-test");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&saved));
        assert!(
            view.models
                .notice
                .as_deref()
                .unwrap()
                .contains("preview-model"),
            "{:?}",
            view.models.notice
        );
    });
    click(cx, "models-save");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, cx| {
        assert_eq!(view.models.saved.as_ref(), Some(&updated));
        assert!(view.models.form.is_none());
        assert!(key.read(cx).text().is_empty());
    });
}

#[gpui::test]
fn login_waits_for_an_explicit_click_and_cancel_discards_the_challenge(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(960.), px(900.)));
    let token = Arc::new(AtomicBool::new(false));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(fixture(), cx);
        let preset = Preset {
            kind: "github-copilot".into(),
            name: "Copilot".into(),
            endpoint: "https://api.individual.githubcopilot.com".into(),
            auth: "oauth".into(),
            supports_oauth: true,
            available: true,
        };
        view.edit_model_provider(preset, None, cx);
        view.models.running = Some(job(&token));
        view.models.progress(
            super::PrivateEvent(Event::Login {
                url: "https://github.com/login/device".into(),
                code: "DEMO-ONLY".into(),
                expires_in: 60,
            }),
            cx,
        );
        cx.notify();
    });
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-login-open").is_some());
    assert!(cx.debug_bounds("models-key").is_none());
    click(cx, "models-cancel");
    assert!(token.load(Ordering::Acquire));
    view.read_with(cx, |view, _| {
        assert!(view.models.running.is_none());
        assert!(view.models.form.is_some());
    });
}

#[gpui::test]
fn options_are_scoped_to_the_edited_choice_and_cancel_is_local(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1000.), px(1500.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(fixture(), cx);
        cx.notify();
    });
    click(cx, "models-tune-0");
    click(cx, "models-wire-2");
    click(cx, "models-tool-mode-3");
    click(cx, "models-tuning-cancel");
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&fixture()));
        assert!(view.models.tuning.is_none());
    });
}

#[cfg(unix)]
#[gpui::test]
#[ignore = "requires SHEPRD_TEST_MOLTIS_ACP pointing to an explicit --features moltis helper"]
fn real_helper_saves_a_loopback_endpoint_and_selects_the_second_model(cx: &mut TestAppContext) {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };
    let binary = std::path::PathBuf::from(std::env::var_os("SHEPRD_TEST_MOLTIS_ACP").unwrap());
    assert!(binary.is_absolute() && binary.is_file());
    // Keep the private chat path within sockaddr_un even with a long TMPDIR.
    let home = tempfile::tempdir_in("/tmp").unwrap();
    std::os::unix::fs::symlink(binary, home.path().join("sheprd-acp")).unwrap();
    let wrapper = home.path().join("isolated");
    crate::test_executable::write(&wrapper,r#"#!/bin/sh
set -eu
root=${0%/*}
exec env -i PATH=/usr/bin:/bin HOME="$root" XDG_CONFIG_HOME="$root/config" XDG_STATE_HOME="$root/state" "$root/sheprd-acp" "$@"
"#,0o700).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let completion = listener.try_clone().unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("GET /v1/models "));
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
            assert!(!line.to_lowercase().starts_with("authorization:"));
        }
        let body = r#"{"data":[{"id":"fixture-a"},{"id":"fixture-b"}]}"#;
        write!(reader.get_mut(),"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1900.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(wrapper);
        view.open_models(cx);
    });
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.update(cx, |view, cx| {
        let saved = view.models.saved.as_ref().unwrap();
        assert!(saved.providers.is_empty());
        let mut preset = saved
            .catalog
            .iter()
            .find(|p| p.kind == "custom")
            .unwrap()
            .clone();
        preset.endpoint = endpoint.clone();
        view.edit_model_provider(preset, None, cx);
    });
    click(cx, "models-save");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        let saved = view.models.saved.as_ref().unwrap();
        assert!(!saved.providers.is_empty(), "{:?}", view.models.notice);
        assert_eq!(saved.providers[0].endpoint, endpoint);
        assert_eq!(default_model(saved).unwrap().1.id, "fixture-a");
    });
    server.join().unwrap();
    click(cx, "models-choice-select-1");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    click(cx, "models-reload");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    let supports_auxiliary = view.read_with(cx, |view, _| {
        let saved = view.models.saved.as_ref().unwrap();
        assert_eq!(default_model(saved).unwrap().1.id, "fixture-b");
        saved.auxiliary.is_some()
    });
    let choice = view.read_with(cx, |view, _| {
        view.models
            .saved
            .as_ref()
            .unwrap()
            .default_choice
            .clone()
            .unwrap()
    });
    crate::chat::verify_moltis_chat(&mut cx.cx, home.path(), completion, &choice);
    if supports_auxiliary {
        click(cx, "models-aux-open");
        click(cx, "models-aux-edit-titles");
        click(cx, "models-aux-pick-0");
        click(cx, "models-approve");
        wait_until(cx, |cx| {
            view.read_with(cx, |view, _| view.models.running.is_none())
        });
        click(cx, "models-reload");
        wait_until(cx, |cx| {
            view.read_with(cx, |view, _| view.models.running.is_none())
        });
        view.read_with(cx, |view, _| {
            let saved = view.models.saved.as_ref().unwrap();
            assert_eq!(
                saved.auxiliary.as_ref().unwrap().titles.as_ref(),
                Some(&saved.providers[0].models[0].choice)
            );
            assert_eq!(default_model(saved).unwrap().1.id, "fixture-b");
        });
    }
}

fn codex() -> Preset {
    Preset {
        kind: "openai-codex".into(),
        name: "Codex".into(),
        endpoint: "https://chatgpt.com/backend-api/codex".into(),
        auth: "oauth".into(),
        supports_oauth: true,
        available: true,
    }
}

#[cfg(unix)]
#[gpui::test]
fn manual_codex_uses_one_private_pipe_and_keeps_automatic_login(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("fixture");
    let mut saved = fixture();
    saved.revision += 1;
    let result = serde_json::json!({"version":1, "event":"result", "snapshot":saved});
    let script = format!(
        r#"#!/bin/sh
set -eu
[ "$#" = 2 ] && [ "$1" = providers ] && [ "$2" = --json ] || exit 1
IFS= read -r line
case "$line" in
    *'"op":"oauth_manual"'*'"revision":4'*'"kind":"openai-codex"'*) ;;
    *'"op":"oauth_manual"'*'"revision":5'*) echo '{{"version":1,"event":"error","code":"protocol","message":"fixture-only"}}'; exit 0 ;;
    *'"op":"oauth"'*'"kind":"openai-codex"'*) echo '{result}'; exit 0 ;;
    *) exit 1 ;;
esac
echo '{{"version":1,"event":"login","url":"https://auth.openai.com/oauth/authorize?state=fixture","code":"","expires_in":60}}'
IFS= read -r callback
[ "$callback" = '{{"op":"callback","input":"http://localhost:1455/auth/callback?code=fixture-only&state=fixture"}}' ] || exit 1
echo '{result}'
"#
    );
    crate::test_executable::write(&helper, script, 0o700).unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(960.), px(1100.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(helper);
        view.models.accept(fixture(), cx);
        view.edit_model_provider(codex(), None, cx);
    });
    click(cx, "models-manual");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| {
            view.models
                .running
                .as_ref()
                .is_none_or(|job| job.login.is_some())
        })
    });
    let field = view.update(cx, |view, cx| {
        let job = view.models.running.as_ref().unwrap();
        assert!(job.login.as_ref().unwrap().code.is_none());
        let field = job.callback.as_ref().unwrap().input.clone();
        field.update(cx, |field, cx| {
            field.set_text_quiet(
                "http://localhost:1455/auth/callback?code=fixture-only&state=fixture",
                cx,
            )
        });
        field
    });
    click(cx, "models-callback-submit");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.update(cx, |view, cx| {
        assert!(field.read(cx).text().is_empty());
        assert_eq!(view.models.saved.as_ref(), Some(&saved));
        view.edit_model_provider(codex(), None, cx);
    });
    // An older helper rejects the extension. Keep the draft, hide all
    // private helper diagnostics and allow a fresh automatic sign-in.
    click(cx, "models-manual");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.models.notice,
            Some(super::fl!("settings-models-manual-error"))
        );
        assert!(view.models.form.is_some());
    });
    click(cx, "models-save");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert!(view.models.form.is_none());
        assert_eq!(view.models.saved.as_ref(), Some(&saved))
    });
}

#[gpui::test]
fn stale_or_expired_callbacks_are_cleared_and_never_delivered(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(960.), px(1100.)));
    for expired in [false, true] {
        let (field, receiver) = view.update(cx, |view, cx| {
            view.section = Section::Models;
            view.models.accept(fixture(), cx);
            view.edit_model_provider(codex(), None, cx);
            let (callback, receiver) = view.callback(cx);
            let field = callback.input.clone();
            let mut running = job(&Arc::new(AtomicBool::new(false)));
            running.callback = Some(callback);
            view.models.running = Some(running);
            view.models.progress(
                super::PrivateEvent(Event::Login {
                    url: "https://auth.openai.com/oauth/authorize?state=fixture".into(),
                    code: String::new(),
                    expires_in: 60,
                }),
                cx,
            );
            if expired {
                view.models
                    .running
                    .as_mut()
                    .unwrap()
                    .login
                    .as_mut()
                    .unwrap()
                    .expires = std::time::Instant::now();
            }
            field.update(cx, |field, cx| field.set_text_quiet("fixture-only", cx));
            (field, receiver)
        });
        click(
            cx,
            if expired {
                "models-callback-submit"
            } else {
                "models-cancel"
            },
        );
        view.read_with(cx, |view, cx| {
            assert!(field.read(cx).text().is_empty());
            assert!(view.models.running.is_none());
            assert_eq!(view.models.saved.as_ref(), Some(&fixture()));
        });
        assert!(matches!(
            receiver.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }
}

#[cfg(unix)]
#[gpui::test]
fn a_stale_edit_discards_the_secret_and_requires_a_fresh_snapshot(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("fixture");
    let mut fresh = fixture();
    fresh.revision += 1;
    fresh.providers[0].enabled = false;
    let result = serde_json::json!({"version":1, "event":"result", "snapshot":fresh});
    let script = format!(
        r#"#!/bin/sh
set -eu
IFS= read -r line
case "$line" in
    *'"op":"save"'*) echo '{{"version":1,"event":"error","code":"stale","message":"fixture-only"}}' ;;
    *'"op":"snapshot"'*) echo '{result}' ;;
    *) exit 1 ;;
esac
"#
    );
    crate::test_executable::write(&helper, script, 0o700).unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1000.), px(1500.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(helper);
        view.models.accept(fixture(), cx);
        cx.notify();
    });
    click(cx, "models-edit-0");
    let key = view.update(cx, |view, cx| {
        let key = view.models.form.as_ref().unwrap().key.clone();
        key.update(cx, |input, cx| input.set_text_quiet("fake-key", cx));
        key
    });
    click(cx, "models-save");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, cx| {
        assert!(view.models.saved.is_none());
        assert!(view.models.form.is_none());
        assert!(view.models.pending.is_none());
        assert!(key.read(cx).text().is_empty());
    });
    click(cx, "models-reload");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&fresh))
    });
}

#[cfg(unix)]
#[gpui::test]
fn downgraded_helper_hides_the_cached_catalog_until_reload_succeeds(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("fixture");
    crate::test_executable::write(&helper, "#!/bin/sh\nexit 2\n", 0o700).unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1000.), px(1500.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(helper.clone());
        view.models.accept(fixture(), cx);
        cx.notify();
    });
    click(cx, "models-reload");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert!(view.models.saved.is_none());
        assert!(view.models.notice.is_some());
    });
    assert!(cx.debug_bounds("models-edit-0").is_none());
    let result = serde_json::json!({"version":1, "event":"result", "snapshot":fixture()});
    let script = format!("#!/bin/sh\nIFS= read -r line\necho '{result}'\n");
    crate::test_executable::write(&helper, script, 0o700).unwrap();
    click(cx, "models-reload");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&fixture()))
    });
}
