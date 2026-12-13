//! A bedside host's panels, drawn as tight as bedside's btop view: a thin
//! bordered box per part with its name and newest reading in one title
//! line, a graph that takes the box's spare height, a one-line legend, and
//! small inline graphs for the rest (each core, each disk, swap, other
//! interfaces, the battery). Outside the grid the lower-priority panels
//! fold to their title line ([`folded`]).

use super::{
    catalog::{Kind, Title},
    charts::{Chart, Charts, Section, Shaped},
    format::{self, Unit},
    graph, layout,
    summary::{Filesystem, Summary},
    tip, words,
};
use crate::{browser::Slot, devices_overview::Look, i18n::fl, system_load::Glance};
use gpui::{prelude::*, *};

/// A core meter's row height.
pub(super) const CORE_ROW: f32 = 15.;
const CORE_COLUMN: f32 = 148.;
/// The panel's title line and padding, above and below its content.
pub(super) const CHROME: f32 = 30.;
const LABEL_WIDTH: f32 = 92.;
const SPARK_HEIGHT: f32 = 12.;
const MIN_GRAPH: f32 = 22.;

/// What every panel reads.
pub(super) struct Parts<'a> {
    pub look: &'a Look<'a>,
    pub slot: Slot,
    pub charts: &'a Charts,
    pub summary: &'a Summary,
    pub glance: &'a Glance,
    pub energy: Option<f64>,
    /// Every sensor reading, once the daemon answered.
    pub sensors: Option<&'a std::sync::Arc<[super::sensors::Entry]>>,
    /// The Sensors panel's room when last drawn.
    pub sensors_room: &'a super::sensor_panel::Room,
}

/// A thin bordered box: its name and `right` on one line, then `body`.
pub(super) fn shell(parts: &Parts, kind: Kind, right: Option<String>) -> Div {
    let look = parts.look;
    let theme = look.theme;
    let selector = parts.slot.selector(&key("section", kind));
    div()
        .debug_selector(move || selector.clone())
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1()
        .rounded(px(crate::config::corners::CONTROL))
        .border_1()
        .border_color(rgb(theme.active))
        .bg(rgb(theme.surface))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .text_size(look.small())
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(graph::color(theme, 0)))
                        .child(words::kind(kind)),
                )
                .child(div().flex_1())
                .children(right.map(|right| look.mono(right).min_w_0().truncate())),
        )
}

/// `kind`'s newest reading in a few words, for its title line; the
/// sensors' from every reading once the daemon answered, so the hottest
/// is bedside's hottest.
pub(super) fn headline(parts: &Parts, kind: Kind) -> Option<String> {
    if kind == Kind::Sensors
        && let Some((group, celsius)) = parts
            .sensors
            .and_then(|entries| super::sensors::hottest(entries))
    {
        return Some(fl!(
            "system-monitor-tip-hottest",
            sensor = super::sensors::group_name(group),
            temperature = format!("{celsius:.0}°C") // i18n: data
        ));
    }
    let summary = parts.summary;
    let lines = tip::lines(summary);
    match kind {
        Kind::Cpu => lines.cpu,
        Kind::Memory => lines.memory,
        Kind::Gpu => summary.cards.first().map(|card| card.name.clone()),
        Kind::Disks => lines.home.map(|(text, _)| text),
        Kind::Network => lines.network,
        Kind::Sensors => lines.sensors,
        Kind::Power => lines.power.or(lines.battery),
        Kind::Battery => lines.battery,
    }
}

/// A panel folded to its title line.
pub(super) fn folded(parts: &Parts, kind: Kind) -> Div {
    let selector = parts.slot.selector(&key("folded", kind));
    shell(parts, kind, headline(parts, kind))
        .flex_none()
        .child(div().debug_selector(move || selector.clone()))
}

/// The CPU: its usage graph with the load beside its legend, and a meter
/// with a small graph for each core, `rows` to a column.
pub(super) fn cpu(parts: &Parts, section: &Section, core_height: f32) -> Div {
    let look = parts.look;
    let usage = chart(section, |title| *title == Title::Cpu);
    let load = chart(section, |title| *title == Title::Load);
    let cores = chart(section, |title| *title == Title::Cores);
    let main = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_1()
        .children(usage.map(|usage| main_graph(look, usage)))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x_3()
                .text_size(look.small())
                .children(usage.into_iter().flat_map(|usage| legend(look, usage)))
                .children(load.into_iter().flat_map(|load| legend(look, load))),
        );
    shell(parts, Kind::Cpu, headline(parts, Kind::Cpu)).child(
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .child(main)
            .children(cores.map(|cores| core_meters(look, cores, core_height))),
    )
}

/// Each core: its number, a meter, its share and a small graph, in
/// columns of as many rows as fit.
fn core_meters(look: &Look, cores: &Chart, height: f32) -> Div {
    let theme = look.theme;
    let (rows, columns) = layout::core_grid(cores.lines.len(), height, CORE_ROW);
    div()
        .debug_selector(|| "system-monitor-cores".to_owned()) // i18n: data
        .flex()
        .flex_none()
        .gap_3()
        .children((0..columns).map(|column| {
            div().flex().flex_col().w(px(CORE_COLUMN)).children(
                cores
                    .lines
                    .iter()
                    .enumerate()
                    .skip(column * rows)
                    .take(rows)
                    .map(|(core, line)| {
                        let share = line.latest.unwrap_or(0.);
                        let color = crate::system_load::severity(
                            share,
                            crate::system_load::CPU_WARN,
                            theme,
                            graph::color(theme, 0),
                        );
                        div()
                            .h(px(CORE_ROW))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(look.small())
                            .child(look.mono(core.to_string()).w(px(18.)))
                            .child(meter(look, share, color).w(px(36.)))
                            .child(look.mono(value(line)).w(px(36.)).flex().justify_end())
                            .child(spark(look, line, color).flex_1())
                    }),
            )
        }))
}

/// Every panel but the CPU's, unfolded: `battery` joins power.
pub(super) fn section(parts: &Parts, section: &Section, battery: Option<&Section>) -> Div {
    let look = parts.look;
    let kind = section.kind;
    let shell = shell(parts, kind, headline(parts, kind));
    let body = div().flex().flex_col().flex_1().min_h_0().gap_1();
    let body = match kind {
        Kind::Disks => body
            .text_size(look.small())
            .children(section.charts.iter().map(|chart| inline(look, chart)))
            .children(
                super::summary::every_filesystem(parts.glance)
                    .iter()
                    .map(|fs| filesystem(look, fs)),
            ),
        Kind::Sensors => body.child(super::sensor_panel::body(
            look,
            parts.sensors,
            parts.sensors_room,
        )),
        Kind::Gpu if section.charts.len() > 1 => body
            .text_size(look.small())
            .children(section.charts.iter().map(|chart| inline(look, chart))),
        _ => {
            let (first, rest) = section
                .charts
                .split_first()
                .map_or((None, &[][..]), |(first, rest)| (Some(first), rest));
            body.children(first.map(|first| main_graph(look, first)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x_3()
                        .text_size(look.small())
                        .children(first.into_iter().flat_map(|first| legend(look, first))),
                )
                .children(
                    rest.iter()
                        .map(|chart| inline(look, chart).text_size(look.small())),
                )
        }
    };
    let battery_rows = battery.map(|battery| {
        let selector = parts.slot.selector(&key("section", Kind::Battery));
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .flex_col()
            .text_size(look.small())
            .children(battery.charts.iter().map(|chart| inline(look, chart)))
    });
    let energy = (kind == Kind::Power)
        .then_some(parts.energy)
        .flatten()
        .map(|energy| energy_line(look, energy, parts.glance, parts.charts.reach));
    shell.child(body).children(battery_rows).children(energy)
}

/// The first chart whose title passes `want`.
fn chart(section: &Section, want: impl Fn(&Title) -> bool) -> Option<&Chart> {
    section.charts.iter().find(|chart| want(&chart.title))
}

/// A chart's lines in one graph taking the spare height.
fn main_graph(look: &Look, chart: &Chart) -> Canvas<()> {
    let theme = look.theme;
    let lines = chart
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| (line.values.clone(), graph::color(theme, index)))
        .collect();
    graph::graph(lines, chart.ceiling, theme)
        .w_full()
        .flex_1()
        .min_h(px(MIN_GRAPH))
}

/// A chart's legend: each line's color, name and newest reading, then the
/// readings it does not draw.
fn legend(look: &Look, chart: &Chart) -> Vec<Div> {
    let theme = look.theme;
    chart
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| (Some(graph::color(theme, index)), line))
        .chain(chart.extras.iter().map(|line| (None, line)))
        .map(|(color, line)| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .children(
                    color.map(|color| div().flex_none().size(px(6.)).rounded_full().bg(rgb(color))),
                )
                .child(
                    div()
                        .text_color(rgb(theme.subtext()))
                        .child(words::label(&line.label)),
                )
                .child(look.mono(value(line)))
        })
        .collect()
}

/// A chart on one line: its name, a small graph of its first line, and
/// each line's newest reading.
fn inline(look: &Look, chart: &Chart) -> Div {
    let theme = look.theme;
    let color = graph::color(theme, 0);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(CORE_ROW))
        .child(
            div()
                .flex_none()
                .w(px(LABEL_WIDTH))
                .truncate()
                .text_color(rgb(theme.subtext()))
                .child(words::title(&chart.title)),
        )
        .children(
            chart
                .lines
                .first()
                .map(|line| spark(look, line, color).flex_1()),
        )
        .children(
            chart
                .lines
                .iter()
                .chain(&chart.extras)
                .map(|line| look.mono(value(line)).flex_none()),
        )
}

/// A filesystem's mount, a meter of its use, and its free space.
fn filesystem(look: &Look, fs: &Filesystem) -> Div {
    let theme = look.theme;
    let used = fs.used_percent();
    let color =
        crate::system_load::severity(used, crate::system_load::DISK_WARN, theme, theme.muted);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(CORE_ROW))
        .child(
            div()
                .flex_none()
                .w(px(LABEL_WIDTH))
                .truncate()
                .child(look.mono(fs.mount.clone())),
        )
        .child(meter(look, used, color).flex_1())
        .child(look.mono(fl!(
            "system-monitor-filesystem-free",
            free = format::value(fs.available, Unit::Mib),
            size = format::value(fs.size, Unit::Mib)
        )))
}

/// A thin meter filled to `percent`.
fn meter(look: &Look, percent: f32, color: u32) -> Div {
    div()
        .flex_none()
        .h(px(5.))
        .rounded_full()
        .bg(rgb(look.theme.active))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative((percent / 100.).clamp(0., 1.)))
                .rounded_full()
                .bg(rgb(color)),
        )
}

/// A line's small graph, scaled to its unit's ceiling or its own peak.
fn spark(look: &Look, line: &Shaped, color: u32) -> Div {
    let ceiling = line.unit.ceiling().unwrap_or_else(|| {
        line.values
            .iter()
            .flatten()
            .fold(0f32, |peak, value| peak.max(*value))
            .max(f32::EPSILON)
    });
    div()
        .min_w(px(24.))
        .h(px(SPARK_HEIGHT))
        .child(graph::graph(vec![(line.values.clone(), color)], ceiling, look.theme).size_full())
}

/// A line's newest reading.
fn value(line: &Shaped) -> String {
    match line.latest {
        Some(value) => format::value(value, line.unit),
        None => fl!("system-monitor-none"),
    }
}

/// The energy the span used and, with a price in bedside's config, what it
/// cost.
fn energy_line(look: &Look, energy: f64, glance: &Glance, reach: u64) -> Div {
    let price = glance.info.num("price_per_kwh"); // i18n: data
    let currency = glance.info.get("currency").unwrap_or_default(); // i18n: data
    let over = crate::system_load::uptime(reach);
    let text = match price {
        Some(price) => fl!(
            "system-monitor-energy-cost",
            energy = format::energy(energy),
            span = over,
            cost = format!("{currency}{:.2}", energy / 1000. * price)
        ),
        None => fl!(
            "system-monitor-energy",
            energy = format::energy(energy),
            span = over
        ),
    };
    div()
        .flex_none()
        .text_size(look.small())
        .text_color(rgb(look.theme.subtext()))
        .child(text)
}

/// `system-monitor-{what}-{kind}`, a panel part's selector.
pub(super) fn key(what: &str, kind: Kind) -> String {
    format!("system-monitor-{what}-{kind:?}").to_lowercase() // i18n: data
}
