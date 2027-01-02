use super::super::{
    Error, Operation,
    catalog::{Catalog, destination},
};
use super::*;
use sheprd_client::providers::MAX_FALLBACKS;

#[test]
fn provider_render_work_is_bounded_even_when_the_wire_message_is_small() {
    let mut snapshot = fixture();
    snapshot.catalog[0].endpoint = "a".repeat(1_000_000);
    snapshot.providers = (0..5000)
        .map(|i| Provider {
            id: i.to_string(),
            kind: "custom".into(),
            ..Default::default()
        })
        .collect();
    assert!(serde_json::to_vec(&snapshot).unwrap().len() < sheprd_client::providers::EVENT_LIMIT);
    assert!(matches!(Catalog::prepare(snapshot), Err(Error::Limit)));
    let mut snapshot = fixture();
    snapshot.providers[0].models[0].tuning.fallbacks = vec!["opaque-two".into(); MAX_FALLBACKS + 1];
    assert!(
        Catalog::prepare(snapshot).unwrap().snapshot.providers[0]
            .models
            .is_empty()
    );
}

#[test]
fn unsafe_entries_do_not_hide_healthy_accounts_or_change_opaque_choices() {
    for control in ['\n', '\u{202e}', '\u{2067}', '\u{200f}'] {
        let mut saved = accounts::with_accounts();
        saved.providers[0].models[0].id.push(control);
        saved.providers[1].alias = "東京".into();
        saved.providers[1].models[0].choice = "opaque\nchoice".into();
        saved.catalog[0].name.push(control);
        saved.imports[0].label.push(control);
        let prepared = Catalog::prepare(saved).unwrap();
        assert!(prepared.hidden);
        let snapshot = prepared.snapshot;
        assert!(snapshot.imports.is_empty());
        assert_eq!(snapshot.catalog.len(), 1);
        assert!(snapshot.providers[0].models.is_empty());
        assert_eq!(snapshot.providers[0].id, "one");
        assert_eq!(
            destination(&snapshot, "opaque\nchoice").unwrap().0.alias,
            "東京"
        );
    }
    let mut saved = fixture();
    saved.providers[0].models[0].choice = "opaque-two".into();
    assert!(destination(&saved, "opaque-two").is_none());
}

#[gpui::test]
fn unsafe_account_allows_only_removal_and_others_stay_editable(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1500.)));
    let mut saved = fixture();
    saved.providers[0].endpoint.push('\u{202e}');
    saved.providers[0].alias.push('\u{2067}');
    let catalog = Catalog::prepare(saved).unwrap();
    assert!(catalog.blocked.contains("one"));
    assert!(super::super::safe_identity(
        &catalog.snapshot.providers[0].endpoint
    ));
    assert!(destination(&catalog.snapshot, "opaque-one").is_none());
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(catalog.snapshot, cx);
        view.models.blocked = catalog.blocked;
        cx.notify();
    });
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-edit-0").is_none());
    assert!(cx.debug_bounds("models-edit-1").is_some());
    click(cx, "models-remove-0");
    view.read_with(cx, |view, _| {
        assert!(matches!(&view.models.pending.as_ref().unwrap().operation, Operation::Remove {id, revision:4} if id == "one"));
    });
}

#[gpui::test]
fn editing_an_enterprise_account_preserves_its_origin_and_manual_ids(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view, cx| {
        let mut saved = fixture();
        let provider = &mut saved.providers[0];
        provider.endpoint = "https://api.enterprise.githubcopilot.com".into();
        provider.kind = "github-copilot".into();
        provider.manual = vec!["model,a".into(), "model-b".into()];
        let preset = Preset {
            endpoint: "https://api.individual.githubcopilot.com".into(),
            kind: provider.kind.clone(),
            auth: "oauth".into(),
            ..Default::default()
        };
        view.edit_model_provider(preset, Some(provider), cx);
        let form = view.models.form.as_ref().unwrap();
        form.alias
            .update(cx, |input, cx| input.set_text_quiet("Updated", cx));
        let draft = form.draft(cx).unwrap();
        assert_eq!(draft.models, provider.manual);
        assert_eq!(draft.endpoint, provider.endpoint);
        assert!(form.oauth_origin(cx).contains(&draft.endpoint));
        form.models
            .update(cx, |input, cx| input.set_text_quiet("new, other", cx));
        assert_eq!(form.draft(cx).unwrap().models, ["new", "other"]);
    });
}

#[cfg(unix)]
#[gpui::test]
fn post_publish_failures_reload_once_and_keep_a_safe_warning(cx: &mut TestAppContext) {
    for code in ["cleanup", "storage"] {
        let tmp = tempfile::tempdir().unwrap();
        let helper = tmp.path().join("fixture");
        let mut fresh = fixture();
        fresh.revision += 1;
        fresh.providers.remove(0);
        let result = serde_json::json!({"version":1, "event":"result", "snapshot":fresh});
        let script = format!(
            r#"#!/bin/sh
set -eu
IFS= read -r line
case "$line" in
    *'"op":"remove"'*) echo '{{"version":1,"event":"error","code":"{code}","message":"private-detail"}}' ;;
    *'"op":"snapshot"'*) echo '{result}' ;;
    *) exit 1 ;;
esac
"#
        );
        crate::test_executable::write(&helper, script, 0o700).unwrap();
        let (view, cx) = cx.add_window_view(skill_fixture);
        view.update(cx, |view, cx| {
            view.section = Section::Models;
            view.models.helper = Some(helper);
            view.models.accept(fixture(), cx);
            view.run_models(
                Operation::Remove {
                    revision: 4,
                    id: "one".into(),
                },
                cx,
            );
        });
        wait_until(cx, |cx| {
            view.read_with(cx, |v, _| v.models.running.is_none())
        });
        view.read_with(cx, |view, _| {
            assert_eq!(view.models.saved.as_ref(), Some(&fresh));
            let warning = view.models.warning.as_deref().unwrap();
            assert!(!warning.contains("private-detail"));
        });
    }
}

#[gpui::test]
fn paged_accounts_keep_their_original_edit_targets(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(4100.)));
    view.update(cx, |view, cx| {
        let mut saved = fixture();
        saved.providers = (0..11)
            .map(|i| Provider {
                id: format!("id-{i}"),
                alias: format!("Account {i}"),
                kind: "custom".into(),
                endpoint: "https://example.invalid".into(),
                ..Default::default()
            })
            .collect();
        view.section = Section::Models;
        view.models.accept(saved, cx);
        cx.notify();
    });
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-edit-0").is_some());
    assert!(cx.debug_bounds("models-edit-10").is_none());
    click(cx, "models-accounts-next");
    click(cx, "models-edit-10");
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.models.form.as_ref().unwrap().id.as_deref(),
            Some("id-10")
        );
    });
}

#[gpui::test]
fn incomplete_provider_keeps_the_masked_input_without_starting_a_worker(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    view.update(cx, |view, cx| {
        let saved = fixture();
        view.section = Section::Models;
        view.edit_model_provider(saved.catalog[0].clone(), None, cx);
        view.models.saved = Some(saved);
        let key = view.models.form.as_ref().unwrap().key.clone();
        key.update(cx, |input, cx| input.set_text_quiet("fixture-key", cx));
        view.submit_provider(false, cx);
        assert!(view.models.running.is_none());
        assert!(view.models.notice.is_some());
        assert_eq!(key.read(cx).text(), "fixture-key");
        view.close_models(cx);
        assert!(key.read(cx).text().is_empty());
    });
}
