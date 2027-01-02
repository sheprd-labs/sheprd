//! The squares for a host's layout, where a plugin draws them, the line and
//! the list: what it reads (`app.sheprd_agents`) and what it asks back.
//!
//! What an agent asks is not in it, only that one does. The question and its
//! answers stay the window's own piece (`Region::AgentQuestion`), which the
//! shell places: an answer can allow a command, so no plugin sees or sends one.
// i18n: migrated

use super::{Line, Phase, Square, panel, view};
use crate::{SheprdWindow, i18n::fl};
use gpui::{Bounds, Context, IntoElement, Window, point, px, size};
use serde_json::{Value, json};
use std::time::SystemTime;

/// The most rows the list names, those that need the user first. What a
/// provider publishes has a limit, past which the layout would hear nothing.
const ROWS: usize = 100;
/// The width and height a list may take; `docs/plugins.md` says so.
const LIST_ROOM: (f32, f32) = (720., 480.);

/// What the plugin asks of the window. An agent is named by the key its
/// square came with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentsAction {
    /// The pointer is on the line, which then keeps its agent, or left it.
    Hold(bool),
    /// Opens the list, or closes it.
    List(bool),
    /// Steps the line to the agent waiting after this one.
    Next(String),
    /// Shows this agent.
    Open(String),
}

fn name(phase: Phase) -> &'static str {
    match phase {
        Phase::Idle => "idle",
        Phase::Working => "working",
        Phase::Finished => "finished",
        Phase::Needs => "needs",
    }
}

fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

impl Line {
    /// Whether the window draws it: a question, or the answer just given.
    pub(super) fn is_question(&self) -> bool {
        matches!(
            self,
            Self::Needs { request, given, .. } if request.is_some() || given.is_some()
        )
    }
}

impl SheprdWindow {
    /// How wide a host's status bar is: it starts where the sidebar ends.
    pub(super) fn hosted_bar(&self) -> gpui::Pixels {
        let column = self.sidebar_column_width(self.viewport_width);
        px((self.viewport_width - column.unwrap_or(0.)).max(0.))
    }

    /// Where a plugin's list shows, above the bar from its start, so the pages
    /// it reaches hide as they do for the window's own. Laid out in the
    /// question's place, which is in the bar.
    pub(crate) fn hosted_list_probe(&self) -> Option<impl IntoElement + use<>> {
        let left = px(self.viewport_width) - self.hosted_bar();
        let width = self.hosted_bar().min(px(LIST_ROOM.0));
        self.squares_open().then(|| {
            self.overlay_probe_at(crate::browser::Overlay::Agents, move |place| {
                let height = place.top().min(px(LIST_ROOM.1)).max(px(0.));
                Bounds::new(point(left, place.top() - height), size(width, height))
            })
        })?
    }

    /// What the plugin draws, and nothing a view could not show.
    pub(crate) fn hosted_squares(&self) -> Value {
        if !self.squares_on() {
            return json!({ "shown": false });
        }
        let squares = &self.overview.squares;
        let theme = &self.theme;
        let bar = self.hosted_bar();
        let folded = self.squares_fold(bar);
        let mut before = None;
        // Folded, only their counts show, so a big fleet stays small to tell.
        let drawn: Vec<Value> = squares
            .squares
            .iter()
            .filter(|_| !folded)
            .map(|square| {
                let host = square.row.endpoint.as_str();
                let called = squares
                    .news
                    .as_ref()
                    .is_some_and(|(pick, _)| *pick == square.pick);
                json!({
                    "key": square.pick.selector(),
                    "phase": name(square.phase),
                    "apart": before.replace(host).is_some_and(|before| before != host),
                    "called": called,
                    "hint": self.square_words(square),
                })
            })
            .collect();
        let phases = [Phase::Needs, Phase::Finished, Phase::Working, Phase::Idle];
        let counts: Vec<Value> = phases
            .into_iter()
            .map(|phase| json!({ "phase": name(phase), "count": squares.count(phase) }))
            .collect();
        let colors: serde_json::Map<String, Value> = phases
            .into_iter()
            .map(|phase| {
                (
                    name(phase).to_owned(),
                    hex(view::color(phase, theme)).into(),
                )
            })
            .collect();
        json!({
            "shown": true,
            "label": self.squares_label(),
            "folded": folded,
            "squares": drawn,
            "counts": counts,
            "colors": colors,
            "line": self.hosted_squares_line(bar),
            "room": f32::from(self.hosted_line_room(bar)),
            "open": squares.open,
            "list": squares.open.then(|| self.hosted_squares_list()),
        })
    }

    fn hosted_squares_line(&self, bar: gpui::Pixels) -> Value {
        let line = &self.overview.squares.line;
        if line.is_question() {
            return json!({ "kind": "asks", "room": f32::from(self.squares_question_room(bar)) });
        }
        match line {
            Line::Quiet => json!({ "kind": "quiet" }),
            Line::Working(count) => json!({
                "kind": "working",
                "text": fl!("squares-count-working", count = *count),
            }),
            Line::Finished { pick, title, said } => json!({
                "kind": "finished",
                "key": pick.selector(),
                "name": title,
                "text": match said {
                    Some(said) => fl!("squares-said", said = said.as_str()),
                    None => fl!("squares-finished"),
                },
                "open": fl!("squares-read"),
            }),
            Line::Needs {
                pick,
                title,
                waiting,
                waited,
                ..
            } => json!({
                "kind": "needs",
                "key": pick.selector(),
                "name": title,
                "text": fl!("squares-needs"),
                "waited": waited,
                "count": (*waiting > 1).then(|| fl!("squares-count-needs", count = *waiting)),
                "open": fl!("squares-open"),
                "next": (*waiting > 1).then(|| fl!("squares-next")),
            }),
        }
    }

    fn hosted_squares_list(&self) -> Value {
        let now = SystemTime::now();
        let listed = self.squares_listed();
        let more = listed.len().saturating_sub(ROWS);
        let rows: Vec<Value> = listed
            .into_iter()
            .take(ROWS)
            .map(|square| self.hosted_squares_row(square, now))
            .collect();
        let idle = self.overview.squares.count(Phase::Idle);
        json!({
            "title": fl!("squares-title"),
            "span": fl!("squares-span"),
            "idle": (idle > 0).then(|| fl!("squares-count-idle", count = idle)),
            "rows": rows,
            "more": (more > 0).then(|| fl!("squares-more", count = more)),
            // What each of a row's cells points into, from one.
            "shades": panel::shades(&self.theme).map(hex),
        })
    }

    fn hosted_squares_row(&self, square: &Square, now: SystemTime) -> Value {
        let (state, cells) = self.square_hours(square, now);
        json!({
            "key": square.pick.selector(),
            "phase": name(square.phase),
            "title": square.row.title,
            "host": square.row.host,
            "state": state,
            "cells": cells.into_iter().map(|cell| cell.shade() + 1).collect::<Vec<_>>(),
        })
    }

    /// Does what the plugin asked. An agent no longer shown is ignored: the
    /// key came from a state a moment old.
    pub(crate) fn hosted_squares_action(
        &mut self,
        action: AgentsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pick = |view: &Self, key: &str| {
            let squares = &view.overview.squares.squares;
            squares
                .iter()
                .find(|square| square.pick.selector() == key)
                .map(|square| square.pick.clone())
        };
        match action {
            AgentsAction::Hold(on) => self.overview.squares.held = on,
            AgentsAction::List(true) => {
                self.open_squares(cx);
            }
            AgentsAction::List(false) => {
                self.close_squares(cx);
            }
            AgentsAction::Next(key) => {
                if let Some(pick) = pick(self, &key) {
                    self.next_square(&pick, cx);
                }
            }
            AgentsAction::Open(key) => {
                if let Some(pick) = pick(self, &key) {
                    self.open_square(&pick, window, cx);
                    // Typing goes to what it shows, not to the bar clicked.
                    window.focus(&self.focus, cx);
                }
            }
        }
    }
}
