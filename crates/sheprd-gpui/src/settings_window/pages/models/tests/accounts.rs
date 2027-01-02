#[cfg(unix)]
use super::super::{Operation, Request};
use super::*;
use sheprd_client::providers::{Auxiliary, AuxiliaryRole, ImportSource};

pub(in crate::settings_window::pages::models) fn with_accounts() -> Snapshot {
    let mut saved = fixture();
    saved.catalog.push(Preset {
        kind: "openai-codex".into(),
        name: "Codex".into(),
        endpoint: "https://chatgpt.com/backend-api/codex".into(),
        auth: "oauth".into(),
        available: true,
        supports_oauth: true,
    });
    saved.imports.push(ImportSource {
        source: "codex-cli".into(),
        kind: saved.catalog[1].kind.clone(),
        audience: saved.catalog[1].endpoint.clone(),
        label: "Codex CLI (~/.codex/auth.json)".into(),
    });
    saved.auxiliary = Some(Auxiliary {
        titles: Some("opaque-two".into()),
        ..Default::default()
    });
    saved
}

#[gpui::test]
fn old_helpers_hide_account_features_and_custom_hosts_never_offer_import(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1500.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(fixture(), cx);
        cx.notify();
    });
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-aux-open").is_none());
    view.update(cx, |view, cx| {
        let mut saved = with_accounts();
        let preset = saved.catalog[0].clone();
        saved.imports[0].kind = preset.kind.clone();
        view.models.accept(saved, cx);
        view.edit_model_provider(preset, None, cx);
        view.review_import(0, cx);
        assert!(view.models.pending.is_none());
    });
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-import-0").is_none());
}

#[gpui::test]
fn no_import_after_a_key_or_destination_profile_or_revision_change(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        let saved = with_accounts();
        let preset = saved.catalog[1].clone();
        view.models.accept(saved.clone(), cx);
        view.edit_model_provider(preset, None, cx);
        view.review_import(0, cx);
        let operation = view.models.pending.take().unwrap().operation;
        assert!(view.permits_models(&operation, cx));
        let form = view.models.form.as_ref().unwrap();
        form.key
            .update(cx, |input, cx| input.set_text_quiet("fixture-only", cx));
        assert!(!view.permits_models(&operation, cx));
        form.key
            .update(cx, crate::search_input::SearchInput::clear_secret);
        form.endpoint.update(cx, |input, cx| {
            input.set_text_quiet("https://other.invalid", cx)
        });
        assert!(!view.permits_models(&operation, cx));
        form.endpoint.update(cx, |input, cx| {
            input.set_text_quiet(&saved.catalog[1].endpoint, cx)
        });
        view.models.saved.as_mut().unwrap().profile = "simple".into();
        assert!(!view.permits_models(&operation, cx));
        view.models.saved.as_mut().unwrap().profile = "sheprd".into();
        view.models.saved.as_mut().unwrap().revision += 1;
        assert!(!view.permits_models(&operation, cx));
        assert!(view.models.running.is_none());
    });
}

#[cfg(unix)]
fn helper(dir: &std::path::Path, op: Operation, result: &Snapshot) -> std::path::PathBuf {
    let helper = dir.join("script");
    let line = serde_json::to_string(&Request::new("sheprd", op)).unwrap();
    let result = serde_json::json!({"version":1, "event":"result", "snapshot":result});
    let script = format!(
        r#"#!/bin/sh
set -eu
IFS= read -r line
[ "$line" = '{line}' ] || exit 1
echo '{{"version":1,"event":"progress","message":"fixture-private"}}'
echo '{result}'
"#
    );
    crate::test_executable::write(&helper, script, 0o700).unwrap();
    helper
}

#[cfg(unix)]
#[gpui::test]
fn codex_import_sends_only_reviewed_metadata_after_consent(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1600.)));
    let saved = with_accounts();
    let mut updated = saved.clone();
    updated.revision += 1;
    let script = helper(
        tmp.path(),
        Operation::Import {
            revision: saved.revision,
            source: "codex-cli".into(),
            kind: "openai-codex".into(),
            audience: saved.catalog[1].endpoint.clone(),
            alias: "Codex".into(),
            consent: true,
        },
        &updated,
    );
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(script);
        view.models.accept(saved.clone(), cx);
        cx.notify();
    });
    click(cx, "models-add");
    click(cx, "models-connect-1");
    click(cx, "models-import-0");
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-rotation").is_some());
    assert!(cx.debug_bounds("models-import-from").is_some());
    assert!(cx.debug_bounds("models-import-to").is_some());
    click(cx, "models-reject");
    view.read_with(cx, |view, _| {
        assert!(view.models.running.is_none());
        assert_eq!(view.models.saved.as_ref(), Some(&saved));
        assert!(view.models.form.is_some());
    });
    click(cx, "models-import-0");
    click(cx, "models-approve");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&updated));
        assert!(view.models.form.is_none());
    });
}

#[gpui::test]
fn auxiliary_review_identifies_the_data_for_each_role(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view, cx| {
        view.models.accept(with_accounts(), cx);
        for (role, question) in [
            (
                AuxiliaryRole::Compaction,
                super::super::fl!("settings-models-aux-consent-compaction"),
            ),
            (
                AuxiliaryRole::Vision,
                super::super::fl!("settings-models-aux-consent-vision"),
            ),
            (
                AuxiliaryRole::Titles,
                super::super::fl!("settings-models-aux-consent-titles"),
            ),
        ] {
            view.review_auxiliary(role, Some("opaque-one".into()), cx);
            assert_eq!(view.models.pending.take().unwrap().question, question);
            assert!(view.models.running.is_none());
        }
    });
}

#[cfg(unix)]
#[gpui::test]
fn auxiliary_uses_the_reviewed_choice_and_can_be_unset(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1600.)));
    let saved = with_accounts();
    let mut updated = saved.clone();
    updated.revision += 1;
    updated.auxiliary.as_mut().unwrap().vision = Some("opaque-one".into());
    let op = |revision, choice| Operation::Auxiliary {
        revision,
        role: AuxiliaryRole::Vision,
        choice,
        consent: true,
    };
    let script = helper(tmp.path(), op(4, Some("opaque-one".into())), &updated);
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(script);
        view.models.accept(saved.clone(), cx);
        cx.notify();
    });
    click(cx, "models-aux-open");
    click(cx, "models-aux-edit-vision");
    click(cx, "models-aux-pick-1");
    click(cx, "models-reject");
    view.read_with(cx, |view, _| {
        assert!(view.models.running.is_none());
        assert_eq!(view.models.saved.as_ref(), Some(&saved));
    });
    click(cx, "models-aux-pick-0");
    click(cx, "models-approve");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&updated))
    });
    let mut cleared = saved.clone();
    cleared.revision += 2;
    let next = tmp.path().join("next");
    std::fs::create_dir(&next).unwrap();
    let script = helper(&next, op(5, None), &cleared);
    view.update(cx, |view, _| view.models.helper = Some(script));
    click(cx, "models-aux-open");
    click(cx, "models-aux-clear-vision");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&cleared))
    });
}

#[gpui::test]
fn auxiliary_refuses_expired_unavailable_and_unknown_choices(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view, cx| {
        let mut saved = with_accounts();
        saved.providers[1].models[0].status = ModelStatus::Unavailable;
        view.models.accept(saved, cx);
        view.review_auxiliary(AuxiliaryRole::Compaction, Some("opaque-two".into()), cx);
        assert!(view.models.pending.is_none());
        view.review_auxiliary(AuxiliaryRole::Compaction, Some("opaque-one".into()), cx);
        let operation = view.models.pending.take().unwrap().operation;
        assert!(view.permits_models(&operation, cx));
        view.models.saved.as_mut().unwrap().providers[0].models[0].choice = "replaced".into();
        assert!(!view.permits_models(&operation, cx));
        view.review_auxiliary(AuxiliaryRole::Compaction, Some("unknown".into()), cx);
        assert!(view.models.pending.is_none());
    });
}
