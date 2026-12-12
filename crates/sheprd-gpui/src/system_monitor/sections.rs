//! A bedside host's graph sections: each graph in a card with its legend
//! of newest readings, every core as a small graph of its own, the
//! filesystems under the disks, and the energy the span used under power.
//! A section the host does not report has no graphs and is not drawn.

use super::{
    catalog::{Kind, Title},
    charts::{Chart, Charts, Section},
    format::{self, Unit},
    graph,
    summary::Filesystem,
    words,
};
use crate::{browser::Slot, devices_overview::Look, i18n::fl, system_load::Glance};
use gpui::{prelude::*, *};

const GRAPH_HEIGHT: f32 = 72.;
const CORE_HEIGHT: f32 = 22.;
const CORE_WIDTH: f32 = 92.;
/// The narrowest a graph card gets before the cards wrap.
const CARD_WIDTH: f32 = 300.;

/// Every section the host reports, in order.
pub(super) fn sections(
    look: &Look,
    charts: &Charts,
    glance: &Glance,
    energy: Option<f64>,
    slot: Slot,
) -> Vec<Div> {
    charts
        .sections
        .iter()
        .map(|section| {
            let mut extra = None;
            if section.kind == Kind::Disks {
                extra = Some(filesystems(look, &super::summary::every_filesystem(glance)));
            }
            if section.kind == Kind::Power {
                extra = energy.map(|energy| energy_line(look, energy, glance, charts.reach));
            }
            section_card(look, section, extra, slot)
        })
        .collect()
}

fn section_card(look: &Look, section: &Section, extra: Option<Div>, slot: Slot) -> Div {
    let kind = section.kind;
    let selector = slot.selector(&format!("system-monitor-section-{kind:?}").to_lowercase()); // i18n: data
    let (cores, charts): (Vec<&Chart>, Vec<&Chart>) = section
        .charts
        .iter()
        .partition(|chart| chart.title == Title::Cores);
    div()
        .debug_selector(move || selector.clone())
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(words::kind(kind)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .children(charts.into_iter().map(|chart| chart_card(look, chart))),
        )
        .children(cores.into_iter().map(|chart| cores_card(look, chart)))
        .children(extra)
}

fn chart_card(look: &Look, chart: &Chart) -> Div {
    let theme = look.theme;
    let lines = chart
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| (line.values.clone(), graph::color(theme, index)))
        .collect();
    let legend = chart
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
                    color.map(|color| div().flex_none().size(px(7.)).rounded_full().bg(rgb(color))),
                )
                .child(
                    div()
                        .text_color(rgb(theme.subtext()))
                        .child(words::label(&line.label)),
                )
                .child(look.mono(match line.latest {
                    Some(value) => format::value(value, line.unit),
                    None => fl!("system-monitor-none"),
                }))
        });
    look.panel()
        .flex_1()
        .min_w(px(CARD_WIDTH))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().truncate().child(words::title(&chart.title)))
                .child(div().flex_1())
                .when(chart.unit != Unit::Percent, |row| {
                    row.child(look.mono(format::value(chart.ceiling, chart.unit)))
                }),
        )
        .child(
            graph::graph(lines, chart.ceiling, theme)
                .w_full()
                .h(px(GRAPH_HEIGHT)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x_3()
                .gap_y_1()
                .text_size(look.small())
                .children(legend),
        )
}

/// Every core as a small graph, labelled with its number and newest share.
fn cores_card(look: &Look, chart: &Chart) -> Div {
    let theme = look.theme;
    look.panel()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(words::title(&chart.title))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(chart.lines.iter().enumerate().map(|(core, line)| {
                    let color = crate::system_load::severity(
                        line.latest.unwrap_or(0.),
                        crate::system_load::CPU_WARN,
                        theme,
                        graph::color(theme, 0),
                    );
                    div()
                        .w(px(CORE_WIDTH))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .text_size(look.small())
                                .child(look.mono(core.to_string()))
                                .child(div().flex_1())
                                .child(look.mono(match line.latest {
                                    Some(value) => format::value(value, Unit::Percent),
                                    None => fl!("system-monitor-none"),
                                })),
                        )
                        .child(
                            graph::graph(vec![(line.values.clone(), color)], 100., theme)
                                .w_full()
                                .h(px(CORE_HEIGHT)),
                        )
                })),
        )
}

/// Each filesystem's mount, free space and a meter of its use.
fn filesystems(look: &Look, filesystems: &[Filesystem]) -> Div {
    let theme = look.theme;
    look.panel()
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(fl!("system-monitor-filesystems"))
        .children(filesystems.iter().map(|fs| {
            let used = fs.used_percent();
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(160.))
                        .truncate()
                        .child(look.mono(fs.mount.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(6.))
                        .rounded_full()
                        .bg(rgb(theme.active))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(used / 100.))
                                .rounded_full()
                                .bg(rgb(crate::system_load::severity(
                                    used,
                                    crate::system_load::DISK_WARN,
                                    theme,
                                    theme.muted,
                                ))),
                        ),
                )
                .child(look.mono(fl!(
                    "system-monitor-filesystem-free",
                    free = format::value(fs.available, Unit::Mib),
                    size = format::value(fs.size, Unit::Mib)
                )))
        }))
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
    div().text_color(rgb(look.theme.subtext())).child(text)
}
