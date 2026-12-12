//! The monitor tab: a click on a device's load opens it, once per
//! device; a bedside host's load shows the rich tooltip and its page its
//! sections, tables and span picker; a host without bedside shows Sheprd's
//! own sample and what bedside adds.
use crate::{
    SheprdWindow,
    browser::{Location, Store},
    sidebar::layout_tests::{fixture_window, full_draw, snapshot},
    state::ConnectionStatus,
    system_load::{Memory, Sample},
    system_monitor::Span,
    usage::Host,
};
use gpui::{Entity, Modifiers, VisualTestContext, px, size};
use std::{sync::Arc, time::Duration};

pub(super) fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| full_draw(window, cx).clear(cx));
}

pub(super) fn sample() -> Sample {
    Sample {
        cpu: Some(42.),
        memory: Some(Memory {
            used: 8 << 30,
            total: 16 << 30,
        }),
        cores: Some(4),
        uptime: Some(3_600),
        ..Sample::default()
    }
}

/// A connected window showing workspace `w0`, with this machine's load in
/// the status bar.
pub(super) fn window(
    cx: &mut gpui::TestAppContext,
    bedside: bool,
) -> (Entity<SheprdWindow>, &mut VisualTestContext) {
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut view = fixture_window(window, cx);
        let mut shown = snapshot(4);
        shown.focused_workspace_id = Some("w0".into());
        shown.focused_tab_id = Some("t0".into());
        view.live.snapshot = Some(Arc::new(shown));
        view.live.status = ConnectionStatus::Connected;
        view.config.show_system_load = true;
        #[cfg(feature = "bedside")]
        if bedside {
            view.system_load
                .record_glance(Host::Local, sample(), super::glance(5_000, 42.));
        }
        if !bedside {
            view.system_load.record(Host::Local, sample());
        }
        view
    });
    cx.simulate_resize(size(px(1400.), px(1000.)));
    draw(cx);
    (view, cx)
}

pub(super) fn monitor_tabs(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| {
        let scope = crate::browser::scope(&view.read(cx).endpoints[0]);
        cx.try_global::<Store>().map_or(0, |store| {
            store
                .in_workspace(&scope, "w0")
                .filter(|tab| matches!(tab.location, Some(Location::SystemMonitor { .. })))
                .count()
        })
    })
}

pub(super) fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector}"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    draw(cx);
}

#[gpui::test]
fn a_click_on_the_load_opens_the_devices_monitor_once(cx: &mut gpui::TestAppContext) {
    let (view, cx) = window(cx, false);
    assert!(cx.debug_bounds("system-monitor-tab").is_none());
    click(cx, "system-load");
    assert_eq!(monitor_tabs(&view, cx), 1);
    let tab = cx.debug_bounds("system-monitor-tab").unwrap();
    // Without bedside: Sheprd's own sample, and what bedside adds.
    for part in [
        "system-monitor-header",
        "system-monitor-sampled",
        "system-monitor-no-bedside",
    ] {
        let bounds = cx.debug_bounds(part).unwrap_or_else(|| panic!("{part}"));
        assert!(tab.contains(&bounds.origin), "{part} lies in the tab");
    }
    assert!(
        cx.debug_bounds("system-monitor-span-day").is_none(),
        "no history to pick from"
    );
    assert!(view.read_with(cx, |view, _| view.system_monitor_open()));
    // A second click brings back the same tab.
    click(cx, "system-load");
    assert_eq!(monitor_tabs(&view, cx), 1);
}

#[gpui::test]
fn closing_the_tab_drops_its_page(cx: &mut gpui::TestAppContext) {
    let (view, cx) = window(cx, false);
    click(cx, "system-load");
    let id = view.read_with(cx, |view, _| {
        *view.system_monitor.pages.keys().next().unwrap()
    });
    cx.update(|_, cx| Store::update(cx, |store| store.close(id)));
    cx.update(|_, cx| view.update(cx, |view, cx| view.poll_system_monitor(cx)));
    assert!(!view.read_with(cx, |view, _| view.system_monitor_open()));
}

#[cfg(feature = "bedside")]
#[gpui::test]
fn a_bedside_hosts_load_shows_it_at_a_glance(cx: &mut gpui::TestAppContext) {
    let (_view, cx) = window(cx, true);
    assert!(cx.debug_bounds("system-load-tip").is_none());
    let load = cx.debug_bounds("system-load").unwrap();
    cx.simulate_mouse_move(load.center(), None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(600));
    draw(cx);
    assert!(
        cx.debug_bounds("system-load-tip").is_some(),
        "the rich tooltip"
    );
    assert!(cx.debug_bounds("hint").is_none(), "not the plain one");
}

#[cfg(feature = "bedside")]
#[gpui::test]
fn a_bedside_hosts_page_has_its_sections_tables_and_spans(cx: &mut gpui::TestAppContext) {
    let (view, cx) = window(cx, true);
    click(cx, "system-load");
    cx.update(|_, cx| view.update(cx, |view, cx| view.poll_system_monitor(cx)));
    draw(cx);
    for part in [
        "system-monitor-section-cpu",
        "system-monitor-section-memory",
        "system-monitor-section-gpu",
        "system-monitor-section-disks",
        "system-monitor-section-network",
        "system-monitor-section-sensors",
        "system-monitor-section-power",
        "system-monitor-section-battery",
        "system-monitor-processes",
        "system-monitor-ports",
        "system-monitor-agents",
        "system-monitor-jobs",
        "system-monitor-alerts",
    ] {
        assert!(cx.debug_bounds(part).is_some(), "{part}");
    }
    // A span shows as picked at once, before its history is read.
    click(cx, "system-monitor-span-day");
    let span = view.read_with(cx, |view, _| {
        view.system_monitor.pages.values().next().unwrap().span
    });
    assert_eq!(span, Span::Day);
    assert!(
        cx.debug_bounds("system-monitor-section-cpu").is_none(),
        "reading its history"
    );
    // Once processes come, a click on Memory sorts them by it.
    click(cx, "system-monitor-span-live");
    let processes = bedside_client::proto::procs::parse(
        b"sort=cpu\nkeys=cpu,mem\n\n42\tme\t12.5\t1048576\t-\t-\t-\t-\t-\tnode\tnode vite\n",
    )
    .unwrap();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            for page in view.system_monitor.pages.values_mut() {
                page.data
                    .apply(crate::system_monitor::feed::Update::Processes(
                        processes.clone(),
                    ));
            }
            cx.notify();
        })
    });
    // Tall enough to show the table under every section's graphs.
    cx.simulate_resize(size(px(1400.), px(6000.)));
    draw(cx);
    click(cx, "system-monitor-sort-mem");
    let sort = view.read_with(cx, |view, _| {
        view.system_monitor.pages.values().next().unwrap().sort
    });
    assert_eq!(sort, bedside_client::SortKey::Mem);
    assert!(view.read_with(cx, |view, _| {
        view.system_monitor
            .pages
            .values()
            .next()
            .unwrap()
            .drawn
            .is_some()
    }));
}
