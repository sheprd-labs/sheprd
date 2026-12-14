//! Which graphs a host gets, from its info and the series it sends.
use super::*;
use crate::system_monitor::{
    catalog::{Catalog, Form, Kind, Label, Title},
    format::Unit,
};

fn names() -> impl Iterator<Item = &'static str> {
    SERIES.iter().map(|(name, _)| *name)
}

#[test]
fn every_section_the_box_reports_has_its_graphs_in_order() {
    let catalog = Catalog::of(&Info::parse(INFO.as_bytes()), names());
    let kinds: Vec<Kind> = catalog
        .sections
        .iter()
        .map(|section| section.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            Kind::Cpu,
            Kind::Memory,
            Kind::Gpu,
            Kind::Disks,
            Kind::Network,
            Kind::Sensors,
            Kind::Power,
            Kind::Battery
        ]
    );
    let cpu = catalog.section(Kind::Cpu).unwrap();
    let titles: Vec<&Title> = cpu.charts.iter().map(|chart| &chart.title).collect();
    assert_eq!(titles, [&Title::Cpu, &Title::Load, &Title::Cores]);
    assert_eq!(
        cpu.charts[0].lines.len(),
        1,
        "only total CPU, no busiest core"
    );
    assert_eq!(cpu.charts[0].lines[0].label, Label::Total);
    assert_eq!(cpu.charts[2].lines.len(), 4, "a graph per core");
    // Memory and Power are stacked layer cakes; Network is mirrored.
    assert_eq!(
        catalog.section(Kind::Memory).unwrap().charts[0].form,
        Form::Stacked
    );
    assert_eq!(
        catalog.section(Kind::Power).unwrap().charts[0].form,
        Form::Stacked
    );
    assert_eq!(
        catalog.section(Kind::Network).unwrap().charts[0].form,
        Form::Mirrored
    );
    // Video memory is a share of the card's; temperature and power only
    // in the legend.
    let gpu = &catalog.section(Kind::Gpu).unwrap().charts[0];
    assert_eq!(gpu.title, Title::Gpu("RTX 3090".into()));
    assert_eq!(gpu.lines[1].of.as_deref(), Some("g0.memt"));
    let extras: Vec<&Label> = gpu.extras.iter().map(|line| &line.label).collect();
    assert_eq!(extras, [&Label::Temperature, &Label::Power]);
    let sensors = catalog.section(Kind::Sensors).unwrap();
    assert_eq!(sensors.charts[0].unit, Unit::Celsius);
    assert_eq!(
        sensors.charts[1].lines[0].label,
        Label::Named("CPU fan".into())
    );
    assert_eq!(
        catalog.section(Kind::Disks).unwrap().charts[0].title,
        Title::Disk("nvme0n1".into())
    );
}

#[test]
fn a_host_reporting_little_has_only_those_sections() {
    let catalog = Catalog::of(
        &Info::parse(b"proto=3\nos=macos\n"),
        ["cpu", "mem.used", "mem.total", "n.en0.rx", "n.en0.tx"],
    );
    let kinds: Vec<Kind> = catalog
        .sections
        .iter()
        .map(|section| section.kind)
        .collect();
    assert_eq!(kinds, [Kind::Cpu, Kind::Memory, Kind::Network]);
    // A share whose whole is missing is not drawn.
    let memory = &catalog.section(Kind::Memory).unwrap().charts;
    assert_eq!(memory.len(), 1);
    assert_eq!(memory[0].lines.len(), 1);
}

#[test]
fn the_history_asks_for_each_series_once() {
    let catalog = Catalog::of(&Info::parse(INFO.as_bytes()), names());
    let series = catalog.series();
    let mut unique = series.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), series.len());
    for name in ["cpu", "mem.total", "g0.memt", "c.3", "fan.0", "batt.min"] {
        assert!(series.iter().any(|series| &**series == name), "{name}");
    }
    assert!(
        !series.iter().any(|series| &**series == "cpu.max"),
        "busiest core is not plotted"
    );
    assert!(
        !series.iter().any(|series| series.starts_with("fs.")),
        "filesystems are not graphs"
    );
}

#[test]
fn memory_stacks_disjoint_segments_on_macos_and_linux() {
    let mac = Catalog::of(
        &Info::parse(b"proto=4\nos=macos\n"),
        [
            "mem.total",
            "mem.used",
            "mem.app",
            "mem.wired",
            "mem.comp",
            "mem.cache",
        ],
    );
    let chart = &mac.section(Kind::Memory).unwrap().charts[0];
    assert_eq!(chart.form, Form::Stacked);
    let labels: Vec<&Label> = chart.lines.iter().map(|line| &line.label).collect();
    assert_eq!(
        labels,
        [
            &Label::App,
            &Label::Wired,
            &Label::Compressed,
            &Label::Cache
        ]
    );
    assert_eq!(
        chart.total.as_ref().map(|line| &*line.series),
        Some("mem.used")
    );

    let linux = Catalog::of(
        &Info::parse(b"proto=4\nos=linux\n"),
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
    let chart = &linux.section(Kind::Memory).unwrap().charts[0];
    assert_eq!(chart.form, Form::Stacked);
    let labels: Vec<&Label> = chart.lines.iter().map(|line| &line.label).collect();
    assert_eq!(
        labels,
        [&Label::Used, &Label::Kernel, &Label::Zram, &Label::Cache]
    );
    assert_eq!(
        chart.reserve.as_ref().map(|(s, of)| (&**s, &**of)),
        Some(("mem.free", "mem.total"))
    );
    assert!(
        linux.series().iter().any(|series| &**series == "mem.free"),
        "mem.free is requested for disjoint cache capping"
    );
}

#[test]
fn power_stacks_disjoint_components_with_cap_or_discrete_parts() {
    let mac = Catalog::of(
        &Info::parse(b"proto=4\nos=macos\n"),
        [
            "p.sys",
            "p.in",
            "p.cpu",
            "p.gpu",
            "p.ane",
            "p.dram",
            "p.display",
        ],
    );
    let chart = &mac.section(Kind::Power).unwrap().charts[0];
    assert_eq!(chart.form, Form::Stacked);
    assert!(chart.fill_remainder);
    assert_eq!(
        chart.total.as_ref().map(|line| &*line.series),
        Some("p.sys")
    );
    let labels: Vec<&Label> = chart.lines.iter().map(|line| &line.label).collect();
    assert_eq!(
        labels,
        [
            &Label::PowerCpu,
            &Label::PowerGpu,
            &Label::PowerAne,
            &Label::PowerDram,
            &Label::PowerDisplay
        ]
    );
    assert_eq!(chart.extras.len(), 1);
    assert_eq!(chart.extras[0].label, Label::PowerAdapter);

    let linux = Catalog::of(
        &Info::parse(
            b"proto=4\nos=linux\ngpu.g0=RTX 3090\ngpu_series.g0=nvidia,g0.u,g0.mem,g0.memt,g0.pw,g0.t\n",
        ),
        ["p.pkg", "p.core", "p.dram", "g0.pw"],
    );
    let chart = &linux.section(Kind::Power).unwrap().charts[0];
    assert_eq!(chart.form, Form::Stacked);
    assert!(!chart.fill_remainder);
    assert!(chart.total.is_none());
    let labels: Vec<&Label> = chart.lines.iter().map(|line| &line.label).collect();
    assert_eq!(
        labels,
        [&Label::PowerCpu, &Label::PowerGpu, &Label::PowerDram]
    );
}

#[test]
fn network_falls_back_to_single_line_without_tx() {
    let both = Catalog::of(
        &Info::parse(b"proto=4\nos=linux\n"),
        ["n.eth0.rx", "n.eth0.tx"],
    );
    assert_eq!(
        both.section(Kind::Network).unwrap().charts[0].form,
        Form::Mirrored
    );
    let rx_only = Catalog::of(&Info::parse(b"proto=4\nos=linux\n"), ["n.eth0.rx"]);
    assert_eq!(
        rx_only.section(Kind::Network).unwrap().charts[0].form,
        Form::Lines
    );
}

#[test]
fn sensors_section_is_created_from_advertised_capability_without_history_charts() {
    let info = Info::parse(b"proto=4\nos=linux\nsensors=hwmon\n");
    let catalog = Catalog::of(&info, ["cpu"]);
    assert!(
        catalog.section(Kind::Sensors).is_some(),
        "sensors capability creates the Sensors section even without t.*/fan.* history series"
    );
}
