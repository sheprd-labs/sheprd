//! Which graphs a host gets, from its info and the series it sends.
use super::*;
use crate::system_monitor::{
    catalog::{Catalog, Kind, Label, Title},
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
    assert_eq!(cpu.charts[2].lines.len(), 4, "a graph per core");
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
        !series.iter().any(|series| series.starts_with("fs.")),
        "filesystems are not graphs"
    );
}
