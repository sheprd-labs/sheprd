//! The Sensors panel's body: [`sensors::layout`] drawn in the panel's
//! room, a column per 24 characters as bedside's sensors box, each line a
//! group header (with how many readings did not fit and, for
//! temperatures, the hottest) or a reading's name and value, coloured as
//! bedside colours them. The panel measures itself as it paints; the
//! layout is made once per answer and room.
// i18n: migrated

use super::{
    elide,
    panels::CORE_ROW,
    sensors::{self, Entry, Layout, Line, Shade},
};
use crate::{
    config::{Theme, mix},
    devices_overview::Look,
    i18n::fl,
};
use gpui::{prelude::*, *};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// The fewest characters a column takes, as bedside's sensors box.
const MIN_COLUMN: f32 = 24.;
/// The room assumed before the panel is first drawn.
const FIRST_ROOM: Size<Pixels> = Size {
    width: px(480.),
    height: px(150.),
};

/// The panel's room when last drawn.
pub(crate) type Room = Rc<Cell<Option<Size<Pixels>>>>;

/// A layout by the answer it was made from, its columns and lines.
/// Retaining the `Arc<[Entry]>` keeps its allocation live so a newer answer
/// cannot reuse its address and hit a stale layout.
type Laid = Option<(Arc<[Entry]>, usize, usize, Rc<Layout>)>;

thread_local! {
    /// The last layout made.
    static LAID: RefCell<Laid> = const { RefCell::new(None) };
}

/// The columns and lines `room` holds for characters `char_width` wide.
pub(crate) fn grid(room: Size<Pixels>, char_width: f32) -> (usize, usize) {
    let width = f32::from(room.width);
    let columns = (width / (MIN_COLUMN * char_width.max(1.))).floor() as usize;
    let lines = (f32::from(room.height) / CORE_ROW).floor() as usize;
    (columns.clamp(1, 6), lines)
}

pub(crate) fn laid(entries: &Arc<[Entry]>, columns: usize, lines: usize) -> Rc<Layout> {
    LAID.with(|laid| {
        let mut laid = laid.borrow_mut();
        if let Some((cached_entries, cached_columns, cached_lines, layout)) = laid.as_ref()
            && Arc::ptr_eq(cached_entries, entries)
            && (*cached_columns, *cached_lines) == (columns, lines)
        {
            return layout.clone();
        }
        let layout = Rc::new(sensors::layout(entries, columns, lines));
        *laid = Some((entries.clone(), columns, lines, layout.clone()));
        layout
    })
}

/// A reading's colour: temperatures from blue through to pink at 100 °C,
/// readings with a top from green through yellow to red, as bedside's.
pub(crate) fn color(theme: &Theme, shade: Shade) -> u32 {
    let ink = |slot: usize| theme.ink(theme.palette[slot]);
    let blend = |from: u32, middle: u32, to: u32, at: f32| {
        let at = at.clamp(0., 1.);
        if at < 0.5 {
            mix(from, middle, (at * 200.) as u32)
        } else {
            mix(middle, to, ((at - 0.5) * 200.) as u32)
        }
    };
    match shade {
        Shade::Plain => theme.foreground,
        Shade::Missing => theme.muted,
        Shade::Heat(at) => blend(ink(4), ink(12), ink(5), at),
        Shade::Share(at) => blend(ink(2), ink(3), ink(1), at),
    }
}

/// The body: the readings in columns, or why there are none.
pub(super) fn body(look: &Look, entries: Option<&Arc<[Entry]>>, room: &Room) -> Div {
    let theme = look.theme;
    let measured = room.clone();
    let measure = canvas(
        move |bounds, window, _| {
            if measured.get() != Some(bounds.size) {
                measured.set(Some(bounds.size));
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    let frame = div()
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .text_size(look.small())
        .child(measure);
    let Some(entries) = entries else {
        return frame.child(
            div()
                .text_color(rgb(theme.muted))
                .child(fl!("system-monitor-reading")),
        );
    };
    if entries.is_empty() {
        return frame.child(
            div()
                .text_color(rgb(theme.muted))
                .child(fl!("system-monitor-sensors-none")),
        );
    }
    let char_width = elide::mono_char(look);
    let room = room.get().unwrap_or(FIRST_ROOM);
    let (columns, lines) = grid(room, char_width);
    let layout = laid(entries, columns, lines);
    let column_chars = (f32::from(room.width) / columns as f32 / char_width).floor() as usize;
    frame.child(
        div()
            .debug_selector(|| "system-monitor-sensors".to_owned()) // i18n: data
            .size_full()
            .flex()
            .gap_3()
            .children(layout.columns.iter().enumerate().map(|(column, rows)| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(rows.iter().enumerate().map(|(row, line)| {
                        let id = ElementId::from(SharedString::from(format!(
                            "system-monitor-sensor-{column}-{row}" // i18n: data
                        )));
                        line_element(look, entries, &layout, line, column_chars, id)
                    }))
            })),
    )
}

/// One line: a header, a reading or a group's summary.
fn line_element(
    look: &Look,
    entries: &[Entry],
    layout: &Layout,
    line: &Line,
    chars: usize,
    id: ElementId,
) -> Div {
    let theme = look.theme;
    let base = div()
        .h(px(CORE_ROW))
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap_1()
        .overflow_hidden();
    match line {
        Line::Header { group, hidden } => {
            let Some(group) = layout.groups.get(*group) else {
                return base;
            };
            base.child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.foreground))
                    .child(sensors::group_name(&group.name)),
            )
            .children(
                sensors::more_text(group, *hidden)
                    .map(|more| look.mono(more).flex_none().text_color(rgb(theme.muted))),
            )
        }
        Line::Reading { entry } => {
            let Some(entry) = entries.get(*entry) else {
                return base;
            };
            let value = sensors::value_text(entry);
            let room = chars.saturating_sub(value.chars().count() + 2);
            base.child(
                div()
                    .min_w_0()
                    .text_color(rgb(theme.subtext()))
                    .child(elide::mono(look, &entry.label, room, id)),
            )
            .child(
                look.mono(value)
                    .flex_none()
                    .text_color(rgb(color(theme, sensors::shade(entry)))),
            )
        }
        Line::Summary { group, best } => {
            let Some(group) = layout.groups.get(*group) else {
                return base;
            };
            base.child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(sensors::group_name(&group.name)),
                    )
                    .child(
                        look.mono(group.count.to_string())
                            .text_color(rgb(theme.muted)),
                    ),
            )
            .children(best.and_then(|best| entries.get(best)).map(|entry| {
                look.mono(sensors::value_text(entry))
                    .flex_none()
                    .text_color(rgb(color(theme, sensors::shade(entry))))
            }))
        }
    }
}
