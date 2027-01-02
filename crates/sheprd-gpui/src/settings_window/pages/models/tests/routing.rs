//! Exercise routing before any chat exists. Identical model IDs at different
//! accounts must result in different destinations on the private pipe.
use super::*;
#[cfg(unix)]
use sheprd_client::providers::ProviderStreamTransport;
use sheprd_client::providers::{CacheRetention, WireApi};

fn catalog() -> Snapshot {
    let mut saved = fixture();
    let mut third = saved.providers[1].clone();
    third.alias = "third".into();
    third.id = "three".into();
    third.endpoint = "https://third.invalid/v1".into();
    third.models[0].choice = "opaque-three".into();
    saved.providers.push(third);
    let first = &mut saved.providers[0].models[0];
    first.tuning.strict_tools = Some(true);
    first.tuning.context_window = Some(32100);
    first.tuning.cache_retention = Some(CacheRetention::Short);
    saved
}

#[gpui::test]
fn transport_requires_capability_and_websocket_requires_explicit_custom_responses(
    cx: &mut TestAppContext,
) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1060.), px(1700.)));
    let mut saved = catalog();
    saved.supports_routing = false;
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(saved.clone(), cx);
        cx.notify();
    });
    click(cx, "models-tune-0");
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-transport-0").is_none());
    assert!(cx.debug_bounds("models-route-add").is_none());
    click(cx, "models-tuning-cancel");

    saved.supports_routing = true;
    view.update(cx, |view, cx| {
        view.models.accept(saved, cx);
        cx.notify();
    });
    click(cx, "models-tune-0");
    click(cx, "models-transport-1");
    assert!(cx.debug_bounds("models-transport-2").is_none());
    click(cx, "models-wire-2");
    click(cx, "models-transport-3");
    click(cx, "models-wire-1");
    click(cx, "models-route-add");
    click(cx, "models-route-choose-0");
    click(cx, "models-tuning-save");
    view.read_with(cx, |view, _| {
        let super::super::Operation::Tune { tuning, .. } =
            &view.models.pending.as_ref().unwrap().operation
        else {
            panic!()
        };
        assert_eq!(tuning.wire_api, Some(WireApi::ChatCompletions));
        assert!(tuning.stream_transport.is_none());
        assert_eq!(tuning.strict_tools, Some(true));
    });
}

#[cfg(unix)]
#[gpui::test]
fn only_explicit_consent_saves_the_reviewed_destinations_in_order(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("fixture");
    let saved = catalog();
    let mut updated = saved.clone();
    updated.revision += 1;
    let tuning = &mut updated.providers[0].models[0].tuning;
    tuning.fallbacks = vec!["opaque-three".into(), "opaque-two".into()];
    tuning.wire_api = Some(WireApi::Responses);
    tuning.stream_transport = Some(ProviderStreamTransport::Websocket);
    let expected = super::super::Request::new(
        "sheprd",
        super::super::Operation::Tune {
            revision: saved.revision,
            choice: "opaque-one".into(),
            tuning: tuning.clone(),
        },
    );
    let line = serde_json::to_string(&expected).unwrap();
    let result = serde_json::json!({"version":1,"event":"result","snapshot":updated});
    let script = format!(
        r#"#!/bin/sh
set -eu
[ "$#" = 2 ] && [ "$1" = providers ] && [ "$2" = --json ] || exit 1
IFS= read -r input
[ "$input" = '{line}' ] || exit 1
echo '{result}'
"#
    );
    crate::test_executable::write(&helper, script, 0o700).unwrap();
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1060.), px(2050.)));
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.helper = Some(helper);
        view.models.accept(saved.clone(), cx);
        cx.notify();
    });
    click(cx, "models-tune-0");
    click(cx, "models-wire-2");
    click(cx, "models-transport-2");
    click(cx, "models-route-add");
    click(cx, "models-route-choose-0");
    click(cx, "models-route-add");
    click(cx, "models-route-choose-0");
    click(cx, "models-route-up-1");
    click(cx, "models-tuning-save");
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    for selector in [
        "models-route-consent",
        "models-route-primary-description",
        "models-route-review-0-description",
        "models-route-review-1-description",
        "models-approve-routes",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector}");
    }
    view.read_with(cx, |view, _| {
        assert!(view.models.running.is_none());
        assert_eq!(view.models.saved.as_ref(), Some(&saved));
    });
    click(cx, "models-reject");
    view.read_with(cx, |view, _| {
        assert!(view.models.pending.is_none());
        assert!(view.models.running.is_none());
        assert_eq!(view.models.saved.as_ref(), Some(&saved));
    });
    click(cx, "models-tuning-save");
    click(cx, "models-approve-routes");
    wait_until(cx, |cx| {
        view.read_with(cx, |view, _| view.models.running.is_none())
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.models.saved.as_ref(), Some(&updated))
    });
}

#[gpui::test]
fn unavailable_or_rebound_choices_cannot_use_an_earlier_confirmation(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(skill_fixture);
    cx.simulate_resize(size(px(1060.), px(1700.)));
    let mut saved = catalog();
    saved.providers[2].models[0].status = ModelStatus::Limited;
    view.update(cx, |view, cx| {
        view.section = Section::Models;
        view.models.accept(saved, cx);
        cx.notify();
    });
    click(cx, "models-tune-0");
    click(cx, "models-route-add");
    click(cx, "models-route-choose-0");
    click(cx, "models-route-add");
    cx.update(|window, cx| crate::sidebar::layout_tests::full_draw(window, cx).clear(cx));
    assert!(cx.debug_bounds("models-route-empty").is_some());
    click(cx, "models-route-close");
    click(cx, "models-tuning-save");
    view.update(cx, |view, cx| {
        let saved = view.models.saved.as_mut().unwrap();
        saved.revision += 1;
        saved.providers[1].models[0].choice = "rotated".into();
        cx.notify();
    });
    click(cx, "models-approve-routes");
    view.read_with(cx, |view, _| assert!(view.models.running.is_none()));
    click(cx, "models-reject");
    click(cx, "models-tuning-save");
    view.read_with(cx, |view, _| {
        assert!(view.models.running.is_none());
        assert!(view.models.pending.is_none());
        assert_eq!(
            view.models.notice,
            Some(super::super::fl!("settings-models-route-invalid"))
        );
    });
}
