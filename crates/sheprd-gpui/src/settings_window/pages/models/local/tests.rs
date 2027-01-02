#![allow(clippy::unwrap_used)]
use super::super::{
    Section,
    tests::{click, fixture},
};
use super::{Edit, KIND, LocalAction, LocalModel, LocalState, Operation, Snapshot};
use crate::settings_window::tests::skill_fixture;
use gpui::{TestAppContext, px, size};
use sheprd_client::providers::{LocalSearchResult, LocalSuggestion, Model, ModelStatus, Provider};

#[cfg(target_os = "linux")]
mod capture;

fn local_fixture() -> Snapshot {
    let mut saved = fixture();
    saved.supports_local = true;
    saved.providers.push(Provider {
        id: "local".into(),
        kind: KIND.into(),
        alias: "On device · Aspen".into(),
        enabled: true,
        ready: true,
        endpoint: "local://gguf".into(),
        models: vec![Model {
            id: "aspen-3b".into(),
            choice: "local-choice".into(),
            enabled: true,
            status: ModelStatus::Untested,
            ..Default::default()
        }],
        ..Default::default()
    });
    saved.local = Some(LocalState {
        total_ram_gb: 32,
        backends: vec!["GGUF".into()],
        suggestions: vec![LocalSuggestion {
            id: "larch-7b".into(),
            backend: "GGUF".into(),
            name: "Larch 7B Instruct".into(),
        }],
        results: vec![],
        models: vec![LocalModel {
            id: "aspen-3b".into(),
            name: "Aspen 3B Instruct".into(),
            backend: "GGUF".into(),
            state: "idle".into(),
            bytes: 2_500_000_000,
            gpu_layers: 16,
            idle_timeout_secs: Some(300),
        }],
    });
    saved
}

#[gpui::test]
fn local_controls_need_capability_and_no_http_actions_are_offered(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1800.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(fixture(), cx);
        cx.notify();
    });
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("local-open").is_none());
    view.update(cx, |view, cx| {
        let mut snapshot = local_fixture();
        snapshot.local = None;
        view.models.accept(snapshot, cx);
        cx.notify();
    });
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("local-open").is_some());
    assert!(cx.debug_bounds("models-edit-2").is_none());
    assert!(cx.debug_bounds("models-detect-2").is_none());
    click(cx, "models-tune-0");
    click(cx, "models-route-add");
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-route-choose-0").is_some());
    assert!(cx.debug_bounds("models-route-choose-1").is_none());
}

#[gpui::test]
fn network_queries_files_and_removal_require_separate_reviews(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1700.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        let mut saved = local_fixture();
        saved
            .local
            .as_mut()
            .unwrap()
            .results
            .push(LocalSearchResult {
                id: "demo/model".into(),
                downloads: 50,
                likes: 2,
            });
        view.update_local(&saved, cx);
        view.models.accept(saved, cx);
        view.models
            .local
            .as_ref()
            .unwrap()
            .query
            .update(cx, |query, cx| query.set_text_quiet("aspen", cx));
        cx.notify();
    });
    click(cx, "local-search");
    view.read_with(cx,|view,_|{
        assert!(matches!(&view.models.pending.as_ref().unwrap().operation,Operation::Local{action:LocalAction::Search{consent:true,query,..},..} if query=="aspen"));
        assert!(view.models.running.is_none());
    });
    click(cx, "models-reject");
    click(cx, "local-remove-0");
    view.read_with(cx,|view,_|assert!(matches!(&view.models.pending.as_ref().unwrap().operation,Operation::Local{action:LocalAction::Remove{consent:true,id},..} if id=="aspen-3b")));
    click(cx, "models-reject");
    click(cx, "local-result-0");
    click(cx, "local-submit");
    view.update(cx, |view, cx| {
        assert!(view.models.pending.is_none());
        let Some(Edit::File { filename, .. }) = &view.models.local.as_ref().unwrap().editing else {
            panic!()
        };
        filename.update(cx, |f, cx| f.set_text_quiet("model-Q4.gguf", cx));
    });
    click(cx, "local-submit");
    view.read_with(cx,|view,_|{
        let pending=view.models.pending.as_ref().unwrap();
        assert!(pending.question.contains("demo/model/model-Q4.gguf"));
        assert!(matches!(&pending.operation,Operation::Local{action:LocalAction::Download{consent:true,filename:Some(file),..},..} if file=="model-Q4.gguf"));
        assert!(view.models.running.is_none());
    });
}

#[cfg(unix)]
#[gpui::test]
fn synthetic_helper_drives_status_load_options_cancel_refresh_and_selection(
    cx: &mut TestAppContext,
) {
    use super::super::tests::wait_until;
    use gpui::VisualTestContext;

    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("models");
    let mut saved = local_fixture();
    let result = |snapshot: &Snapshot| {
        serde_json::json!({"version":1,"event":"result","snapshot":snapshot}).to_string()
    };
    let idle = result(&saved);
    let mut off = saved.clone();
    off.local.as_mut().unwrap().models[0].state = "unloaded".into();
    let unloaded = result(&off);
    let mut tuned = saved.clone();
    tuned.local.as_mut().unwrap().models[0].gpu_layers = 24;
    let updated = result(&tuned);
    saved.local = None;
    let mut chosen = saved.clone();
    chosen.default_choice = Some("local-choice".into());
    let selected = result(&chosen);
    let script = format!(
        r#"#!/bin/sh
set -eu
IFS= read -r line
case "$line" in
 *'"kind":"status"'*|*'"kind":"load","id":"aspen-3b"'*) echo '{idle}' ;;
 *'"kind":"unload","id":"aspen-3b"'*) echo '{unloaded}' ;;
 *'"kind":"settings"'*'"gpu_layers":24'*'"idle_timeout_secs":300'*) echo '{updated}' ;;
 *'"op":"select"'*'"choice":"local-choice"'*) echo '{selected}' ;;
 *'"kind":"download"'*'"id":"larch-7b"'*'"consent":true'*) echo '{{"version":1,"event":"progress","message":"Downloading 24%"}}'; IFS= read -r stop ;;
 *) exit 1 ;;
esac
"#
    );
    crate::test_executable::write(&helper, script, 0o700).unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1050.), px(1700.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(helper);
        view.models.accept(saved, cx);
        cx.notify();
    });
    let done = |cx: &mut VisualTestContext| {
        wait_until(cx, |cx| {
            view.read_with(cx, |view, _| view.models.running.is_none())
        })
    };
    for (id, state) in [
        ("local-open", "idle"),
        ("local-toggle-0", "unloaded"),
        ("local-toggle-0", "idle"),
    ] {
        click(cx, id);
        done(cx);
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.models
                    .saved
                    .as_ref()
                    .unwrap()
                    .local
                    .as_ref()
                    .unwrap()
                    .models[0]
                    .state,
                state
            )
        });
    }
    click(cx, "local-options-0");
    view.update(cx, |view, cx| {
        let Some(Edit::Options { layers, .. }) = &view.models.local.as_ref().unwrap().editing
        else {
            panic!()
        };
        layers.update(cx, |f, cx| f.set_text_quiet("24", cx));
    });
    click(cx, "local-submit");
    done(cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&tuned))
    });
    click(cx, "local-download-0");
    click(cx, "models-approve");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| {
            view.models
                .running
                .as_ref()
                .is_some_and(|job| job.message.contains("24%"))
        })
    });
    click(cx, "models-cancel");
    done(cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&local_fixture()))
    });
    click(cx, "local-select-0");
    done(cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&chosen))
    });
}
