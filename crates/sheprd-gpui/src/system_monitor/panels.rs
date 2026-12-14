//! A bedside host's panels, drawn as tight as bedside's btop view: a thin
//! bordered box per part with its name and newest reading in one title
//! line, a graph that takes the box's spare height, a one-line legend, and
//! small inline graphs for the rest (each core, each disk, swap, other
//! interfaces, the battery). Outside the grid the lower-priority panels
//! fold to their title line ([`folded`]).

use super::{
    catalog::{Form, Kind, Title},
    charts::{self, Chart, Charts, Energy, Section, Shaped},
    elide,
    format::{self, Unit},
    graph, layout,
    plot::{self, Timeline, Values},
    summary::{Filesystem, Summary},
    tip, words,
};
use crate::{
    browser::Slot,
    config::Theme,
    devices_overview::Look,
    i18n::fl,
    system_load::{Glance, hues},
};
use gpui::{prelude::*, *};

/// A core meter's row height.
pub(super) const CORE_ROW: f32 = 15.;
const CORE_COLUMN: f32 = 148.;
const CORE_GAP: f32 = 12.;
const MIN_CPU_GRAPH_WIDTH: f32 = 200.;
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
    pub energy: Option<Energy>,
    /// Current wall clock (Unix seconds) for relative hover ages.
    pub now: i64,
    /// Every sensor reading, once the daemon answered.
    pub sensors: Option<&'a std::sync::Arc<[super::sensors::Entry]>>,
    /// The Sensors panel's room when last drawn.
    pub sensors_room: &'a super::sensor_panel::Room,
    /// Scroll state when high core counts exceed available width.
    pub cores_scroll: &'a ScrollHandle,
    /// Which graph the pointer is over.
    pub hover: &'a graph::Hover,
}

/// A thin bordered box: its name and `right` on one line, then `body`.
pub(super) fn shell(parts: &Parts, kind: Kind, right: Option<String>) -> Div {
    shell_titled(parts, kind, words::kind(kind), right)
}

fn shell_titled(parts: &Parts, kind: Kind, heading: String, right: Option<String>) -> Div {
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
                .flex_wrap()
                .flex_none()
                .items_center()
                .gap_x_2()
                .text_size(look.small())
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(color(theme, kind, 0, 0)))
                        .child(heading),
                )
                .child(div().flex_1())
                // Whole or on its own line under the name, never cut.
                .children(right.map(|right| look.mono(right).flex_none().whitespace_nowrap())),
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

/// The Sensors panel alone, independent of graph history readiness.
pub(super) fn sensors_panel(parts: &Parts) -> Div {
    let body = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap_1()
        .child(super::sensor_panel::body(
            parts.look,
            parts.sensors,
            parts.sensors_room,
        ));
    shell(parts, Kind::Sensors, headline(parts, Kind::Sensors)).child(body)
}

/// The CPU (with GPU mirrored below when the host has one): its usage graph
/// with the GPU & load beside its legend, and a meter with a small graph for
/// each core, sized to fit beside the graph (scrolling vertically when many
/// cores exceed the available width).
pub(super) fn cpu(
    parts: &Parts,
    section: &Section,
    gpu: Option<&Section>,
    core_height: f32,
    cpu_width: f32,
) -> Div {
    let look = parts.look;
    let usage = chart(section, |title| *title == Title::Cpu);
    let merged = usage.and_then(|usage| charts::merge_cpu_gpu(usage, gpu));
    let primary = merged.as_ref().or(usage);
    let load = chart(section, |title| *title == Title::Load);
    let cores = chart(section, |title| *title == Title::Cores);
    let gpu_selector = parts.slot.selector(&key("section", Kind::Gpu));
    let gpu_extra_rows = gpu
        .filter(|gpu| gpu.charts.len() > 1 || merged.is_none())
        .map(|gpu| {
            let selector = gpu_selector.clone();
            div()
                .debug_selector(move || selector.clone())
                .flex()
                .flex_col()
                .text_size(look.small())
                .children(
                    gpu.charts
                        .iter()
                        .enumerate()
                        .map(|(item, chart)| inline(parts, Kind::Gpu, item, chart)),
                )
        });
    let legend_row = {
        let mut row = div().flex().flex_wrap().gap_x_3().text_size(look.small());
        if let Some(primary) = primary {
            let entries = legend(look, Kind::Cpu, 0, primary);
            if merged.is_some() && gpu_extra_rows.is_none() {
                let mut entries = entries.into_iter();
                if let Some(first) = entries.next() {
                    row = row.child(first);
                }
                let selector = gpu_selector.clone();
                row = row.child(
                    div()
                        .debug_selector(move || selector.clone())
                        .flex()
                        .flex_wrap()
                        .gap_x_3()
                        .children(entries),
                );
            } else {
                row = row.children(entries);
            }
        }
        row.children(
            load.into_iter()
                .flat_map(|load| legend(look, Kind::Cpu, 1, load)),
        )
    };
    let main = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_1()
        .children(primary.map(|primary| main_graph(parts, Kind::Cpu, primary)))
        .child(legend_row)
        .children(gpu_extra_rows);
    let heading = if merged.is_some() {
        words::cpu_gpu_kind()
    } else {
        words::kind(Kind::Cpu)
    };
    let core_budget = (cpu_width - MIN_CPU_GRAPH_WIDTH - CORE_GAP - 16.)
        .max(0.)
        .min(cpu_width * 0.55);
    shell_titled(parts, Kind::Cpu, heading, headline(parts, Kind::Cpu)).child(
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .child(main)
            .children(cores.map(|cores| core_meters(parts, cores, core_height, core_budget))),
    )
}

/// Each core: its number, a meter, its share and a small graph, bounded to
/// `max_width` so high core counts scroll vertically rather than clipping
/// or starving the CPU graph.
fn core_meters(parts: &Parts, cores: &Chart, height: f32, max_width: f32) -> AnyElement {
    let look = parts.look;
    let theme = look.theme;
    let timeline = parts.charts.timeline();
    let col_width = CORE_COLUMN.min(max_width.max(96.));
    let (rows, columns, scrolls) = layout::core_grid_in(
        cores.lines.len(),
        height,
        max_width,
        CORE_ROW,
        col_width,
        CORE_GAP,
    );
    let grid = div()
        .debug_selector(|| "system-monitor-cores".to_owned()) // i18n: data
        .flex()
        .flex_none()
        .gap_3()
        .children((0..columns).map(|column| {
            div().flex().flex_col().w(px(col_width)).children(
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
                            color(theme, Kind::Cpu, core + 1, 0),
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
                            .child(spark(look, line, color, Some(timeline.clone())).flex_1())
                    }),
            )
        }));
    if scrolls {
        let id = SharedString::from(parts.slot.selector("system-monitor-cores-scroll"));
        div()
            .id(id)
            .debug_selector(|| "system-monitor-cores-scroll".to_owned()) // i18n: data
            .flex_none()
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(parts.cores_scroll)
            .child(grid)
            .into_any_element()
    } else {
        grid.into_any_element()
    }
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
            .children(
                section
                    .charts
                    .iter()
                    .enumerate()
                    .map(|(item, chart)| inline(parts, kind, item, chart)),
            )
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
        Kind::Gpu if section.charts.len() > 1 => body.text_size(look.small()).children(
            section
                .charts
                .iter()
                .enumerate()
                .map(|(item, chart)| inline(parts, kind, item, chart)),
        ),
        _ => {
            let (first, rest) = section
                .charts
                .split_first()
                .map_or((None, &[][..]), |(first, rest)| (Some(first), rest));
            body.children(first.map(|first| main_graph(parts, kind, first)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x_3()
                        .text_size(look.small())
                        .children(
                            first
                                .into_iter()
                                .flat_map(|first| legend(look, kind, 0, first)),
                        ),
                )
                .children(rest.iter().enumerate().map(|(item, chart)| {
                    inline(parts, kind, item + 1, chart).text_size(look.small())
                }))
        }
    };
    let battery_rows = battery.map(|battery| {
        let selector = parts.slot.selector(&key("section", Kind::Battery));
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .flex_col()
            .text_size(look.small())
            .children(
                battery
                    .charts
                    .iter()
                    .enumerate()
                    .map(|(item, chart)| inline(parts, Kind::Battery, item, chart)),
            )
    });
    let energy = (kind == Kind::Power)
        .then_some(parts.energy)
        .flatten()
        .map(|energy| energy_line(look, energy, parts.glance));
    shell.child(body).children(battery_rows).children(energy)
}

/// The first chart whose title passes `want`.
fn chart(section: &Section, want: impl Fn(&Title) -> bool) -> Option<&Chart> {
    section.charts.iter().find(|chart| want(&chart.title))
}

/// Where `kind`'s colours start on the wheel ([`hues`]).
fn hue(kind: Kind) -> usize {
    match kind {
        Kind::Cpu => hues::CPU,
        Kind::Memory => hues::MEMORY,
        Kind::Gpu => hues::GPU,
        Kind::Disks => hues::DISKS,
        Kind::Network => hues::NETWORK,
        Kind::Sensors => hues::SENSORS,
        Kind::Power => hues::POWER,
        Kind::Battery => hues::BATTERY,
    }
}

/// The colour of line `line` of `kind`'s graph `item` (its first, or a
/// second card, disk or core), as the tooltip and the sidebar colour the
/// same reading.
pub(super) fn color(theme: &Theme, kind: Kind, item: usize, line: usize) -> u32 {
    hues::of(theme, hue(kind), item, line)
}

/// The colour of line `index` in `chart`, giving the mirrored GPU half its
/// own GPU hue so it matches the sidebar and tooltip.
fn line_color(theme: &Theme, kind: Kind, item: usize, index: usize, chart: &Chart) -> u32 {
    if kind == Kind::Cpu && chart.form == Form::Mirrored && index == 1 {
        color(theme, Kind::Gpu, 0, 0)
    } else {
        color(theme, kind, item, index)
    }
}

/// A chart's lines in one graph taking the spare height: its newest
/// reading large in the corner with the span's lowest and highest under
/// it, and, with the pointer over it, the time and readings there.
fn main_graph(parts: &Parts, kind: Kind, chart: &Chart) -> Div {
    let look = parts.look;
    let theme = look.theme;
    let name = parts.slot.selector(&key("graph", kind));
    let hover_key = SharedString::from(name.clone());
    let lines: Vec<(Values, u32)> = chart
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            (
                Values::Gaps(line.values.clone()),
                line_color(theme, kind, 0, index, chart),
            )
        })
        .collect();
    let mode = match chart.form {
        Form::Lines => graph::Mode::Lines,
        Form::Stacked => graph::Mode::Stacked,
        Form::Mirrored => graph::Mode::Mirrored,
    };
    let mirrored = chart.form == Form::Mirrored && chart.lines.len() >= 2;
    let badge_bg = Hsla::from(rgb(theme.surface)).opacity(0.90);
    let overlays = if mirrored {
        let upper = &chart.lines[0];
        let lower = &chart.lines[1];
        let split_selector = parts.slot.selector(&key("split", kind));
        let split_text = fl!(
            "system-monitor-split-label",
            upper = words::label(&upper.label),
            lower = words::label(&lower.label)
        );
        let mut items = vec![
            div()
                .absolute()
                .top_0()
                .right_0()
                .px_1()
                .rounded(px(2.))
                .bg(badge_bg)
                .child(
                    look.mono(value(upper))
                        .text_size(px(look.ui.size + 3.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(line_color(theme, kind, 0, 0, chart))),
                ),
            div()
                .debug_selector(move || split_selector.clone())
                .absolute()
                .top(relative(0.5))
                .mt(px(-7.))
                .left_1()
                .px_1()
                .rounded(px(2.))
                .bg(rgb(theme.surface))
                .whitespace_nowrap()
                .text_size(px((look.ui.size - 2.).max(9.)))
                .text_color(rgb(theme.subtext()))
                .child(split_text),
            div()
                .absolute()
                .bottom_0()
                .right_0()
                .px_1()
                .rounded(px(2.))
                .bg(badge_bg)
                .child(
                    look.mono(value(lower))
                        .text_size(px(look.ui.size + 3.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(line_color(theme, kind, 0, 1, chart))),
                ),
        ];
        if chart.unit == Unit::Percent {
            let cap = format::value(chart.ceiling, chart.unit);
            let upper_scale = parts.slot.selector(&key("scale-upper", kind));
            let lower_scale = parts.slot.selector(&key("scale-lower", kind));
            items.push(
                div()
                    .debug_selector(move || upper_scale.clone())
                    .absolute()
                    .top_0()
                    .left_1()
                    .px_1()
                    .rounded(px(2.))
                    .bg(badge_bg)
                    .child(
                        look.mono(cap.clone())
                            .text_size(look.small())
                            .text_color(rgb(theme.subtext())),
                    ),
            );
            items.push(
                div()
                    .debug_selector(move || lower_scale.clone())
                    .absolute()
                    .bottom_0()
                    .left_1()
                    .px_1()
                    .rounded(px(2.))
                    .bg(badge_bg)
                    .child(
                        look.mono(cap)
                            .text_size(look.small())
                            .text_color(rgb(theme.subtext())),
                    ),
            );
        }
        items
    } else {
        chart
            .total
            .as_ref()
            .or(chart.lines.first())
            .map(|first| {
                let range = if chart.unit == Unit::Percent {
                    Some(fl!(
                        "system-monitor-graph-range",
                        low = format::value(0., chart.unit),
                        high = format::value(chart.ceiling, chart.unit)
                    ))
                } else {
                    Values::Gaps(first.values.clone())
                        .range()
                        .map(|(low, high)| {
                            fl!(
                                "system-monitor-graph-range",
                                low = format::value(low, first.unit),
                                high = format::value(high, first.unit)
                            )
                        })
                };
                let range_selector = parts.slot.selector(&key("range", kind));
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .px_1()
                    .py(px(1.))
                    .rounded(px(3.))
                    .bg(badge_bg)
                    .flex()
                    .flex_col()
                    .items_end()
                    .child(
                        look.mono(value(first))
                            .text_size(px(look.ui.size + 3.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(color(theme, kind, 0, 0))),
                    )
                    .children(range.map(|range| {
                        look.mono(range)
                            .debug_selector(move || range_selector.clone())
                            .text_size(look.small())
                            .text_color(rgb(theme.subtext()))
                    }))
            })
            .into_iter()
            .collect()
    };
    let hovered = parts
        .hover
        .borrow()
        .as_ref()
        .filter(|hovered| hovered.key == hover_key)
        .map(|hovered| hovered.at);
    let readout = hovered.map(|at| readout(parts, kind, chart, at));
    div()
        .debug_selector(move || name.clone())
        .relative()
        .w_full()
        .flex_1()
        .min_h(px(MIN_GRAPH))
        .child(
            graph::graph(
                lines,
                chart.ceiling,
                theme,
                graph::Style {
                    grid: true,
                    mode,
                    floor: chart.floor,
                    timeline: Some(parts.charts.timeline()),
                    hover: Some((parts.hover.clone(), hover_key)),
                },
            )
            .size_full(),
        )
        .children(overlays)
        .children(readout)
}

/// Relative age label for a hovered timestamp against `now`.
pub(super) fn hover_age(now: i64, point_time: Option<i64>) -> String {
    let back = point_time.map_or(0, |time| now.saturating_sub(time).max(0) as u64);
    if back == 0 {
        fl!("system-monitor-graph-now")
    } else {
        fl!(
            "system-monitor-graph-ago",
            span = crate::system_load::uptime(back)
        )
    }
}

/// The time and every line's reading where the pointer is, `at` across.
fn readout(parts: &Parts, kind: Kind, chart: &Chart, at: f32) -> Div {
    let look = parts.look;
    let theme = look.theme;
    let count = chart
        .lines
        .iter()
        .map(|line| line.values.len())
        .max()
        .unwrap_or(0);
    let timeline = parts.charts.timeline();
    let index = timeline.index_at(at, count);
    let when = hover_age(parts.now, timeline.time_at(at, parts.charts.step));
    let place = div().absolute().bottom_0();
    let place = if at > 0.5 {
        place.right(relative(1. - at))
    } else {
        place.left(relative(at))
    };
    let stacked_total = (chart.form == Form::Stacked && chart.lines.len() > 1)
        .then_some(chart.total.as_ref())
        .flatten()
        .map(|total| {
            let reading = index.and_then(|i| total.values.get(i).copied().flatten());
            div()
                .flex()
                .items_center()
                .gap_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .text_color(rgb(theme.subtext()))
                        .child(words::label(&total.label)),
                )
                .child(look.mono(match reading {
                    Some(reading) => format::value(reading, total.unit),
                    None => fl!("system-monitor-none"),
                }))
        });
    place
        .debug_selector(|| "system-monitor-readout".to_owned()) // i18n: data
        .mx_2()
        .px_1()
        .rounded(px(crate::config::corners::CONTROL))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.active))
        .text_size(look.small())
        .flex()
        .flex_col()
        .child(div().text_color(rgb(theme.muted)).child(when))
        .children(stacked_total)
        .children(chart.lines.iter().enumerate().map(|(line_index, line)| {
            let reading = index.and_then(|i| line.values.get(i).copied().flatten());
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(line_color(theme, kind, 0, line_index, chart))),
                )
                .child(
                    div()
                        .text_color(rgb(theme.subtext()))
                        .child(words::label(&line.label)),
                )
                .child(look.mono(match reading {
                    Some(reading) => format::value(reading, line.unit),
                    None => fl!("system-monitor-none"),
                }))
        }))
}

/// A chart's legend: each line's color, name and newest reading, then the
/// readings it does not draw.
fn legend(look: &Look, kind: Kind, item: usize, chart: &Chart) -> Vec<Div> {
    let theme = look.theme;
    chart
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| (Some(line_color(theme, kind, item, index, chart)), line))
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
fn inline(parts: &Parts, kind: Kind, item: usize, chart: &Chart) -> Div {
    let look = parts.look;
    let theme = look.theme;
    let color = color(theme, kind, item, 0);
    let timeline = parts.charts.timeline();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .h(px(CORE_ROW))
        .child(
            div()
                .flex_none()
                .min_w(px(LABEL_WIDTH))
                .whitespace_nowrap()
                .text_color(rgb(theme.subtext()))
                .child(words::title(&chart.title)),
        )
        .children(
            chart
                .lines
                .first()
                .map(|line| spark(look, line, color, Some(timeline)).flex_1()),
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
        .child(div().flex_none().w(px(LABEL_WIDTH)).child(elide::mono(
            look,
            &fs.mount,
            (LABEL_WIDTH / elide::mono_char(look)).floor() as usize,
            ElementId::from(SharedString::from(format!(
                "system-monitor-mount-{}",
                fs.mount
            ))), // i18n: data
        )))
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

/// A line's small graph, scaled to its unit's ceiling or signed bounds
/// around its own readings.
fn spark(look: &Look, line: &Shaped, color: u32, timeline: Option<Timeline>) -> Div {
    let values = Values::Gaps(line.values.clone());
    let (floor, ceiling) = match line.unit.ceiling() {
        Some(ceiling) => (0., ceiling),
        None => {
            let (low, high) = values.range().unwrap_or((0., 0.));
            plot::signed_bounds(low, high)
        }
    };
    div().min_w(px(24.)).h(px(SPARK_HEIGHT)).child(
        graph::graph(
            vec![(values, color)],
            ceiling,
            look.theme,
            graph::Style {
                grid: false,
                mode: graph::Mode::Lines,
                floor,
                timeline,
                hover: None,
            },
        )
        .size_full(),
    )
}

/// A line's newest reading.
fn value(line: &Shaped) -> String {
    match line.latest {
        Some(value) => format::value(value, line.unit),
        None => fl!("system-monitor-none"),
    }
}

/// The energy the span used over measured intervals and, with a price in
/// bedside's config, what it cost; incomplete coverage is called out.
fn energy_line(look: &Look, energy: Energy, glance: &Glance) -> Div {
    let price = glance.info.num("price_per_kwh"); // i18n: data
    let currency = glance.info.get("currency").unwrap_or_default(); // i18n: data
    let span = crate::system_load::uptime(energy.span);
    let formatted = format::energy(energy.watt_hours);
    let text = if energy.partial() {
        let measured = crate::system_load::uptime(energy.measured);
        match price {
            Some(price) => fl!(
                "system-monitor-energy-cost-partial",
                energy = formatted,
                measured = measured,
                span = span,
                cost = format!("{currency}{:.2}", energy.watt_hours / 1000. * price)
            ),
            None => fl!(
                "system-monitor-energy-partial",
                energy = formatted,
                measured = measured,
                span = span
            ),
        }
    } else {
        match price {
            Some(price) => fl!(
                "system-monitor-energy-cost",
                energy = formatted,
                span = span,
                cost = format!("{currency}{:.2}", energy.watt_hours / 1000. * price)
            ),
            None => fl!("system-monitor-energy", energy = formatted, span = span),
        }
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
