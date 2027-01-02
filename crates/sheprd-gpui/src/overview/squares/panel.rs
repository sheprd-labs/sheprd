//! The list over the squares: the agents that call, then those at work,
//! each with its last two hours in five-minute squares.
// i18n: migrated

use super::{Phase, Square, view};
use crate::{
    SheprdWindow,
    config::{Theme, corners, mix},
    devices_overview::{
        history::{Counts, STEP, STEPS},
        padded,
    },
    direction::Logical,
    i18n::fl,
    overview::elapsed,
};
use gpui::{prelude::*, *};
use std::time::SystemTime;

/// Minutes, as the history steps, in one square.
const SPAN: usize = 5;
const CELLS: usize = STEPS / SPAN;
const CELL: f32 = 8.;
const CELL_GAP: f32 = 2.;
const CELL_HEIGHT: f32 = 12.;
const WIDTH: f32 = 700.;
const HEIGHT: f32 = 380.;
/// What the list keeps clear of the window's edges.
pub(super) const MARGIN: f32 = 8.;
/// Its heading, footer, and the bar below it, in a short window.
const CHROME: f32 = 120.;

/// Five minutes of an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cell {
    Empty,
    /// How many of its minutes it worked.
    Worked(usize),
    Finished,
    Waited,
}

impl Cell {
    /// Its color's place in [`shades`].
    pub(super) fn shade(self) -> usize {
        match self {
            Self::Empty => 0,
            Self::Worked(minutes) => minutes.clamp(1, SPAN),
            Self::Finished => SPAN + 1,
            Self::Waited => SPAN + 2,
        }
    }
}

/// Every color a cell can have.
pub(super) fn shades(theme: &Theme) -> [u32; SPAN + 3] {
    let working = view::color(Phase::Working, theme);
    std::array::from_fn(|shade| match shade {
        0 => mix(theme.surface, theme.foreground, 8),
        minutes if minutes <= SPAN => mix(theme.surface, working, (30 + 70 * minutes / SPAN) as _),
        shade if shade == SPAN + 1 => view::color(Phase::Finished, theme),
        _ => view::color(Phase::Needs, theme),
    })
}

/// An agent's two hours, oldest first, from its per-minute counts. One that
/// finished `idle_minutes` ago is marked since then.
pub(super) fn cells(
    lane: Vec<Option<Counts>>,
    phase: Phase,
    idle_minutes: Option<usize>,
) -> Vec<Cell> {
    let steps = padded(lane);
    let steps = &steps[steps.len().saturating_sub(STEPS)..];
    let mut cells: Vec<Cell> = steps
        .chunks(SPAN)
        .map(|minutes| {
            let counts = || minutes.iter().flatten().flatten();
            if counts().any(|counts| counts.blocked > 0) {
                return Cell::Waited;
            }
            match counts().filter(|counts| counts.working > 0).count() {
                0 => Cell::Empty,
                worked => Cell::Worked(worked),
            }
        })
        .collect();
    // Where it stands now shows even when it just got there.
    if let Some(last) = cells.last_mut() {
        match phase {
            Phase::Needs => *last = Cell::Waited,
            Phase::Finished => *last = Cell::Finished,
            Phase::Working if *last == Cell::Empty => *last = Cell::Worked(1),
            Phase::Working | Phase::Idle => {}
        }
    }
    if phase == Phase::Finished {
        let since = idle_minutes.unwrap_or(0) / SPAN;
        for cell in cells.iter_mut().rev().take(since.min(CELLS)) {
            if *cell == Cell::Empty {
                *cell = Cell::Finished;
            }
        }
    }
    cells
}

impl SheprdWindow {
    /// The agents the list has, those that call first.
    pub(super) fn squares_listed(&self) -> Vec<&Square> {
        let squares = &self.overview.squares;
        let mut listed = squares.waiting();
        let of = |phase| squares.squares.iter().filter(move |s| s.phase == phase);
        listed.extend(of(Phase::Finished));
        listed.extend(of(Phase::Working));
        listed
    }

    /// How `square`'s agent stands, in words, and its last two hours.
    pub(super) fn square_hours(&self, square: &Square, now: SystemTime) -> (String, Vec<Cell>) {
        let since = square.row.since;
        let state = match (square.phase, since.map(|since| elapsed(since, now))) {
            (Phase::Needs, Some(since)) => fl!("squares-needs-since", since = since),
            (Phase::Finished, Some(since)) => fl!("squares-finished-since", since = since),
            (Phase::Needs, None) => fl!("squares-needs"),
            (Phase::Finished, None) => fl!("squares-finished"),
            (Phase::Working, _) => fl!("squares-working"),
            (Phase::Idle, _) => fl!("squares-idle"),
        };
        let idle_minutes = since
            .and_then(|since| now.duration_since(since).ok())
            .and_then(|idle| usize::try_from(idle.as_secs() / STEP.as_secs()).ok());
        let lane = self.overview.squares.history.lane(&square.pick.selector());
        (state, cells(lane, square.phase, idle_minutes))
    }

    pub(super) fn squares_list(
        &self,
        window: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = &self.theme;
        let squares = &self.overview.squares;
        let idle = squares.count(Phase::Idle);
        let now = SystemTime::now();
        let rows: Vec<_> = self
            .squares_listed()
            .into_iter()
            .enumerate()
            .map(|(index, square)| self.squares_row(index, square, now, cx))
            .collect();
        div()
            .id("squares-list")
            .debug_selector(|| "squares-list".into())
            .occlude()
            .relative()
            .children(self.overlay_probe(crate::browser::Overlay::Agents))
            .mb_1()
            .w(px(WIDTH).min(window.width - px(MARGIN * 2.)))
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded(px(corners::PANEL))
            .border_1()
            .border_color(rgb(theme.active))
            .bg(rgb(theme.surface))
            .text_color(rgb(theme.foreground))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_squares(cx);
            }))
            .child(
                div()
                    .px_1()
                    .row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(fl!("squares-title")),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme.subtext()))
                            .child(fl!("squares-span")),
                    ),
            )
            .child(
                div()
                    .id("squares-list-rows")
                    .flex()
                    .flex_col()
                    .max_h(px(HEIGHT).min(window.height - px(CHROME)))
                    .track_scroll(&squares.scroll)
                    .overflow_y_scroll()
                    .children(rows),
            )
            .when(idle > 0, |list| {
                list.child(
                    div()
                        .px_1()
                        .text_color(rgb(theme.subtext()))
                        .child(fl!("squares-count-idle", count = idle)),
                )
            })
    }

    fn squares_row(
        &self,
        index: usize,
        square: &Square,
        now: SystemTime,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = &self.theme;
        let row = &square.row;
        let (state, cells) = self.square_hours(square, now);
        let pick = square.pick.clone();
        div()
            .id(("squares-row", index))
            .debug_selector(move || format!("squares-row-{index}"))
            .role(Role::Button)
            .aria_label(fl!(
                "squares-hint",
                agent = row.title.as_str(),
                host = row.host.as_str(),
                state = state.clone()
            ))
            .row()
            .items_center()
            .gap_2()
            .px_1()
            .py(px(4.))
            .rounded(px(corners::CONTROL))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme.active)))
            .child(div().flex_1().min_w_0().truncate().child(row.title.clone()))
            .child(
                div()
                    .flex_none()
                    .w(px(80.))
                    .truncate()
                    .text_color(rgb(theme.subtext()))
                    .child(row.host.clone()),
            )
            .child(self.squares_lane(cells))
            .child(
                div()
                    .flex_none()
                    .w(px(108.))
                    .truncate()
                    .text_color(rgb(view::color(square.phase, theme)))
                    .child(state),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open_square(&pick, window, cx)))
    }

    /// Painted as quads, so every agent's two hours stay one element each.
    fn squares_lane(&self, cells: Vec<Cell>) -> impl IntoElement {
        let theme = &self.theme;
        let shades = shades(theme);
        let colors: Vec<u32> = cells.into_iter().map(|cell| shades[cell.shade()]).collect();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for (index, color) in colors.iter().enumerate() {
                    let left = bounds.origin.x + px(index as f32 * (CELL + CELL_GAP));
                    let cell = Bounds::new(
                        point(left, bounds.origin.y),
                        size(px(CELL), px(CELL_HEIGHT)),
                    );
                    window.paint_quad(fill(cell, rgb(*color)).corner_radii(px(2.)));
                }
            },
        )
        .flex_none()
        .w(px(CELLS as f32 * (CELL + CELL_GAP) - CELL_GAP))
        .h(px(CELL_HEIGHT))
    }
}
