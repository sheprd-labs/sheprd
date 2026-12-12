//! Which graphs a bedside host has: read from its info (its GPUs, fans and
//! their names) and the series its daemon sends (`docs/PROTOCOL.md` in
//! bedside, "Series"), so a section the host does not report has no
//! graphs and is not shown. The same catalog names the series a span's
//! history is read for, and shapes it and the live samples alike.

use super::format::Unit;
use bedside_client::Info;
use std::sync::Arc;

/// Lines one graph draws at most; a host with more temperature sensors
/// shows the first ones.
pub(crate) const LINES: usize = 8;
/// Cores drawn one small graph each, at most.
pub(crate) const CORES: usize = 256;

/// A part of the page, in the order it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Cpu,
    Memory,
    Gpu,
    Disks,
    Network,
    Sensors,
    Power,
    Battery,
}

/// What a graph shows. Names of cards, disks and interfaces are the
/// host's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Title {
    Cpu,
    Cores,
    Load,
    Memory,
    Swap,
    Gpu(String),
    Disk(String),
    Network(String),
    Temperatures,
    Fans,
    Power,
    Battery,
    BatteryPower,
}

/// What one line is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Label {
    Total,
    Busiest,
    OneMinute,
    FiveMinutes,
    FifteenMinutes,
    Used,
    Cache,
    Compressed,
    Swap,
    Busy,
    VideoMemory,
    Temperature,
    Power,
    Read,
    Write,
    Received,
    Sent,
    Charge,
    TimeLeft,
    /// Named by the host: a sensor's series or a fan's label.
    Named(String),
}

/// One line: a series, or its share of another (`of`), in percent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub series: Arc<str>,
    pub of: Option<Arc<str>>,
    pub label: Label,
    pub unit: Unit,
}

impl Line {
    fn new(series: &str, label: Label, unit: Unit) -> Self {
        Self {
            series: series.into(),
            of: None,
            label,
            unit,
        }
    }

    fn share(series: &str, of: &str, label: Label) -> Self {
        Self {
            series: series.into(),
            of: Some(of.into()),
            label,
            unit: Unit::Percent,
        }
    }
}

/// One graph: its lines, in one unit, and readings its legend adds
/// without drawing them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chart {
    pub title: Title,
    pub unit: Unit,
    pub lines: Vec<Line>,
    pub extras: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Section {
    pub kind: Kind,
    pub charts: Vec<Chart>,
}

/// Every graph a host has, by section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Catalog {
    pub sections: Vec<Section>,
}

/// The series a host sends, to look names up in.
struct Names<'a>(Vec<&'a str>);

impl Names<'_> {
    fn has(&self, name: &str) -> bool {
        self.0.contains(&name)
    }

    /// The names after `prefix` and before `suffix`, in the order sent:
    /// the devices of `d.<dev>.r`, the interfaces of `n.<if>.rx`.
    fn between(&self, prefix: &str, suffix: &str) -> Vec<String> {
        self.0
            .iter()
            .filter_map(|name| name.strip_prefix(prefix)?.strip_suffix(suffix))
            .filter(|middle| !middle.is_empty() && !middle.contains('.'))
            .map(str::to_owned)
            .collect()
    }
}

impl Catalog {
    /// The graphs of a host whose daemon says `info` and sends `names`.
    pub(crate) fn of<'a>(info: &Info, names: impl IntoIterator<Item = &'a str>) -> Self {
        let names = Names(names.into_iter().collect());
        let sections = [
            (Kind::Cpu, cpu(&names)),
            (Kind::Memory, memory(&names)),
            (Kind::Gpu, gpus(info, &names)),
            (Kind::Disks, disks(&names)),
            (Kind::Network, network(&names)),
            (Kind::Sensors, sensors(info, &names)),
            (Kind::Power, power(&names)),
            (Kind::Battery, battery(&names)),
        ]
        .into_iter()
        .filter(|(_, charts)| !charts.is_empty())
        .map(|(kind, charts)| Section { kind, charts })
        .collect();
        Self { sections }
    }

    /// Every series a graph reads, once each, for a history query.
    pub(crate) fn series(&self) -> Vec<Arc<str>> {
        let mut series: Vec<Arc<str>> = Vec::new();
        let lines = self
            .sections
            .iter()
            .flat_map(|section| &section.charts)
            .flat_map(|chart| chart.lines.iter().chain(&chart.extras));
        for line in lines {
            for name in std::iter::once(&line.series).chain(&line.of) {
                if !series.contains(name) {
                    series.push(name.clone());
                }
            }
        }
        series
    }

    pub(crate) fn section(&self, kind: Kind) -> Option<&Section> {
        self.sections.iter().find(|section| section.kind == kind)
    }
}

/// A graph of the `lines` the host sends; none when it sends none.
fn chart(title: Title, unit: Unit, lines: Vec<Line>, names: &Names) -> Option<Chart> {
    let lines: Vec<Line> = lines
        .into_iter()
        .filter(|line| names.has(&line.series) && line.of.as_deref().is_none_or(|of| names.has(of)))
        .take(LINES)
        .collect();
    (!lines.is_empty()).then_some(Chart {
        title,
        unit,
        lines,
        extras: Vec::new(),
    })
}

fn with_extras(chart: Option<Chart>, extras: Vec<Line>, names: &Names) -> Option<Chart> {
    chart.map(|mut chart| {
        chart.extras = extras
            .into_iter()
            .filter(|line| names.has(&line.series))
            .collect();
        chart
    })
}

fn cpu(names: &Names) -> Vec<Chart> {
    let total = chart(
        Title::Cpu,
        Unit::Percent,
        vec![
            Line::new("cpu", Label::Total, Unit::Percent), // i18n: data
            Line::new("cpu.max", Label::Busiest, Unit::Percent), // i18n: data
        ],
        names,
    );
    let load = chart(
        Title::Load,
        Unit::Tasks,
        vec![
            Line::new("load1", Label::OneMinute, Unit::Tasks), // i18n: data
            Line::new("load5", Label::FiveMinutes, Unit::Tasks), // i18n: data
            Line::new("load15", Label::FifteenMinutes, Unit::Tasks), // i18n: data
        ],
        names,
    );
    // Every core, unbounded by [`LINES`]: they draw as a grid.
    let cores: Vec<Line> = (0..CORES)
        .map(bedside_client::series::core)
        .take_while(|name| names.has(name))
        .map(|name| Line::new(&name, Label::Named(name.clone()), Unit::Percent))
        .collect();
    let cores = (!cores.is_empty()).then_some(Chart {
        title: Title::Cores,
        unit: Unit::Percent,
        lines: cores,
        extras: Vec::new(),
    });
    [total, load, cores].into_iter().flatten().collect()
}

fn memory(names: &Names) -> Vec<Chart> {
    // i18n: data
    let total = "mem.total";
    let memory = chart(
        Title::Memory,
        Unit::Percent,
        vec![
            Line::share("mem.used", total, Label::Used), // i18n: data
            Line::share("mem.cache", total, Label::Cache), // i18n: data
            Line::share("mem.comp", total, Label::Compressed), // i18n: data
        ],
        names,
    );
    let swap = chart(
        Title::Swap,
        Unit::Percent,
        vec![Line::share("swap.used", "swap.total", Label::Swap)], // i18n: data
        names,
    );
    [memory, swap].into_iter().flatten().collect()
}

fn gpus(info: &Info, names: &Names) -> Vec<Chart> {
    info.gpus()
        .into_iter()
        .filter_map(|card| {
            let mut lines = Vec::new();
            if let Some(usage) = &card.usage {
                lines.push(Line::new(usage, Label::Busy, Unit::Percent));
            }
            if let (Some(used), Some(total)) = (&card.mem_used, &card.mem_total) {
                lines.push(Line::share(used, total, Label::VideoMemory));
            }
            let extras = [
                card.temp
                    .as_deref()
                    .map(|temp| Line::new(temp, Label::Temperature, Unit::Celsius)),
                card.power
                    .as_deref()
                    .map(|power| Line::new(power, Label::Power, Unit::Watts)),
            ];
            let chart = chart(Title::Gpu(card.name.clone()), Unit::Percent, lines, names);
            with_extras(chart, extras.into_iter().flatten().collect(), names)
        })
        .collect()
}

fn disks(names: &Names) -> Vec<Chart> {
    names
        .between("d.", ".r") // i18n: data
        .into_iter()
        .filter_map(|disk| {
            let lines = vec![
                Line::new(
                    &bedside_client::series::disk_read(&disk),
                    Label::Read,
                    Unit::KibPerSec,
                ),
                Line::new(
                    &bedside_client::series::disk_write(&disk),
                    Label::Write,
                    Unit::KibPerSec,
                ),
            ];
            chart(Title::Disk(disk), Unit::KibPerSec, lines, names)
        })
        .collect()
}

fn network(names: &Names) -> Vec<Chart> {
    names
        .between("n.", ".rx") // i18n: data
        .into_iter()
        .filter_map(|iface| {
            let lines = vec![
                Line::new(
                    &bedside_client::series::net_rx(&iface),
                    Label::Received,
                    Unit::KibPerSec,
                ),
                Line::new(
                    &bedside_client::series::net_tx(&iface),
                    Label::Sent,
                    Unit::KibPerSec,
                ),
            ];
            chart(Title::Network(iface), Unit::KibPerSec, lines, names)
        })
        .collect()
}

fn sensors(info: &Info, names: &Names) -> Vec<Chart> {
    // Whole-device temperatures; each core's (`t.c.N`) would crowd them.
    let temperatures = names
        .0
        .iter()
        .filter(|name| name.starts_with("t.") && !name.starts_with("t.c.")) // i18n: data
        .map(|name| Line::new(name, Label::Named(sensor_name(name)), Unit::Celsius))
        .collect();
    let fans = (0..16)
        .map(bedside_client::series::fan)
        .filter(|name| names.has(name))
        .map(|name| {
            let label = info
                .get(&name)
                .filter(|label| !label.is_empty())
                .map_or_else(|| name.clone(), str::to_owned);
            Line::new(&name, Label::Named(label), Unit::Rpm)
        })
        .collect();
    [
        chart(Title::Temperatures, Unit::Celsius, temperatures, names),
        chart(Title::Fans, Unit::Rpm, fans, names),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// `t.cpu` as `cpu`, `t.nvme0` as `nvme0`.
fn sensor_name(series: &str) -> String {
    series.strip_prefix("t.").unwrap_or(series).to_owned() // i18n: data
}

/// The power series bedside reads, measured whole first, then by part.
// i18n: data
const POWER: [&str; 14] = [
    "p.wall",
    "p.sys",
    "p.in",
    "p.pkg",
    "p.core",
    "p.cpu",
    "p.gpu",
    "p.ane",
    "p.dram",
    "p.apu",
    "p.apu.cpu",
    "p.apu.soc",
    "p.apu.gfx",
    "batt.w",
];

fn power(names: &Names) -> Vec<Chart> {
    let lines = POWER[..POWER.len() - 1]
        .iter()
        .map(|series| Line::new(series, Label::Named((*series).to_owned()), Unit::Watts))
        .collect();
    chart(Title::Power, Unit::Watts, lines, names)
        .into_iter()
        .collect()
}

fn battery(names: &Names) -> Vec<Chart> {
    let charge = with_extras(
        chart(
            Title::Battery,
            Unit::Percent,
            vec![Line::new("batt", Label::Charge, Unit::Percent)], // i18n: data
            names,
        ),
        vec![Line::new("batt.min", Label::TimeLeft, Unit::Minutes)], // i18n: data
        names,
    );
    let power = chart(
        Title::BatteryPower,
        Unit::Watts,
        vec![Line::new(POWER[POWER.len() - 1], Label::Power, Unit::Watts)],
        names,
    );
    [charge, power].into_iter().flatten().collect()
}

/// Whole-machine power, the first a host measures: at the wall, the
/// whole Mac, from the adapter; else none (the parts' sum leaves out the
/// rest of the machine).
pub(crate) fn total_power(chart: &Chart) -> Option<&Line> {
    chart
        .lines
        .iter()
        .find(|line| POWER[..3].contains(&&*line.series))
}
