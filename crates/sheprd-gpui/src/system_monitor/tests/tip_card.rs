//! The tooltip of a bedside host's load: a card with a row per part and
//! the CPU's recent samples, read from the glance the sampler holds, so
//! hovering asks the daemon nothing.
use super::{
    INFO, SERIAL,
    page::{draw, window},
};
use crate::{
    system_load::bedside::{Link, register_for_tests},
    usage::Host,
};
use bedside_client::{Info, testing::FakeDaemon};
use gpui::{Modifiers, VisualTestContext};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

fn hover(cx: &mut VisualTestContext) {
    let load = cx.debug_bounds("system-load").unwrap();
    cx.simulate_mouse_move(load.center(), None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(600));
    draw(cx);
}

#[gpui::test]
fn the_card_has_a_row_per_part_and_the_cpu_graph(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (_view, cx) = window(cx, true);
    assert!(cx.debug_bounds("system-load-tip").is_none());
    hover(cx);
    let tip = cx.debug_bounds("system-load-tip").expect("the card");
    assert!(cx.debug_bounds("hint").is_none(), "not the plain tooltip");
    for row in [
        "system-load-tip-cpu",
        "system-load-tip-cores",
        "system-load-tip-memory",
        "system-load-tip-swap",
        "system-load-tip-gpu",
        "system-load-tip-disk",
        "system-load-tip-volumes",
        "system-load-tip-network",
        "system-load-tip-sensors",
        "system-load-tip-power",
        "system-load-tip-battery",
    ] {
        let bounds = cx.debug_bounds(row).unwrap_or_else(|| panic!("{row}"));
        assert!(tip.contains(&bounds.origin), "{row} in the card");
    }
}

#[gpui::test]
fn hovering_asks_the_daemon_nothing(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let _served = daemon.serve(move |kind, _, daemon| {
        log.lock().unwrap().push(kind);
        daemon.directory(&[("cpu", 10)])
    });
    let live = client.subscribe().unwrap();
    let link = Arc::new(Link::new(Info::parse(INFO.as_bytes()), live, false, None));
    register_for_tests(&Host::Local, &link);
    let (_view, cx) = window(cx, true);
    // The window's own first ticks (its history fill) come before the
    // baseline: the same time passes without a hover.
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_millis(600));
        draw(cx);
    }
    let before = asked.lock().unwrap().clone();
    for _ in 0..3 {
        hover(cx);
        assert!(cx.debug_bounds("system-load-tip").is_some());
    }
    let after = asked.lock().unwrap().clone();
    assert_eq!(after, before, "requests while hovering");
    drop(link);
}

/// An open card follows the host's newer glances as the window publishes
/// them, asking nothing more.
#[gpui::test]
fn an_open_card_follows_newer_samples(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let first = super::glance(5_000, 42.);
    let (_view, cx) = window(cx, true);
    let tip = cx.update(|window, cx| {
        let theme = crate::config::Theme::default();
        let build = crate::system_monitor::Tip::tooltip(
            Host::Local,
            "box".into(),
            first.clone(),
            &theme,
            None,
        );
        build(window, cx)
            .downcast::<crate::system_monitor::Tip>()
            .expect("the card's view")
    });
    let cpu = |cx: &mut VisualTestContext| tip.read_with(cx, |tip, _| tip.glance.sample.get("cpu"));
    assert_eq!(cpu(cx), Some(42.));
    let mut load = crate::system_load::SystemLoad::default();
    load.record_glance(
        Host::Local,
        crate::system_load::Sample::default(),
        super::later(&first, 5_001, 77.),
    );
    cx.update(|_, cx| crate::system_load::publish(&load, cx));
    cx.run_until_parked();
    assert_eq!(cpu(cx), Some(77.));
}

#[test]
fn gpu_card_detail_includes_power_alongside_temperature_and_vram() {
    let summary = crate::system_monitor::summary::Summary::of(&super::glance(5_000, 42.));
    let card = summary.cards.first().expect("fixture includes a GPU");
    assert!(card.power.is_some(), "fixture GPU reports power");
    let detail = crate::system_monitor::tip::gpu_detail(card);
    assert!(
        detail.iter().any(|part| part.ends_with('W')),
        "expected GPU power in rich tooltip detail: {detail:?}"
    );
}
