//! A bedside host's monitor tab laid out as bedside's btop view: a grid
//! that fills a wide tab without scrolling, with the processes on the
//! right at full height, and one column in a narrow tab, where the
//! lower-priority panels fold to their title lines.
use super::{
    SERIAL,
    page::{click, draw, window},
};
use crate::{SheprdWindow, system_monitor::Span};
use gpui::{Entity, ScrollDelta, ScrollEvent, VisualTestContext, point, px, size};

/// The bedside host's monitor, open in a window `width` by `height`.
fn open(
    cx: &mut gpui::TestAppContext,
    width: f32,
    height: f32,
) -> (Entity<SheprdWindow>, &mut VisualTestContext) {
    let (view, cx) = window(cx, true);
    cx.simulate_resize(size(px(width), px(height)));
    draw(cx);
    click(cx, "system-load");
    cx.update(|_, cx| view.update(cx, |view, cx| view.poll_system_monitor(cx)));
    draw(cx);
    (view, cx)
}

fn processes(view: &Entity<SheprdWindow>, cx: &mut VisualTestContext) {
    // A protocol 4 row has 25 columns; the last 14 are unknown here.
    let answer = bedside_client::proto::procs::parse(
        b"sort=cpu\nkeys=cpu,mem\n\n42\tme\t12.5\t1048576\t-\t-\t-\t-\t-\tnode\tnode vite\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\n",
    )
    .unwrap();
    assert_eq!(answer.processes.len(), 1, "the row is read");
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            for page in view.system_monitor.pages.values_mut() {
                page.data
                    .apply(crate::system_monitor::feed::Update::Processes(
                        answer.clone(),
                    ));
            }
            cx.notify();
        })
    });
    draw(cx);
}

#[gpui::test]
fn a_wide_tab_is_one_grid_with_the_processes_on_the_right(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (view, cx) = open(cx, 1700., 1000.);
    let bounds = |cx: &mut VisualTestContext, part: &'static str| {
        cx.debug_bounds(part)
            .unwrap_or_else(|| panic!("{part} is drawn"))
    };
    for part in [
        "system-monitor-section-memory",
        "system-monitor-section-gpu",
        "system-monitor-section-disks",
        "system-monitor-section-network",
        "system-monitor-section-sensors",
        "system-monitor-section-battery",
        "system-monitor-split-cpu",
        "system-monitor-split-network",
        "system-monitor-cores",
        "system-monitor-list-ports",
    ] {
        bounds(cx, part);
    }
    let tab = bounds(cx, "system-monitor-tab");
    let cpu = bounds(cx, "system-monitor-section-cpu");
    let gpu = bounds(cx, "system-monitor-section-gpu");
    let memory = bounds(cx, "system-monitor-section-memory");
    let disks = bounds(cx, "system-monitor-section-disks");
    let power = bounds(cx, "system-monitor-section-power");
    let list = bounds(cx, "system-monitor-processes");
    // GPU lives inside the merged CPU/GPU panel.
    assert!(
        gpu.top() >= cpu.top() && gpu.bottom() <= cpu.bottom() + px(1.),
        "{gpu:?} inside {cpu:?}"
    );
    // CPU over the middle band over the bottom band; disks beside memory.
    assert!(cpu.bottom() <= memory.top(), "{cpu:?} over {memory:?}");
    assert!(memory.bottom() <= power.top(), "{memory:?} over {power:?}");
    assert!(
        memory.right() <= disks.left(),
        "{memory:?} beside {disks:?}"
    );
    // The list on the right, from the CPU's top to the bottom band's foot.
    assert!(cpu.right() <= list.left(), "{cpu:?} left of {list:?}");
    assert!(list.top() <= memory.top() && list.bottom() >= memory.bottom());
    // All of it on screen: nothing to scroll to.
    assert!(power.bottom() <= tab.bottom(), "{power:?} inside {tab:?}");
    // The other lists are a click on the title line away.
    click(cx, "system-monitor-list-ports");
    assert!(cx.debug_bounds("system-monitor-ports").is_some());
    assert!(cx.debug_bounds("system-monitor-processes").is_none());
    click(cx, "system-monitor-list-processes");
    // Once processes come, a click on Memory sorts them by it.
    processes(&view, cx);
    click(cx, "system-monitor-sort-mem");
    let sort = view.read_with(cx, |view, _| {
        view.system_monitor.pages.values().next().unwrap().sort
    });
    assert_eq!(sort, bedside_client::SortKey::Mem);
}

#[gpui::test]
fn a_span_shows_as_picked_while_its_history_is_read(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (view, cx) = open(cx, 1700., 1000.);
    click(cx, "system-monitor-span-day");
    let span = view.read_with(cx, |view, _| {
        view.system_monitor.pages.values().next().unwrap().span
    });
    assert_eq!(span, Span::Day);
    assert!(
        cx.debug_bounds("system-monitor-section-cpu").is_none(),
        "reading its history"
    );
    assert!(
        cx.debug_bounds("system-monitor-list-processes").is_some(),
        "the list stays"
    );
    // Live sensors stay visible while an uncached span's history loads.
    let entries: std::sync::Arc<[crate::system_monitor::sensors::Entry]> =
        crate::system_monitor::sensors::parse(include_bytes!("fixtures/sensors-mac.txt")).into();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            for page in view.system_monitor.pages.values_mut() {
                page.data
                    .apply(crate::system_monitor::feed::Update::Sensors(
                        entries.clone(),
                    ));
            }
            cx.notify();
        })
    });
    draw(cx);
    assert!(
        cx.debug_bounds("system-monitor-section-sensors").is_some(),
        "live sensors stay visible while history loads"
    );
    click(cx, "system-monitor-span-live");
    assert!(cx.debug_bounds("system-monitor-section-cpu").is_some());
}

#[gpui::test]
fn a_narrow_tab_folds_the_lower_panels_to_one_line(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (view, cx) = open(cx, 640., 1000.);
    let width = view.read_with(cx, |view, _| {
        let page = view.system_monitor.pages.values().next().unwrap();
        page.size.get().map(|size| f32::from(size.width))
    });
    assert!(
        width.is_some_and(|width| width < crate::system_monitor::layout::PAIRS_WIDTH),
        "a narrow tab: {width:?}"
    );
    for (section, folded) in [
        ("system-monitor-section-cpu", "system-monitor-folded-cpu"),
        (
            "system-monitor-section-memory",
            "system-monitor-folded-memory",
        ),
        (
            "system-monitor-section-network",
            "system-monitor-folded-network",
        ),
    ] {
        assert!(cx.debug_bounds(section).is_some(), "{section}");
        assert!(cx.debug_bounds(folded).is_none(), "{folded}");
    }
    for folded in [
        "system-monitor-folded-disks",
        "system-monitor-folded-power",
        "system-monitor-folded-sensors",
    ] {
        assert!(cx.debug_bounds(folded).is_some(), "{folded}");
    }
    let memory = cx.debug_bounds("system-monitor-section-memory").unwrap();
    let sensors = cx.debug_bounds("system-monitor-section-sensors").unwrap();
    assert!(sensors.size.height < memory.size.height / 2., "one line");
    // The list keeps the sort columns, without pid and user.
    processes(&view, cx);
    assert!(cx.debug_bounds("system-monitor-sort-mem").is_some());
}

/// A list longer than its panel scrolls under its column heads: the wheel
/// over it brings the last row into view.
#[gpui::test]
fn a_long_list_scrolls_to_its_last_row(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (view, cx) = open(cx, 1700., 1000.);
    let mut text = String::from("t=5\ncomplete=1\nunreadable=0\n\n");
    for port in 0..200 {
        text.push_str(&format!(
            "tcp\t0.0.0.0\t{}\t42\t7\t501\tnode\tnode vite\n",
            3000 + port
        ));
    }
    let answer = bedside_client::proto::listening::parse(text.as_bytes()).unwrap();
    assert_eq!(answer.listeners.len(), 200);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            for page in view.system_monitor.pages.values_mut() {
                page.data
                    .apply(crate::system_monitor::feed::Update::Listening(
                        answer.clone(),
                    ));
            }
            cx.notify();
        })
    });
    click(cx, "system-monitor-list-ports");
    let rows = cx.debug_bounds("system-monitor-rows").unwrap();
    let last = cx.debug_bounds("system-monitor-last-row").unwrap();
    assert!(
        last.top() > rows.bottom(),
        "below the fold at first: {last:?}"
    );
    cx.simulate_event(ScrollEvent {
        position: rows.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
        ..Default::default()
    });
    draw(cx);
    let rows = cx.debug_bounds("system-monitor-rows").unwrap();
    let last = cx.debug_bounds("system-monitor-last-row").unwrap();
    assert!(
        last.top() >= rows.top() && last.bottom() <= rows.bottom() + px(1.),
        "{last:?} in view in {rows:?}"
    );
    // The column heads stay above the rows.
    let ports = cx.debug_bounds("system-monitor-ports").unwrap();
    assert!(ports.top() < rows.top(), "{ports:?} over {rows:?}");
}

/// The Sensors panel lays a Mac's 304 readings out in its room, as
/// bedside's sensors box does, inside the panel.
#[gpui::test]
fn the_sensors_panel_shows_every_group_in_its_room(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (view, cx) = open(cx, 1700., 1000.);
    let entries: std::sync::Arc<[crate::system_monitor::sensors::Entry]> =
        crate::system_monitor::sensors::parse(include_bytes!("fixtures/sensors-mac.txt")).into();
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            for page in view.system_monitor.pages.values_mut() {
                page.data
                    .apply(crate::system_monitor::feed::Update::Sensors(
                        entries.clone(),
                    ));
            }
            cx.notify();
        })
    });
    // The panel measures its room as it paints, then lays out for it.
    draw(cx);
    draw(cx);
    let panel = cx.debug_bounds("system-monitor-section-sensors").unwrap();
    let body = cx.debug_bounds("system-monitor-sensors").unwrap();
    assert!(
        body.top() >= panel.top() && body.bottom() <= panel.bottom() + px(1.),
        "{body:?} inside {panel:?}"
    );
    let room = view.read_with(cx, |view, _| {
        view.system_monitor
            .pages
            .values()
            .next()
            .unwrap()
            .sensors_room
            .get()
    });
    assert!(room.is_some(), "measured");
}

/// The pointer over a graph shows the time and readings under it.
#[gpui::test]
fn the_pointer_over_a_graph_reads_it_out(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (_view, cx) = open(cx, 1700., 1000.);
    assert!(cx.debug_bounds("system-monitor-readout").is_none());
    let graph = cx.debug_bounds("system-monitor-graph-cpu").unwrap();
    cx.simulate_mouse_move(graph.center(), None, gpui::Modifiers::default());
    draw(cx);
    let readout = cx
        .debug_bounds("system-monitor-readout")
        .expect("a readout under the pointer");
    assert!(
        readout.left() >= graph.left() && readout.right() <= graph.right() + px(1.),
        "{readout:?} inside {graph:?}"
    );
    // Off the graph, it goes.
    cx.simulate_mouse_move(
        point(graph.left() - px(40.), graph.top()),
        None,
        gpui::Modifiers::default(),
    );
    draw(cx);
    assert!(cx.debug_bounds("system-monitor-readout").is_none());
}

/// A host without a GPU renders the CPU chart single-sided (no mirrored split
/// divider), while still rendering Memory, Power and mirrored Network.
#[gpui::test]
fn cpu_chart_falls_back_to_single_sided_without_gpu(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (client, mut daemon) = bedside_client::testing::FakeDaemon::pair().unwrap();
    let series: &[(&str, u32)] = &[
        ("cpu", 10),
        ("mem.total", 1),
        ("mem.used", 1),
        ("mem.cache", 1),
        ("n.eth0.rx", 1),
        ("n.eth0.tx", 1),
        ("p.sys", 10),
        ("p.pkg", 10),
    ];
    daemon.directory(series).unwrap();
    daemon
        .sample(
            5_000,
            &[
                Some(35.),
                Some(16_384.),
                Some(8_192.),
                Some(4_096.),
                Some(512.),
                Some(128.),
                Some(60.),
                Some(25.),
            ],
        )
        .unwrap();
    let mut live = client.subscribe().unwrap();
    let sample = live
        .latest_or_wait(Some(std::time::Duration::from_secs(5)))
        .unwrap()
        .to_owned();
    let no_gpu_glance = std::sync::Arc::new(crate::system_load::Glance {
        info: std::sync::Arc::new(bedside_client::Info::parse(
            b"proto=4\nhost=headless\nversion=0.4.0\nos=linux\ncpu=Xeon\ncores=4\nboot=1000\n",
        )),
        sample,
        recent: [20., 35.].into(),
    });
    let (view, cx) = open(cx, 1700., 1000.);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.system_load.record_glance(
                crate::usage::Host::Local,
                super::page::sample(),
                no_gpu_glance.clone(),
            );
            view.poll_system_monitor(cx);
        })
    });
    draw(cx);
    assert!(cx.debug_bounds("system-monitor-graph-cpu").is_some());
    assert!(
        cx.debug_bounds("system-monitor-split-cpu").is_none(),
        "no GPU means full-height single-sided CPU graph"
    );
    assert!(cx.debug_bounds("system-monitor-section-gpu").is_none());
    // Network stays mirrored; Memory and Power stay stacked and hoverable.
    assert!(cx.debug_bounds("system-monitor-split-network").is_some());
    for graph_key in [
        "system-monitor-graph-memory",
        "system-monitor-graph-power",
        "system-monitor-graph-network",
    ] {
        let bounds = cx
            .debug_bounds(graph_key)
            .unwrap_or_else(|| panic!("{graph_key} is drawn"));
        cx.simulate_mouse_move(bounds.center(), None, gpui::Modifiers::default());
        draw(cx);
        assert!(
            cx.debug_bounds("system-monitor-readout").is_some(),
            "hover readout works on {graph_key}"
        );
    }
    assert!(
        cx.debug_bounds("system-monitor-range-cpu").is_some(),
        "single-sided CPU displays 0% - 100% scale range"
    );
    assert!(
        cx.debug_bounds("system-monitor-range-memory").is_some(),
        "Memory displays 0% - 100% scale range"
    );
}

/// Merged CPU/GPU shows fixed 100% upper/lower scale labels, and macOS Power
/// keeps enough room to draw its stacked layer-cake graph visibly alongside
/// battery rows and sensor groups.
#[gpui::test]
fn cpu_gpu_scale_labels_and_macos_power_graph_render_cleanly(cx: &mut gpui::TestAppContext) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (client, mut daemon) = bedside_client::testing::FakeDaemon::pair().unwrap();
    let series: &[(&str, u32)] = &[
        ("cpu", 10),
        ("m0.u", 1),
        ("m0.mem", 1),
        ("m0.memt", 1),
        ("m0.t", 1),
        ("mem.total", 1),
        ("mem.used", 1),
        ("mem.app", 1),
        ("mem.wired", 1),
        ("mem.comp", 1),
        ("mem.cache", 1),
        ("n.en0.rx", 1),
        ("n.en0.tx", 1),
        ("p.sys", 10),
        ("p.cpu", 10),
        ("p.gpu", 10),
        ("p.ane", 10),
        ("p.dram", 10),
        ("p.display", 10),
        ("p.in", 10),
        ("batt", 1),
        ("ac", 1),
        ("batt.min", 1),
        ("batt.w", 10),
        ("t.cpu", 1),
    ];
    daemon.directory(series).unwrap();
    daemon
        .sample(
            5_000,
            &[
                Some(12.),
                Some(8.),
                Some(2_048.),
                Some(16_384.),
                Some(48.),
                Some(32_768.),
                Some(6_554.),
                Some(4_915.),
                Some(1_639.),
                Some(0.),
                Some(1_638.),
                Some(120.),
                Some(20.),
                Some(40.),
                Some(16.),
                Some(1.),
                Some(0.),
                Some(2.),
                Some(5.),
                Some(65.),
                Some(100.),
                Some(1.),
                Some(0.),
                Some(0.),
                Some(52.),
            ],
        )
        .unwrap();
    let mut live = client.subscribe().unwrap();
    let sample = live
        .latest_or_wait(Some(std::time::Duration::from_secs(5)))
        .unwrap()
        .to_owned();
    let mac_glance = std::sync::Arc::new(crate::system_load::Glance {
        info: std::sync::Arc::new(bedside_client::Info::parse(
            b"proto=4\nhost=macbook\nversion=0.4.0\nos=macos\ncpu=Apple M1 Pro\ncores=10\nboot=1000\ngpu.m0=Apple M1 Pro GPU\ngpu_series.m0=apple,m0.u,m0.mem,m0.memt,p.gpu,m0.t\n",
        )),
        sample,
        recent: [10., 12.].into(),
    });
    let (view, cx) = open(cx, 1280., 800.);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.system_load.record_glance(
                crate::usage::Host::Local,
                super::page::sample(),
                mac_glance.clone(),
            );
            view.poll_system_monitor(cx);
        })
    });
    draw(cx);
    assert!(cx.debug_bounds("system-monitor-scale-upper-cpu").is_some());
    assert!(cx.debug_bounds("system-monitor-scale-lower-cpu").is_some());
    assert!(cx.debug_bounds("system-monitor-range-memory").is_some());
    let power_graph = cx
        .debug_bounds("system-monitor-graph-power")
        .expect("macOS power graph is drawn");
    assert!(
        f32::from(power_graph.size.height) >= 48.,
        "power graph has enough height to render stacked layers: {power_graph:?}"
    );
    cx.simulate_mouse_move(power_graph.center(), None, gpui::Modifiers::default());
    draw(cx);
    assert!(cx.debug_bounds("system-monitor-readout").is_some());
}

/// Real Linux readings where raw `mem.used + mem.cache` exceeds 100% still
/// shape into disjoint bands under 100% (leaving `mem.free` empty at top) and
/// paint the Memory graph, 0% - 100% scale badge, and hover readout cleanly.
#[gpui::test]
fn linux_memory_graph_caps_overlapping_cache_and_leaves_free_headroom(
    cx: &mut gpui::TestAppContext,
) {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let (client, mut daemon) = bedside_client::testing::FakeDaemon::pair().unwrap();
    let series: &[(&str, u32)] = &[
        ("cpu", 10),
        ("mem.total", 1),
        ("mem.used", 1),
        ("mem.app", 1),
        ("mem.wired", 1),
        ("zram.mem", 1),
        ("mem.cache", 1),
        ("mem.free", 1),
        ("mem.avail", 1),
    ];
    daemon.directory(series).unwrap();
    // Exact lin-big-omarchy reading where raw used+cache = 65,140 / 64,233 = 101.4%.
    daemon
        .sample(
            6_000,
            &[
                Some(42.),
                Some(64_233.),
                Some(20_988.),
                Some(19_293.),
                Some(804.),
                Some(890.),
                Some(44_153.),
                Some(2_784.),
                Some(43_245.),
            ],
        )
        .unwrap();
    let mut live = client.subscribe().unwrap();
    let sample = live
        .latest_or_wait(Some(std::time::Duration::from_secs(5)))
        .unwrap()
        .to_owned();
    let linux_glance = std::sync::Arc::new(crate::system_load::Glance {
        info: std::sync::Arc::new(bedside_client::Info::parse(
            b"proto=4\nhost=lin-big-omarchy\nversion=0.4.0\nos=linux\ncpu=Ryzen 5 5600X\ncores=12\nboot=1000\n",
        )),
        sample,
        recent: [40., 42.].into(),
    });
    let (view, cx) = open(cx, 1280., 800.);
    cx.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.system_load.record_glance(
                crate::usage::Host::Local,
                super::page::sample(),
                linux_glance.clone(),
            );
            view.poll_system_monitor(cx);
        })
    });
    draw(cx);
    let mem_graph = cx
        .debug_bounds("system-monitor-graph-memory")
        .expect("memory graph is drawn");
    assert!(
        cx.debug_bounds("system-monitor-range-memory").is_some(),
        "0% - 100% scale badge is drawn"
    );
    let (ceiling, band_sum) = view.read_with(cx, |view, _| {
        let page = view.system_monitor.pages.values().next().unwrap();
        let mem = &page
            .data
            .charts
            .section(crate::system_monitor::catalog::Kind::Memory)
            .unwrap()
            .charts[0];
        let sum: f32 = mem.lines.iter().filter_map(|line| line.latest).sum();
        (mem.ceiling, sum)
    });
    assert_eq!(ceiling, 100.);
    assert!(
        (band_sum - 95.67).abs() < 0.1,
        "stacked bands sum to 100% - free (95.67%), not 101.4%: {band_sum:.2}%"
    );
    cx.simulate_mouse_move(mem_graph.center(), None, gpui::Modifiers::default());
    draw(cx);
    assert!(cx.debug_bounds("system-monitor-readout").is_some());
}
