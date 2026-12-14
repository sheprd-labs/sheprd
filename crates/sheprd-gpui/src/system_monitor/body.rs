//! A bedside host's panels placed for the tab's size (`layout`): the grid
//! that fills a wide tab, pairs in a medium one, one column in a narrow
//! one. Values never move a panel; a part the host does not report leaves
//! its room to the others.

use super::{
    Page, Span,
    catalog::Kind,
    charts::Section,
    feed::Part,
    layout::{self, Mode},
    panels::{self, Parts},
    summary::Summary,
    tables,
};
use crate::{
    SheprdWindow,
    browser::{Slot, TabId},
    devices_overview::Look,
    i18n::fl,
};
use gpui::{prelude::*, *};

/// A bedside host's page below its header, for a tab `size` big.
pub(super) fn bedside_body(
    look: &Look,
    page: &Page,
    size: Size<Pixels>,
    slot: Slot,
    id: TabId,
    cx: &mut Context<SheprdWindow>,
) -> Div {
    let data = &page.data;
    let Some(glance) = &data.glance else {
        return div();
    };
    let summary = Summary::of(glance);
    let energy = data
        .catalog()
        .and_then(|catalog| data.charts.energy(catalog));
    let parts = Parts {
        look,
        slot,
        charts: &data.charts,
        summary: &summary,
        glance,
        energy,
        sensors: data.sensors.as_ref(),
        sensors_room: &page.sensors_room,
        hover: &page.hover,
    };
    let mode = layout::mode(f32::from(size.width));
    // The list's width, which its last column's names are cut to.
    let list_width = match mode {
        Mode::Grid => f32::from(size.width) * (1. - layout::LEFT_SHARE),
        _ => f32::from(size.width),
    };
    let list = tables::list_panel(
        look,
        page,
        &glance.info,
        tables::Room {
            narrow: mode == Mode::Column,
            width: list_width,
        },
        slot,
        id,
        cx,
    );
    let shaped = data.has(page.span);
    let notes = div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_none()
        .when(data.unlinked, |notes| {
            notes.child(note(look, fl!("system-monitor-unlinked")))
        })
        .when(!shaped, |notes| {
            notes.child(note(
                look,
                reading(data.errors.get(&Part::History), page.span),
            ))
        });
    let panels = Panels {
        parts: &parts,
        shaped,
    };
    match mode {
        Mode::Grid => panels.grid(f32::from(size.height), list, notes),
        Mode::Pairs => panels.pairs(list, notes),
        Mode::Column => panels.column(list, notes),
    }
}

struct Panels<'a> {
    parts: &'a Parts<'a>,
    /// Whether the span's graphs are read; until then only the notes and
    /// the list show.
    shaped: bool,
}

impl Panels<'_> {
    fn section(&self, kind: Kind) -> Option<&Section> {
        self.shaped
            .then(|| self.parts.charts.section(kind))
            .flatten()
    }

    /// `kind`'s panel, unfolded: CPU brings the GPU along (mirrored below it),
    /// power brings the battery along, and either partner stands in alone if
    /// the host reports only it.
    fn panel(&self, kind: Kind, core_height: f32) -> Option<Div> {
        let parts = self.parts;
        match kind {
            Kind::Cpu => match (self.section(Kind::Cpu), self.section(Kind::Gpu)) {
                (Some(cpu), gpu) => Some(panels::cpu(parts, cpu, gpu, core_height)),
                (None, Some(gpu)) => Some(panels::section(parts, gpu, None)),
                (None, None) => None,
            },
            Kind::Power => match (self.section(Kind::Power), self.section(Kind::Battery)) {
                (Some(power), battery) => Some(panels::section(parts, power, battery)),
                (None, Some(battery)) => Some(panels::section(parts, battery, None)),
                (None, None) => None,
            },
            Kind::Gpu | Kind::Battery => None,
            _ => Some(panels::section(parts, self.section(kind)?, None)),
        }
    }

    /// `kind`'s panel as `mode` wants it: unfolded, or its title line.
    fn placed(&self, kind: Kind, mode: Mode, height: f32) -> Option<Div> {
        if layout::unfolded(kind, mode) {
            return self
                .panel(kind, height - panels::CHROME)
                .map(|panel| panel.h(px(height)));
        }
        let shown = match kind {
            Kind::Cpu => self.section(Kind::Cpu).or(self.section(Kind::Gpu)),
            Kind::Power => self.section(Kind::Power).or(self.section(Kind::Battery)),
            _ => self.section(kind),
        };
        shown.map(|_| panels::folded(self.parts, kind))
    }

    /// The grid: CPU (with GPU) over the memory, disks and network band over
    /// the power and sensors band, and the list on the right at full height,
    /// filling a tab `height` high (or taller, then scrolling).
    fn grid(&self, height: f32, list: Option<Div>, notes: Div) -> Div {
        let body = layout::grid_height(height) - 8.;
        let [cpu_weight, middle_weight, bottom_weight] = layout::BAND_WEIGHTS;
        let core_height = body * cpu_weight / 100. - panels::CHROME;
        let band = |kinds: &[Kind], weight: f32| {
            let panels: Vec<Div> = kinds
                .iter()
                .copied()
                .filter_map(|kind| {
                    // The sensors flow into columns, as many as they get.
                    let share = if kind == Kind::Sensors { 1.5 } else { 1. };
                    self.panel(kind, core_height)
                        .map(|panel| grow(panel, share))
                })
                .collect();
            (!panels.is_empty()).then(|| grow(div().flex().gap_2().children(panels), weight))
        };
        let cpu = self
            .panel(Kind::Cpu, core_height)
            .map(|panel| grow(panel, cpu_weight));
        let left = div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(notes)
            .children(cpu)
            .children(band(&layout::MIDDLE, middle_weight))
            .children(band(&layout::BOTTOM, bottom_weight));
        let has_list = list.is_some();
        div()
            .flex()
            .gap_2()
            .h(px(body))
            .child(grow(left, if has_list { layout::LEFT_SHARE } else { 1. }))
            .children(list.map(|list| grow(list, 1. - layout::LEFT_SHARE)))
    }

    /// CPU across, the others two by two, then the list across.
    fn pairs(&self, list: Option<Div>, notes: Div) -> Div {
        let height = layout::PANEL_HEIGHT;
        let placed: Vec<Div> = layout::PRIORITY
            .into_iter()
            .filter_map(|kind| self.placed(kind, Mode::Pairs, height))
            .collect();
        let mut rows = Vec::new();
        let mut placed = placed.into_iter();
        while let Some(first) = placed.next() {
            let second = placed.next();
            rows.push(
                div()
                    .flex()
                    .gap_2()
                    .child(grow(first, 1.))
                    .children(second.map(|second| grow(second, 1.))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(notes)
            .children(self.placed(Kind::Cpu, Mode::Pairs, height))
            .children(rows)
            .children(list.map(|list| list.h(px(layout::LIST_HEIGHT))))
    }

    /// One column: CPU, memory and network unfolded, the rest folded to
    /// their title lines, then the list.
    fn column(&self, list: Option<Div>, notes: Div) -> Div {
        let height = layout::PANEL_HEIGHT;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(notes)
            .children(self.placed(Kind::Cpu, Mode::Column, height))
            .children(
                layout::PRIORITY
                    .into_iter()
                    .filter_map(|kind| self.placed(kind, Mode::Column, height)),
            )
            .children(list.map(|list| list.h(px(layout::LIST_HEIGHT))))
    }
}

/// `div` growing by `weight` from nothing, so siblings split the room by
/// their weights.
fn grow(mut div: Div, weight: f32) -> Div {
    let style = div.style();
    style.flex_grow = Some(weight);
    style.flex_shrink = Some(1.);
    style.flex_basis = Some(relative(0.).into());
    div.min_w_0().min_h_0()
}

/// "Reading…", or why the last answer failed.
fn reading(error: Option<&String>, span: Span) -> String {
    match error {
        Some(error) => fl!("system-monitor-failed", error = error.as_str()),
        None => fl!("system-monitor-reading-span", span = span.label()),
    }
}

fn note(look: &Look, text: String) -> Div {
    div()
        .text_size(look.small())
        .text_color(rgb(look.theme.subtext()))
        .child(text)
}
