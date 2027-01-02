//! The status bar's agents: a square for every agent the sidebar could
//! list, always in the same place, so a glance says who works, who finished,
//! and who waits, and a beep can be told from its square. Beside them one
//! line names whoever just called, then the one waiting longest, whose
//! short question is answered there. A click lists the agents with their
//! last two hours (`panel`).
//!
//! It keeps no connection of its own: the Overview's tick hands it the rows
//! it just rebuilt, and drawing reads what that tick prepared.
// i18n: migrated

mod hosted;
mod listed;
mod panel;
mod view;

pub use hosted::AgentsAction;
pub(crate) use view::{QUESTION_PADDING, sample};

use super::{Marks, Pick, Row, State, elapsed};
use crate::{
    SheprdWindow,
    agent_answers::{Given, Outbox, Request},
    devices_overview::history::{Counts, History},
    notifications::safe_text,
};
use gpui::{App, Context, Pixels, ScrollHandle};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

/// How long the line names an agent that just called, and its square glows.
const NEWS_FOR: Duration = Duration::from_secs(6);
/// How long answers that just came up take no press: one already on its way
/// was meant for what the line said before.
const ARRIVING: Duration = Duration::from_millis(500);
/// Characters of a finished agent's reply the line quotes.
const SAID_LIMIT: usize = 120;
/// A question longer than this, with what it would run, or whose answers
/// are, is read in its chat: the bar must never cut what is being allowed.
const QUESTION_LIMIT: usize = 72;
const ANSWERS_LIMIT: usize = 56;

/// Where an agent stands for the person, least urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Phase {
    Idle,
    Working,
    /// It finished, and no one read its reply.
    Finished,
    Needs,
}

impl Phase {
    /// `held` rows were snoozed, settled, or muted, so they call no one.
    fn of(state: State, unread: bool, held: bool) -> Self {
        match state {
            State::Working => Self::Working,
            _ if held => Self::Idle,
            State::Blocked | State::Failed => Self::Needs,
            State::Done => Self::Finished,
            State::Idle if unread => Self::Finished,
            State::Idle => Self::Idle,
        }
    }

    fn calls(self) -> bool {
        matches!(self, Self::Finished | Self::Needs)
    }
}

#[derive(Clone, Debug)]
struct Square {
    pick: Pick,
    phase: Phase,
    row: Row,
}

impl Square {
    /// What a frame shows of it; the rest of a row moves far more often.
    fn drawn(&self) -> (&Pick, Phase, &str, &str) {
        (&self.pick, self.phase, &self.row.title, &self.row.host)
    }
}

/// What the line beside the squares says.
#[derive(Clone, Debug, Default, PartialEq)]
enum Line {
    #[default]
    Quiet,
    Working(usize),
    Finished {
        pick: Pick,
        title: String,
        said: Option<String>,
    },
    Needs {
        pick: Pick,
        title: String,
        /// How many agents wait, this one included.
        waiting: usize,
        waited: Option<String>,
        request: Option<Box<Request>>,
        given: Option<Given>,
    },
}

impl Line {
    fn pick(&self) -> Option<&Pick> {
        match self {
            Self::Quiet | Self::Working(_) => None,
            Self::Finished { pick, .. } | Self::Needs { pick, .. } => Some(pick),
        }
    }

    /// What a press on the line acts on.
    fn subject(&self) -> (Option<&Pick>, Option<&Request>) {
        let request = match self {
            Self::Needs { request, .. } => request.as_deref(),
            _ => None,
        };
        (self.pick(), request)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Squares {
    squares: Vec<Square>,
    /// Each agent's last two hours, by its pick's selector.
    history: History,
    sampled: Option<Instant>,
    /// Who called last, and when.
    news: Option<(Pick, Instant)>,
    /// The waiting agent Next stepped to.
    chosen: Option<Pick>,
    line: Line,
    /// When the line came to be about another agent or question.
    arrived: Option<Instant>,
    /// The pointer is on the line, which then keeps its agent.
    held: bool,
    open: bool,
    scroll: ScrollHandle,
    measured: Rc<Cell<Measured>>,
    /// Steps with each change a frame would show, for a host's layout.
    revision: u64,
    /// Whether a host's layout has the plugin that draws them, and whether
    /// it said so this frame.
    pub(crate) plugged: bool,
    pub(crate) plugged_seen: Rc<Cell<bool>>,
}

/// What the last frame measured of a question on the line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Measured {
    /// The room the line had.
    room: Pixels,
    /// What it takes with every answer.
    whole: Pixels,
}

impl Squares {
    fn count(&self, phase: Phase) -> usize {
        self.squares.iter().filter(|s| s.phase == phase).count()
    }

    fn find(&self, pick: &Pick) -> Option<&Square> {
        self.squares.iter().find(|square| square.pick == *pick)
    }

    /// The agents waiting, longest first; one whose start nobody saw last.
    fn waiting(&self) -> Vec<&Square> {
        let mut waiting: Vec<_> = self
            .squares
            .iter()
            .filter(|square| square.phase == Phase::Needs)
            .collect();
        waiting.sort_by_key(|square| (square.row.since.is_none(), square.row.since));
        waiting
    }

    /// Takes in the rows, each device's agents staying where they were and
    /// new ones going to its end. An agent already known that now calls,
    /// unless `on_screen`, is news. True when a frame would differ.
    fn observe(
        &mut self,
        rows: Vec<(Row, Phase)>,
        now: Instant,
        on_screen: impl Fn(&Row) -> bool,
    ) -> bool {
        let mut hosts: Vec<String> = Vec::new();
        let mut placed: Vec<((usize, usize), Square)> = rows
            .into_iter()
            .map(|(row, phase)| {
                let host = hosts
                    .iter()
                    .position(|host| *host == row.endpoint)
                    .unwrap_or_else(|| {
                        hosts.push(row.endpoint.clone());
                        hosts.len() - 1
                    });
                let pick = row.pick();
                let at = self
                    .squares
                    .iter()
                    .position(|square| square.pick == pick)
                    .unwrap_or(usize::MAX);
                ((host, at), Square { pick, phase, row })
            })
            .collect();
        placed.sort_by_key(|(place, _)| *place);
        let squares: Vec<Square> = placed.into_iter().map(|(_, square)| square).collect();
        let called = squares
            .iter()
            .filter(|square| square.phase.calls())
            .filter(|square| {
                self.find(&square.pick)
                    .is_some_and(|known| known.phase != square.phase)
            })
            .filter(|square| !on_screen(&square.row))
            // One that waits outranks one that finished in the same tick.
            .max_by_key(|square| square.phase)
            .map(|square| square.pick.clone());
        let changed = called.is_some()
            || !squares
                .iter()
                .map(Square::drawn)
                .eq(self.squares.iter().map(Square::drawn));
        self.squares = squares;
        if let Some(pick) = called {
            self.news = Some((pick, now));
        }
        changed
    }

    /// Ends what ran its time. True when a frame would differ.
    fn expire(&mut self, now: Instant) -> bool {
        let stale = self.news.as_ref().is_some_and(|(pick, at)| {
            now.saturating_duration_since(*at) >= NEWS_FOR
                || !self.find(pick).is_some_and(|square| square.phase.calls())
        });
        if stale {
            self.news = None;
        }
        if self.chosen.as_ref().is_some_and(|pick| {
            !self
                .find(pick)
                .is_some_and(|square| square.phase == Phase::Needs)
        }) {
            self.chosen = None;
        }
        stale
    }

    /// The agent the line is about: the one whose answer can still be taken
    /// back, else the one under the pointer while it still calls, else the one
    /// that just called, else the one waiting.
    fn subject(&self) -> Option<&Square> {
        let calling = |pick: &Pick| self.find(pick).filter(|square| square.phase.calls());
        let undoable = matches!(
            &self.line,
            Line::Needs { given: Some(given), .. } if given.held
        );
        (self.held || undoable)
            .then(|| self.line.pick().and_then(calling))
            .flatten()
            .or_else(|| calling(&self.news.as_ref()?.0))
            .or_else(|| self.find(self.chosen.as_ref()?))
            .or_else(|| self.waiting().first().copied())
    }

    /// Whether answers on the line take a press.
    fn takes_answers(&self, now: Instant) -> bool {
        self.arrived
            .is_none_or(|at| now.saturating_duration_since(at) >= ARRIVING)
    }
}

/// Whether `request` fits the bar whole, answers included.
fn fits(request: &Request) -> bool {
    let detail = request.detail.as_deref().unwrap_or_default();
    let length = |text: &str| text.chars().count();
    !request.answers.is_empty()
        && !request.text.contains('\n')
        && !detail.contains('\n')
        && length(&request.text) + length(detail) <= QUESTION_LIMIT
        && request
            .answers
            .iter()
            .map(|answer| length(&answer.label))
            .sum::<usize>()
            <= ANSWERS_LIMIT
}

impl SheprdWindow {
    /// Whether the bar shows the agents' squares at all. In a host's window
    /// a plugin draws them, which the user can turn off.
    pub(crate) fn squares_shown(&self) -> bool {
        self.squares_on() && (!self.hosted || self.overview.squares.plugged)
    }

    /// Whether there are squares to draw, and a bar to draw them in.
    fn squares_on(&self) -> bool {
        self.config.status_bar.agents
            && self.status_bar_visible
            && !self.zen_layout()
            && !self.overview.squares.squares.is_empty()
    }

    /// Shows a change to the squares, here and in a host's layout.
    fn squares_changed(&mut self, cx: &mut Context<Self>) {
        let revision = &mut self.overview.squares.revision;
        *revision = revision.wrapping_add(1);
        cx.notify();
    }

    /// What tells a host's layout that the squares changed, or the room they
    /// and the question have.
    pub(crate) fn squares_stamp(&self) -> (u64, bool, u32, u32) {
        let bar = self.hosted_bar();
        let room = self.squares_question_room(bar);
        (
            self.overview.squares.revision,
            self.squares_on(),
            f32::from(bar).to_bits(),
            f32::from(room).to_bits(),
        )
    }

    /// Hands the squares the rows the Overview's tick just rebuilt.
    pub(super) fn observe_squares(
        &mut self,
        rows: &[Row],
        now: SystemTime,
        cx: &mut Context<Self>,
    ) {
        let marks = Marks::of(cx);
        let listed = self.listed_square_rows(rows, now, cx);
        let rows = rows
            .iter()
            .chain(&listed)
            .map(|row| {
                let held = row.muted
                    || self.square_silenced(row, cx)
                    || marks
                        .and_then(|marks| marks.get(&row.key))
                        .is_some_and(|mark| mark.hold(row.state, now).is_some());
                let phase = Phase::of(row.state, self.row_unread(row), held);
                (row.clone(), phase)
            })
            .collect();
        let mut squares = std::mem::take(&mut self.overview.squares);
        let changed = squares.observe(rows, Instant::now(), |row| self.row_on_screen(row));
        self.overview.squares = squares;
        if changed {
            self.squares_changed(cx);
        }
    }

    /// Runs every tick: samples the two hours once a second and settles what
    /// the line says.
    pub(super) fn tick_squares(&mut self, now: SystemTime, cx: &mut Context<Self>) {
        let at = Instant::now();
        let squares = &mut self.overview.squares;
        if squares
            .sampled
            .is_none_or(|last| at.saturating_duration_since(last) >= Duration::from_secs(1))
        {
            squares.sampled = Some(at);
            let counts: Vec<_> = squares
                .squares
                .iter()
                .map(|square| {
                    let counts = Counts {
                        working: u16::from(square.phase == Phase::Working),
                        blocked: u16::from(square.phase == Phase::Needs),
                    };
                    (square.pick.selector(), counts)
                })
                .collect();
            squares.history.observe(
                at,
                now,
                counts.iter().map(|(id, counts)| (id.as_str(), *counts)),
            );
        }
        let mut changed = squares.expire(at);
        let line = self.square_line(now, cx);
        let squares = &mut self.overview.squares;
        if squares
            .arrived
            .is_some_and(|arrived| at.saturating_duration_since(arrived) >= ARRIVING)
        {
            // Its answers are no longer dimmed.
            squares.arrived = None;
            changed = true;
        }
        if line != squares.line {
            if line.subject() != squares.line.subject() {
                squares.arrived = Some(at);
            }
            squares.line = line;
            changed = true;
        }
        if changed {
            self.squares_changed(cx);
        }
    }

    fn square_line(&self, now: SystemTime, cx: &App) -> Line {
        let squares = &self.overview.squares;
        let Some(square) = squares.subject() else {
            return match squares.count(Phase::Working) {
                0 => Line::Quiet,
                working => Line::Working(working),
            };
        };
        let (pick, title) = (square.pick.clone(), square.row.title.clone());
        let chat = self.overview_chat(&square.row);
        if square.phase == Phase::Finished {
            let said = chat
                .and_then(|chat| crate::inbox::last_said(chat.session.transcript(), true))
                .map(|said| safe_text(&said, SAID_LIMIT));
            return Line::Finished { pick, title, said };
        }
        let request = chat.and_then(Request::of).map(Box::new);
        Line::Needs {
            pick,
            title,
            waiting: squares.count(Phase::Needs),
            waited: square.row.since.map(|since| elapsed(since, now)),
            given: request
                .as_ref()
                .and_then(|request| Outbox::given(request, cx)),
            request,
        }
    }

    /// Whether `row`'s agent has a reply no one read, on any device.
    fn row_unread(&self, row: &Row) -> bool {
        if !self.agent_read.any(&row.endpoint) {
            return false;
        }
        self.listed_square(row)
            .and_then(|(index, agent)| self.read_agent(index, &agent))
            .is_some_and(|agent| self.agent_read.contains(&row.endpoint, &agent.key))
    }

    /// Whether the person has `row`'s agent in front of them.
    fn row_on_screen(&self, row: &Row) -> bool {
        self.active
            && self
                .listed_square(row)
                .is_some_and(|(index, agent)| index == self.selected_endpoint && agent.focused())
    }

    /// Opens the list of agents over the bar. False when no squares show.
    pub(crate) fn open_squares(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.squares_shown() {
            return false;
        }
        self.overview.squares.open = true;
        self.squares_changed(cx);
        true
    }

    /// Closes the list; true when it was open.
    pub(crate) fn close_squares(&mut self, cx: &mut Context<Self>) -> bool {
        let was = std::mem::take(&mut self.overview.squares.open);
        if was {
            self.squares_changed(cx);
        }
        was
    }

    /// Whether the list draws over the window. Windows and Linux hide pages
    /// under it.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn squares_open(&self) -> bool {
        self.overview.squares.open && self.squares_shown()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
