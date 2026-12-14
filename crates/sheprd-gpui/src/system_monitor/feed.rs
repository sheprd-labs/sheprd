//! An open monitor page's reader: a thread that asks the host's bedside
//! daemon, on the connection its sampler already holds (`bedside::link`),
//! for what samples do not carry: the top processes, listening sockets
//! and sensors, each on its own period, and the history of the span shown,
//! once per span until it is due again. It asks only while the page is on
//! screen ([`Wants::active`]) and stops with the page. It never opens a
//! connection of its own: a host whose sampler has none is reported as
//! [`Update::Unlinked`].

use super::{columns::Columns, sensors, span::Span};
use crate::{
    system_load::{
        Stop,
        bedside::{self, Changed, Link},
    },
    usage::Host,
};
use bedside_client::{Listening, Processes, SortKey};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

/// Rows of processes asked for.
pub(crate) const PROCESSES: u16 = 100;
/// How long one answer is waited for; a history answer, larger, longer.
const TIMEOUT: Duration = Duration::from_secs(5);
const HISTORY_TIMEOUT: Duration = Duration::from_secs(15);
/// Backoff after a failed history query: starts short, doubles up to max.
const HISTORY_RETRY_BASE: Duration = Duration::from_secs(5);
const HISTORY_RETRY_MAX: Duration = Duration::from_secs(60);
/// How often the thread looks at what is due.
const TICK: Duration = Duration::from_millis(500);

/// What the page shows, so the reader asks for that.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Wants {
    /// The page is on screen; nothing is asked otherwise.
    pub active: bool,
    pub span: Span,
    pub sort: SortKey,
    /// The series the span's graphs read; none before the host's first
    /// sample says which it has.
    pub series: Arc<[Arc<str>]>,
}

/// One kind of answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    History,
    Processes,
    Listening,
    Sensors,
}

impl Part {
    /// How often it is asked again; history follows its span instead.
    /// `events`: the daemon tells of changes of this part's kind, and it
    /// is asked at once on one ([`Self::changed`]). Listening sockets
    /// change only by those.
    fn every(self, events: bool) -> Duration {
        Duration::from_secs(match self {
            Self::Processes => 2,
            // As bedside's TUI asks; the daemon re-reads them every few
            // seconds at most.
            Self::Sensors => 5,
            Self::Listening if events => 60,
            Self::History | Self::Listening => 10,
        })
    }

    /// The kind of the daemon's events that changes this part's answer.
    fn changed(self) -> Option<Changed> {
        match self {
            Self::Listening => Some(Changed::Listening),
            Self::History | Self::Processes | Self::Sensors => None,
        }
    }
}

/// What the reader learned.
#[derive(Debug)]
pub(crate) enum Update {
    History(Span, Columns),
    Processes(Processes),
    Listening(Listening),
    Sensors(Arc<[sensors::Entry]>),
    Failed(Part, crate::Error),
    /// The host has no bedside connection now.
    Unlinked,
}

struct Shared {
    stop: Stop,
    wants: Mutex<Wants>,
}

/// The reader of one page; dropping it stops the thread.
pub(crate) struct Feed {
    shared: Arc<Shared>,
    updates: mpsc::Receiver<Update>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.shared.stop.stop();
    }
}

impl Feed {
    /// Starts reading `host` for `wants`; None when no thread could start.
    pub(crate) fn start(host: Host, wants: Wants) -> Option<Self> {
        let shared = Arc::new(Shared {
            stop: Stop::default(),
            wants: Mutex::new(wants),
        });
        let (send, updates) = mpsc::channel();
        let reader = shared.clone();
        let spawned = thread::Builder::new()
            .name("sheprd-system-monitor".into())
            .spawn(move || run(&host, &reader, &send));
        if let Err(error) = &spawned {
            tracing::warn!(category = "system-load", %error, "could not start the system monitor's reader");
        }
        spawned.ok().map(|_| Self { shared, updates })
    }

    /// Tells the reader what the page shows now.
    pub(crate) fn want(&self, wants: &Wants) {
        let mut current = self
            .shared
            .wants
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *current != *wants {
            current.clone_from(wants);
        }
    }

    /// The answers that arrived since the last call.
    pub(crate) fn updates(&self) -> impl Iterator<Item = Update> + '_ {
        self.updates.try_iter()
    }
}

fn run(host: &Host, shared: &Shared, send: &mpsc::Sender<Update>) {
    let mut asker = Asker::default();
    let keep_going = || {
        !shared.stop.stopped()
            && shared
                .wants
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .active
    };
    loop {
        let wants = shared
            .wants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if wants.active && !shared.stop.stopped() {
            let updates = match bedside::link(host) {
                Some(link) => {
                    asker.ask_while(&link, &wants, Instant::now(), SystemTime::now(), keep_going)
                }
                None => vec![Update::Unlinked],
            };
            for update in updates {
                if send.send(update).is_err() {
                    return;
                }
            }
        }
        if !shared.stop.wait(Instant::now() + TICK) {
            return;
        }
    }
}

/// The link's changes of `part`'s kind so far; 0 for a part no event
/// changes. Drains pending push events first so slow load sampling intervals
/// do not delay table refreshes.
fn changes(link: &Link, part: Part) -> u64 {
    part.changed().map_or(0, |kind| {
        link.drain_events();
        link.changes(kind)
    })
}

/// Bounded exponential retry backoff after a failed history query.
fn history_retry_delay(attempts: u32) -> Duration {
    let shift = attempts.saturating_sub(1).min(4);
    HISTORY_RETRY_BASE
        .saturating_mul(1u32 << shift)
        .min(HISTORY_RETRY_MAX)
}

/// The series a span's history was read for.
type Series = Arc<[Arc<str>]>;

/// When each kind of answer is due, and which history was read for what.
#[derive(Debug, Default)]
pub(crate) struct Asker {
    /// When each part was asked for, the link identity, and its event count then.
    asked: HashMap<Part, (Instant, u64, u64)>,
    /// The sort key the last processes were asked by.
    sort: Option<SortKey>,
    /// When each span was successfully read, and for which series.
    read: HashMap<Span, (Instant, Series)>,
    /// Last failed history attempt per span: `(at, consecutive_failures, series)`.
    failed_history: HashMap<Span, (Instant, u32, Series)>,
}

impl Asker {
    /// Asks `link` for everything due at `now` (`wall`, the clock the
    /// history's range is read by).
    #[cfg(test)]
    pub(crate) fn ask(
        &mut self,
        link: &Link,
        wants: &Wants,
        now: Instant,
        wall: SystemTime,
    ) -> Vec<Update> {
        self.ask_while(link, wants, now, wall, || true)
    }

    /// Asks `link` for everything due at `now`, rechecking `keep_going`
    /// before each request so a hidden or closed page stops issuing new work.
    pub(crate) fn ask_while(
        &mut self,
        link: &Link,
        wants: &Wants,
        now: Instant,
        wall: SystemTime,
        keep_going: impl Fn() -> bool,
    ) -> Vec<Update> {
        let info = link.info();
        let mut updates = Vec::new();
        if !keep_going() {
            return updates;
        }
        if let Some(update) = self.history(link, wants, now, wall) {
            updates.push(update);
        }
        if wants.sort != self.sort.unwrap_or(wants.sort) {
            self.asked.remove(&Part::Processes);
        }
        let served = [
            (Part::Processes, info.serves_procs()),
            // Every protocol 4 daemon lists its listening sockets.
            (Part::Listening, true),
            // As bedside's TUI: any `sensors` key says the daemon reads them.
            (Part::Sensors, super::catalog::serves_sensors(info)),
        ];
        for (part, served) in served {
            if !keep_going() {
                break;
            }
            if !served || !self.due(link, part, now) {
                continue;
            }
            // Marked before asking: an event during the answer asks again.
            self.asked
                .insert(part, (now, link.id(), changes(link, part)));
            let answer = match part {
                Part::Processes => {
                    self.sort = Some(wants.sort);
                    link.processes(wants.sort, PROCESSES, TIMEOUT)
                        .map(Update::Processes)
                }
                Part::Listening => link.listening(TIMEOUT).map(Update::Listening),
                Part::Sensors => link
                    .sensors(sensors::MAX_SENSORS, TIMEOUT)
                    .map(|answer| Update::Sensors(sensors::entries(answer).into())),
                Part::History => continue,
            };
            updates.push(answer.unwrap_or_else(|error| Update::Failed(part, error)));
        }
        updates
    }

    /// Whether `part` is due: its time has come, the link was replaced, or
    /// the daemon told of a change of its kind since it was asked for.
    fn due(&self, link: &Link, part: Part, now: Instant) -> bool {
        let events = link.has_events();
        self.asked.get(&part).is_none_or(|(asked, link_id, seen)| {
            *link_id != link.id()
                || now.saturating_duration_since(*asked) >= part.every(events)
                || (events && *seen != changes(link, part))
        })
    }

    /// The span's history, when it was not successfully read for these
    /// series yet (or is due for refresh), and not within a failure retry
    /// backoff window.
    fn history(
        &mut self,
        link: &Link,
        wants: &Wants,
        now: Instant,
        wall: SystemTime,
    ) -> Option<Update> {
        if wants.series.is_empty() {
            return None;
        }
        let span = wants.span;
        if let Some((read, series)) = self.read.get(&span)
            && Arc::ptr_eq(series, &wants.series)
            && span
                .refresh()
                .is_none_or(|refresh| now.saturating_duration_since(*read) < refresh)
        {
            return None;
        }
        if let Some((failed_at, attempts, series)) = self.failed_history.get(&span)
            && Arc::ptr_eq(series, &wants.series)
            && now.saturating_duration_since(*failed_at) < history_retry_delay(*attempts)
        {
            return None;
        }
        let end = bedside_client::proto::unix_secs(wall);
        let start = end.saturating_sub(span.length().as_secs() as i64);
        let (start, end) = bedside_client::proto::align(start, end, span.step());
        let names: Vec<&str> = wants.series.iter().map(|name| &**name).collect();
        Some(
            match link.history(start, end, span.step(), &names, HISTORY_TIMEOUT) {
                Ok(frame) => {
                    self.read.insert(span, (now, wants.series.clone()));
                    self.failed_history.remove(&span);
                    let interval = link
                        .info()
                        .interval_duration()
                        .unwrap_or(Duration::from_secs(1));
                    Update::History(span, Columns::from_frame_with_interval(&frame, interval))
                }
                Err(error) => {
                    let attempts = self
                        .failed_history
                        .get(&span)
                        .filter(|(_, _, series)| Arc::ptr_eq(series, &wants.series))
                        .map_or(1, |(_, prev, _)| prev.saturating_add(1));
                    self.failed_history
                        .insert(span, (now, attempts, wants.series.clone()));
                    Update::Failed(Part::History, error)
                }
            },
        )
    }
}
