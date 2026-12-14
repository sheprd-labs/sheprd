//! A page's data: live samples shaped into graphs, a stored span's
//! history, the energy a span used, and the reader's answers.
use super::*;
use crate::system_monitor::{
    catalog::{Catalog, Form, Kind, Label, Title},
    charts::{self, Charts},
    columns::Columns,
    data::Data,
    feed::{Part, Update},
    span::{LIVE_POINTS, Span},
};
use bedside_client::{RFrame, proto::QueryResult};

/// A stored span's answer: `cpu` and `p.sys` at `values`, one fully-measured
/// 1-hour bucket each (`n = 3600` at 1 sample/sec).
fn frame(cpu: &[i64], watts: &[i64]) -> Columns {
    let mut result = QueryResult::new(&["cpu", "p.sys"], 0, 3_600 * cpu.len() as i64, 3_600, "1m");
    for (series, values) in result.series.iter_mut().zip([cpu, watts]) {
        series.scale = 1;
        for (agg, value) in series.aggs.iter_mut().zip(values) {
            agg.n = 3_600;
            agg.min = *value;
            agg.max = *value;
            agg.sum = (*value as f64) * 3_600.;
        }
    }
    Columns::from_frame(&RFrame::from_result(&result))
}

#[test]
fn live_samples_grow_the_graphs_and_keep_the_newest() {
    let mut data = Data::default();
    let first = glance(2_000, 10.);
    assert!(data.observe(&first));
    assert!(!data.observe(&first), "the same glance changes nothing");
    assert!(data.observe(&later(&first, 2_001, 30.)));
    data.shape(Span::Live);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(cpu.title, Title::Cpu);
    assert_eq!(&*cpu.lines[0].values, &[Some(10.), Some(30.)]);
    assert_eq!(cpu.lines[0].latest, Some(30.));
    assert_eq!(cpu.lines[0].mean, Some(20.));
    // Memory is drawn as a share of the total.
    let memory = &data.charts.section(Kind::Memory).unwrap().charts[0];
    assert_eq!(memory.lines[0].latest, Some(50.));
    assert_eq!(memory.ceiling, 100.);
    // An older sample is not a newer point.
    assert!(data.observe(&later(&first, 1_999, 99.)));
    data.shape(Span::Live);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(cpu.lines[0].values.len(), 2);
}

#[test]
fn the_live_graphs_keep_five_minutes() {
    let (client, mut daemon) = FakeDaemon::pair().unwrap();
    daemon.directory(&[("cpu", 10)]).unwrap();
    let extra = 50;
    // From a thread of its own: the samples outgrow a socket's buffer.
    let sender = std::thread::spawn(move || {
        for second in 0..(LIVE_POINTS + extra) as i64 {
            daemon.sample(5_000 + second, &[Some(1.)]).unwrap();
        }
        daemon
    });
    let mut live = client.subscribe().unwrap();
    let series: Vec<Arc<str>> = vec!["cpu".into()];
    let mut columns = Columns::default();
    for _ in 0..LIVE_POINTS + extra {
        let sample = live.next().unwrap().to_owned();
        assert!(columns.push(&sample, &series));
        assert!(!columns.push(&sample, &series), "a sample is one point");
    }
    assert_eq!(columns.len(), LIVE_POINTS);
    assert_eq!(columns.oldest(), Some(5_000 + extra as i64));
    assert_eq!(columns.column("cpu").unwrap().len(), LIVE_POINTS);
    drop(sender.join().unwrap());
}

#[test]
fn a_stored_span_shapes_from_its_history_and_says_its_energy() {
    let mut data = Data::default();
    data.observe(&glance(2_000, 10.));
    assert!(!data.has(Span::Day));
    assert!(data.apply(Update::History(
        Span::Day,
        frame(&[10, 50, 30], &[100, 200, 300])
    )));
    assert!(data.has(Span::Day));
    data.shape(Span::Day);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(cpu.lines.len(), 1, "no busiest-core series");
    assert_eq!(&*cpu.lines[0].values, &[Some(10.), Some(50.), Some(30.)]);
    // A series the answer lacks draws nothing, rather than failing.
    let load = &data.charts.section(Kind::Cpu).unwrap().charts[1];
    assert_eq!(load.lines[0].latest, None);
    // 100W + 200W + 300W across three 1-hour buckets = 600 Wh, full coverage.
    let energy = data.charts.energy(data.catalog().unwrap()).unwrap();
    assert!((energy.watt_hours - 600.).abs() < 0.01, "{energy:?}");
    assert_eq!(energy.measured, 3 * 3_600);
    assert_eq!(energy.span, 3 * 3_600);
    assert!(!energy.partial());
    // Going live again shows the live points.
    data.shape(Span::Live);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(&*cpu.lines[0].values, &[Some(10.)]);
}

#[test]
fn a_failed_answer_shows_until_the_next_one_comes() {
    let mut data = Data::default();
    let error = crate::system_load::Error::Bedside(bedside_client::ConnError::Closed).into();
    assert!(data.apply(Update::Failed(Part::Processes, error)));
    assert!(data.errors.contains_key(&Part::Processes));
    assert!(data.apply(Update::Listening(Default::default())));
    assert!(
        data.errors.contains_key(&Part::Processes),
        "only its own answer clears it"
    );
    assert!(data.apply(Update::Unlinked));
    assert!(
        !data.apply(Update::Unlinked),
        "still unlinked changes nothing"
    );
    assert!(data.unlinked);
    assert!(data.apply(Update::Sensors(Arc::from([]))));
    assert!(!data.unlinked);
}

fn frame_multi(series: &[(&str, &[i64])]) -> Columns {
    let names: Vec<&str> = series.iter().map(|(name, _)| *name).collect();
    let count = series.first().map_or(0, |(_, values)| values.len());
    let mut result = QueryResult::new(&names, 0, 60 * count as i64, 60, "1m");
    for (out, (_, values)) in result.series.iter_mut().zip(series) {
        out.scale = 1;
        for (agg, value) in out.aggs.iter_mut().zip(*values) {
            agg.add_raw(*value);
        }
    }
    Columns::from_frame(&RFrame::from_result(&result))
}

#[test]
fn cpu_and_gpu_merge_into_mirrored_chart_with_fallback_without_gpu() {
    let info_single = Info::parse(
        b"proto=4\nos=macos\ngpu.m0=Apple M1 Pro GPU\ngpu_series.m0=apple,m0.u,m0.mem,m0.memt,p.gpu,m0.t\n",
    );
    let cols = frame_multi(&[
        ("cpu", &[20, 40]),
        ("m0.u", &[10, 70]),
        ("m0.mem", &[2_048, 4_096]),
        ("m0.memt", &[16_384, 16_384]),
        ("m0.t", &[50, 55]),
        ("p.gpu", &[5, 15]),
    ]);
    let catalog = Catalog::of(
        &info_single,
        ["cpu", "m0.u", "m0.mem", "m0.memt", "m0.t", "p.gpu"],
    );
    let shaped = Charts::shape(&catalog, &cols);
    let cpu = &shaped.section(Kind::Cpu).unwrap().charts[0];
    let merged = charts::merge_cpu_gpu(cpu, shaped.section(Kind::Gpu)).unwrap();
    assert_eq!(merged.form, Form::Mirrored);
    assert_eq!(merged.ceiling, 100.);
    assert_eq!(merged.lines.len(), 2);
    assert_eq!(merged.lines[0].label, Label::Total);
    assert_eq!(
        merged.lines[1].label,
        Label::Named("Apple M1 Pro GPU".into())
    );
    assert_eq!(&*merged.lines[0].values, &[Some(20.), Some(40.)]);
    assert_eq!(&*merged.lines[1].values, &[Some(10.), Some(70.)]);
    assert_eq!(merged.extras.len(), 3, "VRAM, temperature and power extras");

    // Multi-GPU takes the point-wise maximum busy percent across cards.
    let info_multi = Info::parse(
        b"proto=4\nos=linux\ngpu.g0=RTX 4090\ngpu_series.g0=nvidia,g0.u,,,,\ngpu.g1=RTX 4090\ngpu_series.g1=nvidia,g1.u,,,,\n",
    );
    let cols_multi = frame_multi(&[("cpu", &[30, 50]), ("g0.u", &[80, 20]), ("g1.u", &[10, 90])]);
    let catalog_multi = Catalog::of(&info_multi, ["cpu", "g0.u", "g1.u"]);
    let shaped_multi = Charts::shape(&catalog_multi, &cols_multi);
    let merged_multi = charts::merge_cpu_gpu(
        &shaped_multi.section(Kind::Cpu).unwrap().charts[0],
        shaped_multi.section(Kind::Gpu),
    )
    .unwrap();
    assert_eq!(merged_multi.form, Form::Mirrored);
    assert_eq!(merged_multi.lines[1].label, Label::Gpu);
    assert_eq!(&*merged_multi.lines[1].values, &[Some(80.), Some(90.)]);

    // Host with no GPU falls back to None (single-sided CPU chart).
    assert!(charts::merge_cpu_gpu(cpu, None).is_none());
}

#[test]
fn stacked_power_computes_other_remainder_and_stacked_ceiling() {
    let mac = Info::parse(b"proto=4\nos=macos\n");
    let catalog = Catalog::of(
        &mac,
        [
            "p.sys",
            "p.cpu",
            "p.gpu",
            "p.ane",
            "p.dram",
            "p.display",
            "p.in",
        ],
    );
    let cols = frame_multi(&[
        ("p.sys", &[30, 50]),
        ("p.cpu", &[10, 20]),
        ("p.gpu", &[8, 12]),
        ("p.ane", &[0, 2]),
        ("p.dram", &[2, 3]),
        ("p.display", &[3, 3]),
        ("p.in", &[65, 65]),
    ]);
    let shaped = Charts::shape(&catalog, &cols);
    let power = &shaped.section(Kind::Power).unwrap().charts[0];
    assert_eq!(power.form, Form::Stacked);
    let labels: Vec<&Label> = power.lines.iter().map(|line| &line.label).collect();
    assert_eq!(
        labels,
        [
            &Label::PowerCpu,
            &Label::PowerGpu,
            &Label::PowerAne,
            &Label::PowerDram,
            &Label::PowerDisplay,
            &Label::PowerOther
        ]
    );
    // Remainder: 30 - (10+8+0+2+3) = 7, 50 - (20+12+2+3+3) = 10.
    assert_eq!(&*power.lines[5].values, &[Some(7.), Some(10.)]);
    assert_eq!(power.total.as_ref().unwrap().latest, Some(50.));
    assert!(power.ceiling >= 50., "ceiling covers whole system power");

    // Linux uncapped power (p.pkg + g0.pw): ceiling covers the stacked sum, not just max single part.
    let linux = Info::parse(
        b"proto=4\nos=linux\ngpu.g0=RTX 3090\ngpu_series.g0=nvidia,g0.u,g0.mem,g0.memt,g0.pw,g0.t\n",
    );
    let catalog = Catalog::of(&linux, ["p.pkg", "g0.pw"]);
    let cols = frame_multi(&[("p.pkg", &[80, 90]), ("g0.pw", &[220, 210])]);
    let shaped = Charts::shape(&catalog, &cols);
    let power = &shaped.section(Kind::Power).unwrap().charts[0];
    assert_eq!(power.form, Form::Stacked);
    assert_eq!(power.total.as_ref().unwrap().latest, Some(300.));
    assert!(power.ceiling >= 300., "ceiling {} >= 300", power.ceiling);
}

#[test]
fn cpu_gpu_and_memory_keep_fixed_100_ceiling_while_network_and_power_autoscale() {
    let info = Info::parse(
        b"proto=4\nos=macos\ngpu.m0=Apple M1 Pro GPU\ngpu_series.m0=apple,m0.u,m0.mem,m0.memt,p.gpu,m0.t\n",
    );
    let catalog = Catalog::of(
        &info,
        [
            "cpu",
            "m0.u",
            "mem.total",
            "mem.used",
            "mem.app",
            "mem.wired",
            "mem.comp",
            "mem.cache",
            "n.en0.rx",
            "n.en0.tx",
            "p.sys",
            "p.cpu",
            "p.gpu",
            "p.ane",
            "p.dram",
            "p.display",
        ],
    );
    // Low utilization across CPU (5-12%), GPU (3-8%), Memory (25% total across bands),
    // Network (10-18 KiB/s), and Power (12-16 W).
    let cols = frame_multi(&[
        ("cpu", &[5, 12]),
        ("m0.u", &[3, 8]),
        ("mem.total", &[32_768, 32_768]),
        ("mem.used", &[6_554, 6_554]),
        ("mem.app", &[4_915, 4_915]),
        ("mem.wired", &[1_639, 1_639]),
        ("mem.comp", &[0, 0]),
        ("mem.cache", &[1_638, 1_638]),
        ("n.en0.rx", &[10, 18]),
        ("n.en0.tx", &[4, 7]),
        ("p.sys", &[12, 16]),
        ("p.cpu", &[4, 6]),
        ("p.gpu", &[1, 1]),
        ("p.ane", &[0, 0]),
        ("p.dram", &[1, 2]),
        ("p.display", &[2, 3]),
    ]);
    let shaped = Charts::shape(&catalog, &cols);
    let cpu = &shaped.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(cpu.ceiling, 100., "single-sided CPU stays fixed 0-100%");
    let merged = charts::merge_cpu_gpu(cpu, shaped.section(Kind::Gpu)).unwrap();
    assert_eq!(merged.ceiling, 100., "merged CPU/GPU stays fixed 0-100%");
    let gpu_only = &shaped.section(Kind::Gpu).unwrap().charts[0];
    assert_eq!(gpu_only.ceiling, 100., "GPU stays fixed 0-100%");

    let memory = &shaped.section(Kind::Memory).unwrap().charts[0];
    assert_eq!(memory.form, Form::Stacked);
    assert_eq!(memory.ceiling, 100., "Memory stays fixed 0-100% of RAM");
    let mem_sum: f32 = memory.lines.iter().filter_map(|line| line.latest).sum();
    assert!((mem_sum - 25.).abs() < 0.1, "25% RAM used, got {mem_sum}");

    // Network and Power keep relative max auto-scaling.
    let network = &shaped.section(Kind::Network).unwrap().charts[0];
    assert_eq!(network.form, Form::Mirrored);
    assert!(
        network.ceiling > 18. && network.ceiling < 30.,
        "network autoscales near peak 18 KiB/s: {}",
        network.ceiling
    );
    let power = &shaped.section(Kind::Power).unwrap().charts[0];
    assert_eq!(power.form, Form::Stacked);
    assert!(
        power.ceiling > 16. && power.ceiling < 30.,
        "power autoscales near peak 16 W: {}",
        power.ceiling
    );
    assert_eq!(power.lines.len(), 6, "5 rails + Other");
}

#[test]
fn memory_caps_linux_cache_by_mem_free_and_keeps_macos_disjoint_under_100() {
    // Real live readings from lin-big-omarchy (64,233 MiB Linux host):
    // sample 0: raw app+wired+zram+cache = 65,140 MiB (101.4% > 100%) while mem.free = 2,784 MiB (4.33%)
    // sample 1: raw app+wired+zram+cache = 57,027 MiB (88.8%) while mem.free = 10,844 MiB (16.88%)
    // sample 2: screenshot-like 28% + 1% + 1% + 73% raw cache = 103% with 2% free
    let linux = Info::parse(b"proto=4\nos=linux\n");
    let catalog = Catalog::of(
        &linux,
        [
            "mem.total",
            "mem.used",
            "mem.app",
            "mem.wired",
            "zram.mem",
            "mem.cache",
            "mem.free",
        ],
    );
    let cols = frame_multi(&[
        ("mem.total", &[64_233, 64_233, 64_233]),
        ("mem.used", &[20_988, 10_973, 19_270]),
        ("mem.app", &[19_293, 9_349, 17_985]),
        ("mem.wired", &[804, 734, 642]),
        ("zram.mem", &[890, 890, 642]),
        ("mem.cache", &[44_153, 46_054, 46_890]),
        ("mem.free", &[2_784, 10_844, 1_285]),
    ]);
    let shaped = Charts::shape(&catalog, &cols);
    let mem = &shaped.section(Kind::Memory).unwrap().charts[0];
    assert_eq!(mem.form, Form::Stacked);
    assert_eq!(mem.ceiling, 100.);

    // Every sample matches bedside's `mem_parts`: cache = min(raw_cache, 100 - used - free),
    // so bands sum to `100 - free` (never > 100%, leaving true free RAM empty at the top).
    let expected_free = [
        2_784. / 64_233. * 100.,
        10_844. / 64_233. * 100.,
        1_285. / 64_233. * 100.,
    ];
    for (idx, free_pct) in expected_free.iter().enumerate() {
        let sum: f32 = mem
            .lines
            .iter()
            .map(|line| line.values[idx].expect("value present"))
            .sum();
        assert!(sum <= 100., "sample {idx} summed to {sum}% > 100%");
        assert!(
            ((100. - sum) - free_pct).abs() < 0.05,
            "sample {idx}: empty headroom {:.2}% should match mem.free {:.2}% (sum={sum:.2}%)",
            100. - sum,
            free_pct
        );
    }
    // Latest Cache reading (legend) is also capped (~68%, not 73%).
    let cache = mem
        .lines
        .iter()
        .find(|line| line.label == Label::Cache)
        .unwrap();
    assert!(
        cache.latest.unwrap() < 69.,
        "capped cache should be ~68%, got {:?}",
        cache.latest
    );

    // Real live readings from MacBookPro (32,768 MiB macOS host):
    // app+wired+comp+cache already fits beneath `total - free`, so Cache is untouched.
    let mac = Info::parse(b"proto=4\nos=macos\n");
    let mac_catalog = Catalog::of(
        &mac,
        [
            "mem.total",
            "mem.used",
            "mem.app",
            "mem.wired",
            "mem.comp",
            "mem.cache",
            "mem.free",
        ],
    );
    let mac_cols = frame_multi(&[
        ("mem.total", &[32_768, 32_768]),
        ("mem.used", &[21_976, 26_511]),
        ("mem.app", &[11_852, 18_992]),
        ("mem.wired", &[3_594, 3_614]),
        ("mem.comp", &[6_530, 3_904]),
        ("mem.cache", &[7_624, 5_033]),
        ("mem.free", &[2_697, 536]),
    ]);
    let mac_shaped = Charts::shape(&mac_catalog, &mac_cols);
    let mac_mem = &mac_shaped.section(Kind::Memory).unwrap().charts[0];
    assert_eq!(mac_mem.ceiling, 100.);
    let mac_cache = mac_mem
        .lines
        .iter()
        .find(|line| line.label == Label::Cache)
        .unwrap();
    assert!(
        (mac_cache.values[0].unwrap() - (7_624. / 32_768. * 100.)).abs() < 0.05,
        "macOS cache untouched when disjoint: {:?}",
        mac_cache.values[0]
    );
    let mac_sum_0: f32 = mac_mem
        .lines
        .iter()
        .map(|line| line.values[0].unwrap())
        .sum();
    assert!(
        (mac_sum_0 - 90.33).abs() < 0.1,
        "macOS leaves ~9.7% free at top, got sum {mac_sum_0:.2}%"
    );

    // Older daemon without `mem.free`: cache still caps at `100 - used` so bands never exceed 100%.
    let no_free_catalog = Catalog::of(
        &linux,
        [
            "mem.total",
            "mem.used",
            "mem.app",
            "mem.wired",
            "zram.mem",
            "mem.cache",
        ],
    );
    let no_free_shaped = Charts::shape(&no_free_catalog, &cols);
    let no_free_mem = &no_free_shaped.section(Kind::Memory).unwrap().charts[0];
    for idx in 0..3 {
        let sum: f32 = no_free_mem
            .lines
            .iter()
            .map(|line| line.values[idx].unwrap())
            .sum();
        assert!(
            sum <= 100.01,
            "without mem.free, sample {idx} still caps at 100%, got {sum}"
        );
    }
}

#[test]
fn energy_integrates_only_known_buckets_and_marks_partial_coverage() {
    let info = Info::parse(b"proto=4\nos=macos\n");
    let catalog = Catalog::of(&info, ["p.sys"]);
    // 24 one-hour buckets, only 1 full bucket (3600 1s samples) populated at 50 W -> 50 Wh measured over 1h of 24h.
    let mut result = QueryResult::new(&["p.sys"], 0, 24 * 3_600, 3_600, "1m");
    result.series[0].scale = 1;
    result.series[0].aggs[5].n = 3_600;
    result.series[0].aggs[5].min = 50;
    result.series[0].aggs[5].max = 50;
    result.series[0].aggs[5].sum = 50. * 3_600.;
    let cols = Columns::from_frame(&RFrame::from_result(&result));
    let charts = Charts::shape(&catalog, &cols);
    let energy = charts.energy(&catalog).unwrap();
    assert!((energy.watt_hours - 50.).abs() < 0.01, "{energy:?}");
    assert_eq!(energy.measured, 3_600);
    assert_eq!(energy.span, 24 * 3_600);
    assert!(energy.partial());
}

#[test]
fn energy_uses_bucket_sample_counts_so_sparse_buckets_never_inflate_totals() {
    let info = Info::parse(b"proto=4\nos=macos\n");
    let catalog = Catalog::of(&info, ["p.sys"]);
    // Week-view bucket of 5,040 s (84 min) with only 60 one-second samples at 60 W:
    // measured time is 60 s (1 Wh), NOT 5,040 s (84 Wh), and coverage is partial.
    let mut result = QueryResult::new(&["p.sys"], 0, 2 * 5_040, 5_040, "15m");
    result.series[0].scale = 1;
    for agg in &mut result.series[0].aggs {
        agg.n = 60;
        agg.min = 60;
        agg.max = 60;
        agg.sum = 60. * 60.;
    }
    let cols = Columns::from_frame_with_interval(
        &RFrame::from_result(&result),
        std::time::Duration::from_secs(1),
    );
    let charts = Charts::shape(&catalog, &cols);
    let energy = charts.energy(&catalog).unwrap();
    // 2 buckets * 60 s * 60 W / 3600 = 2.0 Wh, measured = 120 s out of 10,080 s.
    assert!((energy.watt_hours - 2.0).abs() < 0.01, "{energy:?}");
    assert_eq!(energy.measured, 120);
    assert_eq!(energy.span, 2 * 5_040);
    assert!(
        energy.partial(),
        "sparse buckets must report partial coverage"
    );

    // A 5-second daemon taking 720 samples in a 3,600 s bucket achieves full coverage.
    let mut five_sec = QueryResult::new(&["p.sys"], 0, 3_600, 3_600, "1m");
    five_sec.series[0].scale = 1;
    five_sec.series[0].aggs[0].n = 720;
    five_sec.series[0].aggs[0].min = 100;
    five_sec.series[0].aggs[0].max = 100;
    five_sec.series[0].aggs[0].sum = 100. * 720.;
    let cols_5s = Columns::from_frame_with_interval(
        &RFrame::from_result(&five_sec),
        std::time::Duration::from_secs(5),
    );
    let charts_5s = Charts::shape(&catalog, &cols_5s);
    let energy_5s = charts_5s.energy(&catalog).unwrap();
    assert!((energy_5s.watt_hours - 100.).abs() < 0.01, "{energy_5s:?}");
    assert_eq!(energy_5s.measured, 3_600);
    assert!(!energy_5s.partial());
}

#[test]
fn columns_from_frame_bounds_huge_nb() {
    let mut result = QueryResult::new(&["cpu"], 0, 120, 60, "1m");
    result.series[0].scale = 1;
    result.series[0].aggs[0].add_raw(42);
    let mut frame = RFrame::from_result(&result);
    frame.nb = u32::MAX;
    let cols = Columns::from_frame(&frame);
    assert_eq!(cols.len(), 2);
}

#[test]
fn discharging_battery_power_carries_signed_floor_below_zero() {
    let info = Info::parse(b"proto=4\nos=macos\n");
    let catalog = Catalog::of(&info, ["batt.w"]);
    let cols = frame_multi(&[("batt.w", &[-20, -10])]);
    let charts = Charts::shape(&catalog, &cols);
    let batt_power = &charts.section(Kind::Battery).unwrap().charts[0];
    assert_eq!(batt_power.title, Title::BatteryPower);
    assert!(
        batt_power.floor < -20.,
        "floor covers discharging watts: {}",
        batt_power.floor
    );
    assert_eq!(batt_power.ceiling, 0.);
}
