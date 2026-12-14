//! Which graphs a bedside host has: read from its info (its GPUs, fans and
//! their names) and the series its daemon sends (`docs/PROTOCOL.md` in
//! bedside, "Series"), so a section the host does not report has no
//! graphs and is not shown. The same catalog names the series a span's
//! history is read for, and shapes it and the live samples alike.

use super::format::Unit;
use bedside_client::{Info, proto::info::Os};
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

/// How a chart's lines are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Form {
    /// Independent lines drawn over each other.
    #[default]
    Lines,
    /// Disjoint layers stacked monotonically from the baseline upward.
    Stacked,
    /// First line growing upward from the center baseline, second mirrored downward.
    Mirrored,
}

/// What one line is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Label {
    Total,
    Gpu,
    OneMinute,
    FiveMinutes,
    FifteenMinutes,
    App,
    Wired,
    Kernel,
    Used,
    Cache,
    Compressed,
    Zram,
    Swap,
    Busy,
    VideoMemory,
    Temperature,
    Power,
    PowerCpu,
    PowerGpu,
    PowerAne,
    PowerDram,
    PowerDisplay,
    PowerSoc,
    PowerOther,
    PowerAdapter,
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
    pub form: Form,
    pub lines: Vec<Line>,
    pub extras: Vec<Line>,
    /// Whole-chart total series (e.g. `mem.used` share for Memory, `p.sys`
    /// for Power), used for the corner reading, energy, and (when
    /// [`Self::fill_remainder`] is set) the `Other` remainder band.
    pub total: Option<Line>,
    /// Whether a stacked chart synthesizes an `Other` band from
    /// `(total - sum(lines)).max(0)`.
    pub fill_remainder: bool,
    /// Optional `(series, of)` share (e.g. `("mem.free", "mem.total")`)
    /// subtracted from 100% before capping a stacked `Cache` band, matching
    /// bedside's disjoint `mem_parts` formula so Linux page cache never
    /// double-counts pages already in `mem.used` or hides free RAM.
    pub reserve: Option<(Arc<str>, Arc<str>)>,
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

/// Whether the daemon advertises live `n` sensor readings in its info.
pub(crate) fn serves_sensors(info: &Info) -> bool {
    info.get("sensors").is_some() // i18n: data
}

impl Catalog {
    /// The graphs of a host whose daemon says `info` and sends `names`.
    pub(crate) fn of<'a>(info: &Info, names: impl IntoIterator<Item = &'a str>) -> Self {
        let names = Names(names.into_iter().collect());
        let sections = [
            (Kind::Cpu, cpu(&names)),
            (Kind::Memory, memory(info, &names)),
            (Kind::Gpu, gpus(info, &names)),
            (Kind::Disks, disks(&names)),
            (Kind::Network, network(&names)),
            (Kind::Sensors, sensors(info, &names)),
            (Kind::Power, power(info, &names)),
            (Kind::Battery, battery(&names)),
        ]
        .into_iter()
        .filter(|(kind, charts)| {
            !charts.is_empty() || (*kind == Kind::Sensors && serves_sensors(info))
        })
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
            .flat_map(|chart| chart.lines.iter().chain(&chart.extras).chain(&chart.total));
        for line in lines {
            for name in std::iter::once(&line.series).chain(&line.of) {
                if !series.contains(name) {
                    series.push(name.clone());
                }
            }
        }
        for (part, whole) in self
            .sections
            .iter()
            .flat_map(|section| &section.charts)
            .filter_map(|chart| chart.reserve.as_ref())
        {
            for name in [part, whole] {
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
    let lines = present_lines(lines, names);
    (!lines.is_empty()).then_some(Chart {
        title,
        unit,
        form: Form::Lines,
        lines,
        extras: Vec::new(),
        total: None,
        fill_remainder: false,
        reserve: None,
    })
}

fn present_lines(lines: Vec<Line>, names: &Names) -> Vec<Line> {
    lines
        .into_iter()
        .filter(|line| names.has(&line.series) && line.of.as_deref().is_none_or(|of| names.has(of)))
        .take(LINES)
        .collect()
}

fn with_extras(chart: Option<Chart>, extras: Vec<Line>, names: &Names) -> Option<Chart> {
    chart.map(|mut chart| {
        chart.extras = extras
            .into_iter()
            .filter(|line| {
                names.has(&line.series) && line.of.as_deref().is_none_or(|of| names.has(of))
            })
            .collect();
        chart
    })
}

fn cpu(names: &Names) -> Vec<Chart> {
    let total = chart(
        Title::Cpu,
        Unit::Percent,
        vec![Line::new("cpu", Label::Total, Unit::Percent)], // i18n: data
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
        form: Form::Lines,
        lines: cores,
        extras: Vec::new(),
        total: None,
        fill_remainder: false,
        reserve: None,
    });
    [total, load, cores].into_iter().flatten().collect()
}

fn memory(info: &Info, names: &Names) -> Vec<Chart> {
    // i18n: data
    let total = "mem.total";
    let mac = info.os() == Some(Os::MacOs);
    let (lines, total_line) = if names.has("mem.app") || names.has("mem.wired") {
        let mut bands = vec![
            Line::share("mem.app", total, if mac { Label::App } else { Label::Used }), // i18n: data
            Line::share(
                "mem.wired",
                total,
                if mac { Label::Wired } else { Label::Kernel },
            ), // i18n: data
        ];
        if names.has("mem.comp") {
            bands.push(Line::share("mem.comp", total, Label::Compressed)); // i18n: data
        } else if names.has("zram.mem") {
            bands.push(Line::share("zram.mem", total, Label::Zram)); // i18n: data
        }
        bands.push(Line::share("mem.cache", total, Label::Cache)); // i18n: data
        let used = (names.has("mem.used") && names.has(total))
            .then(|| Line::share("mem.used", total, Label::Used)); // i18n: data
        (bands, used)
    } else {
        let used = (names.has("mem.used") && names.has("mem.cache") && names.has(total))
            .then(|| Line::share("mem.used", total, Label::Used)); // i18n: data
        (
            vec![
                Line::share("mem.used", total, Label::Used), // i18n: data
                Line::share("mem.cache", total, Label::Cache), // i18n: data
            ],
            used,
        )
    };
    let reserve = (names.has("mem.free") && names.has(total))
        .then(|| (Arc::from("mem.free"), Arc::from(total))); // i18n: data
    let memory = chart(Title::Memory, Unit::Percent, lines, names).map(|mut chart| {
        chart.form = Form::Stacked;
        chart.total = total_line;
        chart.reserve = reserve;
        chart
    });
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
            chart(Title::Network(iface), Unit::KibPerSec, lines, names).map(|mut chart| {
                if chart.lines.len() >= 2 {
                    chart.form = Form::Mirrored;
                }
                chart
            })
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

/// Whole-machine power series bedside measures for energy totals.
// i18n: data
const WHOLE_POWER: [&str; 2] = ["p.sys", "p.in"];

/// Discrete GPU power series reported by `info.gpus()` that exist in `names`.
fn gpu_power_lines(info: &Info, names: &Names) -> Vec<Line> {
    let cards: Vec<(String, String)> = info
        .gpus()
        .into_iter()
        .filter_map(|card| {
            let power = card.power?;
            (names.has(&power) && power != "p.gpu").then_some((card.name, power)) // i18n: data
        })
        .collect();
    let single = cards.len() == 1;
    let mut seen: Vec<String> = Vec::new();
    cards
        .into_iter()
        .filter_map(|(name, series)| {
            if seen.contains(&series) {
                return None;
            }
            seen.push(series.clone());
            let label = if single {
                Label::PowerGpu
            } else {
                Label::Named(name)
            };
            Some(Line::new(&series, label, Unit::Watts))
        })
        .collect()
}

fn power(info: &Info, names: &Names) -> Vec<Chart> {
    // Disjoint component layers matching bedside's power breakdown, capped by
    // the whole-system/module/APU measurement when present so `Other` layers
    // the remainder cleanly without double-counting.
    let (lines, total, fill_remainder, extras) = if names.has("p.sys") {
        // i18n: data
        let mut parts = Vec::new();
        if names.has("p.cpu") {
            parts.push(Line::new("p.cpu", Label::PowerCpu, Unit::Watts)); // i18n: data
        } else if names.has("p.pkg") {
            parts.push(Line::new("p.pkg", Label::PowerCpu, Unit::Watts)); // i18n: data
        } else if names.has("p.core") {
            parts.push(Line::new("p.core", Label::PowerCpu, Unit::Watts)); // i18n: data
        }
        parts.extend([
            Line::new("p.gpu", Label::PowerGpu, Unit::Watts), // i18n: data
            Line::new("p.ane", Label::PowerAne, Unit::Watts), // i18n: data
            Line::new("p.dram", Label::PowerDram, Unit::Watts), // i18n: data
            Line::new("p.display", Label::PowerDisplay, Unit::Watts), // i18n: data
        ]);
        let extras = vec![Line::new("p.in", Label::PowerAdapter, Unit::Watts)]; // i18n: data
        (
            present_lines(parts, names),
            Some(Line::new("p.sys", Label::Total, Unit::Watts)), // i18n: data
            true,
            extras,
        )
    } else if names.has("p.module") {
        // i18n: data
        let parts = vec![
            Line::new("p.module.gpu_soc", Label::PowerGpu, Unit::Watts), // i18n: data
            Line::new("p.module.cpu_cv", Label::PowerCpu, Unit::Watts),  // i18n: data
            Line::new("p.module.5v", Label::Named("5V".into()), Unit::Watts), // i18n: data
        ];
        (
            present_lines(parts, names),
            Some(Line::new("p.module", Label::Total, Unit::Watts)), // i18n: data
            true,
            Vec::new(),
        )
    } else if names.has("p.apu") {
        // i18n: data
        let parts = vec![
            Line::new("p.apu.cpu", Label::PowerCpu, Unit::Watts), // i18n: data
            Line::new("p.apu.gfx", Label::PowerGpu, Unit::Watts), // i18n: data
            Line::new("p.apu.soc", Label::PowerSoc, Unit::Watts), // i18n: data
        ];
        (
            present_lines(parts, names),
            Some(Line::new("p.apu", Label::Total, Unit::Watts)), // i18n: data
            true,
            Vec::new(),
        )
    } else if names.has("p.psys") {
        // i18n: data
        let mut parts = Vec::new();
        if names.has("p.pkg") {
            parts.push(Line::new("p.pkg", Label::PowerCpu, Unit::Watts)); // i18n: data
        } else if names.has("p.core") {
            parts.push(Line::new("p.core", Label::PowerCpu, Unit::Watts)); // i18n: data
        }
        parts.extend(gpu_power_lines(info, names));
        parts.push(Line::new("p.dram", Label::PowerDram, Unit::Watts)); // i18n: data
        (
            present_lines(parts, names),
            Some(Line::new("p.psys", Label::Total, Unit::Watts)), // i18n: data
            true,
            Vec::new(),
        )
    } else if names.has("p.cpu") {
        // i18n: data
        let parts = vec![
            Line::new("p.cpu", Label::PowerCpu, Unit::Watts), // i18n: data
            Line::new("p.gpu", Label::PowerGpu, Unit::Watts), // i18n: data
            Line::new("p.ane", Label::PowerAne, Unit::Watts), // i18n: data
            Line::new("p.dram", Label::PowerDram, Unit::Watts), // i18n: data
            Line::new("p.display", Label::PowerDisplay, Unit::Watts), // i18n: data
        ];
        let extras = vec![Line::new("p.in", Label::PowerAdapter, Unit::Watts)]; // i18n: data
        (present_lines(parts, names), None, false, extras)
    } else {
        let mut parts = Vec::new();
        if names.has("p.pkg") {
            parts.push(Line::new("p.pkg", Label::PowerCpu, Unit::Watts)); // i18n: data
        } else if names.has("p.core") {
            parts.push(Line::new("p.core", Label::PowerCpu, Unit::Watts)); // i18n: data
        }
        parts.extend(gpu_power_lines(info, names));
        parts.push(Line::new("p.dram", Label::PowerDram, Unit::Watts)); // i18n: data
        let parts = present_lines(parts, names);
        if names.has("p.in") {
            let cap = Line::new("p.in", Label::Total, Unit::Watts); // i18n: data
            let fill = !parts.is_empty();
            (parts, Some(cap), fill, Vec::new())
        } else {
            (parts, None, false, Vec::new())
        }
    };
    if lines.is_empty() && total.is_none() {
        return Vec::new();
    }
    let chart = Chart {
        title: Title::Power,
        unit: Unit::Watts,
        form: Form::Stacked,
        lines,
        extras: Vec::new(),
        total,
        fill_remainder,
        reserve: None,
    };
    with_extras(Some(chart), extras, names)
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
        vec![Line::new("batt.w", Label::Power, Unit::Watts)], // i18n: data
        names,
    );
    [charge, power].into_iter().flatten().collect()
}

/// Whole-machine power, the first a host measures: the whole Mac, from the
/// adapter; else none (the parts' sum leaves out the rest of the machine).
pub(crate) fn total_power(chart: &Chart) -> Option<&Line> {
    chart
        .total
        .iter()
        .chain(&chart.lines)
        .find(|line| WHOLE_POWER.contains(&&*line.series))
}
