//! An open monitor page's reader: a thread that asks the host's bedside
//! daemon, on the connection its sampler already holds (`bedside::link`),
//! for what samples do not carry: the top processes, listening sockets,
//! coding agents, running jobs and alerts, each on its own period, and the
//! history of the span shown, once per span until it is due again. It asks
//! only while the page is on screen ([`Wants::active`]) and stops with the
//! page. It never opens a connection of its own: a host whose sampler has
//! none is reported as [`Update::Unlinked`].

use super::{columns::Columns, sensors, span::Span};
use crate::{
    system_load::{
        Stop,
        bedside::{self, Changed, Link, records},
    },
    usage::Host,
};
use bedside_client::{Listening, Processes, SortKey, proto::alerts::Alerts};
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
    Agents,
    Jobs,
    Alerts,
    Sensors,
}

impl Part {
    /// How often it is asked again; history follows its span instead.
    /// `events`: the daemon tells of changes of this part's kind, and it
    /// is asked at once on one ([`Self::changed`]). Listening sockets
    /// change only by those; agents and jobs carry usage that moves
    /// between them, and alerts their values.
    fn every(self, events: bool) -> Duration {
        Duration::from_secs(match self {
            Self::Processes => 2,
            // As bedside's TUI asks; the daemon re-reads them every few
            // seconds at most.
            Self::Agents | Self::Jobs | Self::Sensors => 5,
            Self::Listening if events => 60,
            Self::History | Self::Listening | Self::Alerts => 10,
        })
    }

    /// The kind of the daemon's events that changes this part's answer.
    fn changed(self) -> Option<Changed> {
        match self {
            Self::Listening => Some(Changed::Listening),
            Self::Agents => Some(Changed::Agents),
            Self::Jobs => Some(Changed::Jobs),
            Self::Alerts => Some(Changed::Alerts),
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
    Agents(Vec<records::Agent>),
    Jobs(Vec<records::Job>),
    Alerts(Alerts),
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
    loop {
        let wants = shared
            .wants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if wants.active {
            let updates = match bedside::link(host) {
                Some(link) => asker.ask(&link, &wants, Instant::now(), SystemTime::now()),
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
/// changes.
fn changes(link: &Link, part: Part) -> u64 {
    part.changed().map_or(0, |kind| link.changes(kind))
}

/// The series a span's history was read for.
type Series = Arc<[Arc<str>]>;

/// When each kind of answer is due, and which history was read for what.
#[derive(Debug, Default)]
pub(crate) struct Asker {
    /// When each part was asked for, and the link's changes of its kind
    /// then.
    asked: HashMap<Part, (Instant, u64)>,
    /// The sort key the last processes were asked by.
    sort: Option<SortKey>,
    /// When each span was read, and for which series.
    read: HashMap<Span, (Instant, Series)>,
}

impl Asker {
    /// Asks `link` for everything due at `now` (`wall`, the clock the
    /// history's range is read by).
    pub(crate) fn ask(
        &mut self,
        link: &Link,
        wants: &Wants,
        now: Instant,
        wall: SystemTime,
    ) -> Vec<Update> {
        let info = link.info();
        let mut updates = Vec::new();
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
            (Part::Agents, info.serves_agents()),
            (Part::Jobs, info.tracks_jobs()),
            (Part::Alerts, info.serves_alerts()),
            // As bedside's TUI: any `sensors` key says the daemon reads them.
            (Part::Sensors, info.get("sensors").is_some()), // i18n: data
        ];
        for (part, served) in served {
            if !served || !self.due(link, part, now) {
                continue;
            }
            // Marked before asking: an event during the answer asks again.
            self.asked.insert(part, (now, changes(link, part)));
            let answer = match part {
                Part::Processes => {
                    self.sort = Some(wants.sort);
                    link.processes(wants.sort, PROCESSES, TIMEOUT)
                        .map(Update::Processes)
                }
                Part::Listening => link.listening(TIMEOUT).map(Update::Listening),
                Part::Agents => link
                    .agents(true, TIMEOUT)
                    .and_then(|json| records::agents(&json))
                    .map(Update::Agents),
                Part::Jobs => link
                    .jobs(TIMEOUT)
                    .and_then(|json| records::jobs(&json))
                    .map(Update::Jobs),
                Part::Alerts => link.alerts(TIMEOUT).map(Update::Alerts),
                Part::Sensors => link
                    .sensors(sensors::MAX_SENSORS, TIMEOUT)
                    .map(|answer| Update::Sensors(sensors::entries(answer).into())),
                Part::History => continue,
            };
            updates.push(answer.unwrap_or_else(|error| Update::Failed(part, error)));
        }
        updates
    }

    /// Whether `part` is due: its time has come, or the daemon told of a
    /// change of its kind since it was asked for.
    fn due(&self, link: &Link, part: Part, now: Instant) -> bool {
        let events = link.has_events();
        self.asked.get(&part).is_none_or(|(asked, seen)| {
            now.saturating_duration_since(*asked) >= part.every(events)
                || (events && *seen != changes(link, part))
        })
    }

    /// The span's history, when it was not read for these series yet, or
    /// its answer is due again.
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
        self.read.insert(span, (now, wants.series.clone()));
        let end = bedside_client::proto::unix_secs(wall);
        let start = end.saturating_sub(span.length().as_secs() as i64);
        let (start, end) = bedside_client::proto::align(start, end, span.step());
        let names: Vec<&str> = wants.series.iter().map(|name| &**name).collect();
        Some(
            match link.history(start, end, span.step(), &names, HISTORY_TIMEOUT) {
                Ok(frame) => Update::History(span, Columns::from_frame(&frame)),
                Err(error) => Update::Failed(Part::History, error),
            },
        )
    }
}
