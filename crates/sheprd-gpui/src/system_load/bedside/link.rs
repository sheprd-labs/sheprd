//! One bedside connection per host for the whole app. The system-load
//! worker opens it, subscribes, and reads its samples; other features
//! (listening ports, capacity history) send their requests on the same
//! subscription rather than opening connections, or SSH channels, of their
//! own. They find it here by host, while the worker holds it: a host whose
//! load is not sampled, or that runs no bedside, has no link, and they read
//! it as they did before bedside.
//!
//! A [`Link`] is shared behind a lock: the worker holds it while it waits
//! for the next sample (at most a couple of the daemon's intervals), and a
//! request holds it until its answer, so requests and samples take turns.
//! Callers take a link for one request and drop it; the worker's copy
//! decides how long the connection lives.

use super::super::Error;
use crate::usage::Host;
use bedside_client::{
    AgentsRequest, ConnError, Drained, Event, EventKind, Info, JobsRequest, Listening, Processes,
    SortKey, Subscription, Timed, proto,
};
use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
    sync::{
        Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// How long a non-blocking event drain waits to acquire the shared link
/// before giving up (the next tick will drain instead).
const DRAIN_WAIT: Duration = Duration::from_millis(250);

/// Every host's link, while its worker holds it.
static LINKS: LazyLock<Links> = LazyLock::new(Links::default);

#[derive(Default)]
struct Links {
    hosts: Mutex<HashMap<Host, Weak<Link>>>,
    /// Signalled when a link is added or a host is found without bedside.
    changed: Condvar,
}

impl Links {
    fn hosts(&self) -> MutexGuard<'_, HashMap<Host, Weak<Link>>> {
        self.hosts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a daemon's events tell of: each kind's answer may be out of date
/// once one of its events came.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Changed {
    Listening,
}

impl Changed {
    const ALL: [Self; 1] = [Self::Listening];
}

/// One host's subscribed bedside connection and what its info said.
pub(crate) struct Link {
    /// Unique per-connection identity so readers detect a replacement link
    /// even when its event counter starts at the same value.
    id: u64,
    info: Info,
    turn: Mutex<Turn>,
    available: Condvar,
    live: Mutex<Subscription>,
    /// The daemon sends events on the subscription.
    events: bool,
    /// How many events of each [`Changed`] kind came, so a reader can tell
    /// whether its answer is out of date.
    changes: [AtomicU64; 1],
    /// The SSH host's shared channel. Declared after `live` so that it is
    /// freed after `ssh` is reaped; in a lock only so the link can be
    /// shared between threads.
    _channel: Mutex<Option<sheprd_client::SshChannel>>,
}

struct Turn {
    busy: bool,
    /// Non-sampler callers waiting for `live`, so the sampler yields to them
    /// between short poll slices.
    waiters: usize,
}

/// Releases the [`Turn`] slot when dropped, after the subscription guard has
/// already been released.
struct TurnGuard<'a>(&'a Link);

impl Drop for TurnGuard<'_> {
    fn drop(&mut self) {
        let mut turn = self.0.turn.lock().unwrap_or_else(PoisonError::into_inner);
        turn.busy = false;
        self.0.available.notify_all();
    }
}

/// Exclusive access to a [`Link`]'s subscription; `sub` drops before `_turn`
/// so the subscription mutex is free before the next waiter is woken.
pub(super) struct LiveLease<'a> {
    sub: MutexGuard<'a, Subscription>,
    _turn: TurnGuard<'a>,
}

impl Deref for LiveLease<'_> {
    type Target = Subscription;

    fn deref(&self) -> &Self::Target {
        &self.sub
    }
}

impl DerefMut for LiveLease<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.sub
    }
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link") // i18n: data
            .field("host", &self.info.host())
            .finish_non_exhaustive()
    }
}

impl Link {
    pub(crate) fn new(
        info: Info,
        live: Subscription,
        events: bool,
        channel: Option<sheprd_client::SshChannel>,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            info,
            turn: Mutex::new(Turn {
                busy: false,
                waiters: 0,
            }),
            available: Condvar::new(),
            live: Mutex::new(live),
            events,
            changes: Default::default(),
            _channel: Mutex::new(channel),
        }
    }

    /// Unique identity of this subscription link.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The daemon's info, as read on connecting.
    pub(crate) fn info(&self) -> &Info {
        &self.info
    }

    /// The daemon tells of changes as they happen: readers ask again when
    /// [`Self::changes`] moves rather than on a timer.
    pub(crate) fn has_events(&self) -> bool {
        self.events
    }

    /// A count that moves whenever the daemon told of a change of `what`.
    pub(crate) fn changes(&self, what: Changed) -> u64 {
        self.changes[what as usize].load(Ordering::Relaxed)
    }

    /// Counts `events` for [`Self::changes`].
    pub(crate) fn note(&self, events: &[Event]) {
        for event in events {
            match &event.kind {
                EventKind::ListenerOpened(_) | EventKind::ListenerClosed(_) => {
                    self.changes[Changed::Listening as usize].fetch_add(1, Ordering::Relaxed);
                }
                EventKind::Unknown(_) => {}
                // A resync, or a kind of a later version: anything may have
                // changed.
                _ => {
                    for what in Changed::ALL {
                        self.changes[what as usize].fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    /// Records a drained event batch and logs any malformed lines at debug level.
    pub(crate) fn record_drained(&self, drained: Drained) {
        self.note(&drained.events);
        for line in drained.malformed {
            tracing::debug!(
                category = "system-load",
                why = line.why,
                line = %line.line,
                "a bedside event did not read"
            );
        }
        if drained.malformed_dropped > 0 {
            tracing::debug!(
                category = "system-load",
                lost = drained.malformed_dropped,
                "more bedside events did not read"
            );
        }
    }

    /// Drains any pending push events from the subscription without waiting
    /// for a load sample, so callers such as listening-port scans observe
    /// events even while the load worker sleeps between slow intervals.
    pub(crate) fn drain_events(&self) {
        if !self.events {
            return;
        }
        if let Ok(mut lease) = self.acquire(DRAIN_WAIT, false)
            && let Ok(drained) = lease.drain_events()
        {
            self.record_drained(drained);
        }
    }

    /// Acquires exclusive access to the subscription, bounded by `timeout`.
    /// Non-sampler callers register as waiters so the sampler yields between
    /// short poll slices.
    fn acquire(&self, timeout: Duration, is_sampler: bool) -> Result<LiveLease<'_>, ConnError> {
        let deadline = Instant::now() + timeout;
        let mut turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        if !is_sampler {
            turn.waiters += 1;
        }
        let acquired = loop {
            if !turn.busy && (!is_sampler || turn.waiters == 0) {
                turn.busy = true;
                break true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break false;
            }
            turn = self
                .available
                .wait_timeout(turn, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        };
        if !is_sampler {
            turn.waiters -= 1;
            if turn.waiters == 0 && !turn.busy {
                self.available.notify_all();
            }
        }
        drop(turn);
        if !acquired {
            return Err(ConnError::Timeout);
        }
        let guard = TurnGuard(self);
        let sub = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(LiveLease { sub, _turn: guard })
    }

    /// The subscription for the load sampler, yielding whenever a request or
    /// event drain is waiting.
    pub(super) fn acquire_sampler(&self, timeout: Duration) -> Result<LiveLease<'_>, ConnError> {
        self.acquire(timeout, true)
    }

    /// Runs a request on the shared subscription with the total wait —
    /// lock acquisition plus network I/O — bounded by `timeout`.
    pub(crate) fn request_with<T>(
        &self,
        timeout: Duration,
        run: impl FnOnce(&mut Subscription, Duration) -> Result<T, ConnError>,
    ) -> crate::Result<T> {
        let deadline = Instant::now() + timeout;
        let mut lease = self.acquire(timeout, false).map_err(failed)?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(failed(ConnError::Timeout));
        }
        run(&mut lease, left).map_err(failed)
    }

    /// The host's listening sockets with the processes holding them.
    /// Blocking: call it from a worker. Total wait (including lock
    /// acquisition) is bounded by `timeout`.
    pub(crate) fn listening(&self, timeout: Duration) -> crate::Result<Listening> {
        // No environment variables: the listeners' are read separately.
        self.request_with(timeout, |sub, left| {
            sub.with_timeout(Some(left)).listening_report()
        })
    }

    /// The host's top `count` processes by `key`, as [`Self::listening`]
    /// waits; from a daemon that serves them (`Info::serves_procs`).
    pub(crate) fn processes(
        &self,
        key: SortKey,
        count: u16,
        timeout: Duration,
    ) -> crate::Result<Processes> {
        self.ask(timeout, |live| live.processes_report(key, count))
    }

    /// The coding agents' answer (`G`), as JSON text: with each session's
    /// details when `details`, else only their states and numbers. From a
    /// daemon that tracks them (`Info::serves_agents`).
    pub(crate) fn agents(&self, details: bool, timeout: Duration) -> crate::Result<Vec<u8>> {
        let request = if details {
            AgentsRequest::new()
        } else {
            AgentsRequest::new().without_details()
        };
        self.ask(timeout, |live| live.agents(&request))
            .map(String::into_bytes)
    }

    /// The running jobs' answer (`J`), as JSON text; from a daemon that
    /// tracks jobs (`Info::tracks_jobs`).
    pub(crate) fn jobs(&self, timeout: Duration) -> crate::Result<Vec<u8>> {
        self.ask(timeout, |live| live.jobs(&JobsRequest::new()))
            .map(String::into_bytes)
    }

    /// The active and recently cleared alerts; from a daemon with alert
    /// rules (`Info::serves_alerts`).
    pub(crate) fn alerts(&self, timeout: Duration) -> crate::Result<proto::alerts::Alerts> {
        self.ask(timeout, Timed::alerts)
    }

    /// Every sensor reading (`n`), as the daemon's `N` answer; from a
    /// daemon that reads them (an info `sensors` key).
    pub(crate) fn sensors(&self, timeout: Duration) -> crate::Result<Vec<u8>> {
        let mut frame = Vec::with_capacity(5);
        proto::empty_frame(&mut frame, proto::req::SENSORS);
        self.ask(timeout, |live| live.request(&frame, proto::resp::SENSORS))
    }

    /// `request` on the subscription, waiting up to `timeout` for its
    /// answer once the sampler lets go of it.
    fn ask<T>(
        &self,
        timeout: Duration,
        request: impl FnOnce(&mut Timed<'_>) -> Result<T, ConnError>,
    ) -> crate::Result<T> {
        request(&mut self.live().with_timeout(Some(timeout))).map_err(failed)
    }

    /// The stored history of `names` over `start..end` (Unix seconds) in
    /// buckets of `step` seconds, with total wait bounded by `timeout`.
    pub(crate) fn history(
        &self,
        start: i64,
        end: i64,
        step: u32,
        names: &[&str],
        timeout: Duration,
    ) -> crate::Result<bedside_client::RFrame> {
        self.request_with(timeout, |sub, left| {
            sub.with_timeout(Some(left))
                .history(start, end, step, names)
        })
    }
}

fn failed(error: ConnError) -> crate::Error {
    Error::Bedside(error).into()
}

/// Makes `link` the one `host`'s features find, until it is dropped.
pub(in crate::system_load) fn register(host: &Host, link: &Arc<Link>) {
    LINKS.hosts().insert(host.clone(), Arc::downgrade(link));
    LINKS.changed.notify_all();
}

/// Every host currently backed by a live bedside link, for resuming
/// background work (such as capacity backfill) on existing connections.
pub(crate) fn active_links() -> Vec<(Host, Weak<Link>)> {
    let mut hosts = LINKS.hosts();
    hosts.retain(|_, link| link.strong_count() > 0);
    hosts
        .iter()
        .map(|(host, link)| (host.clone(), link.clone()))
        .collect()
}

/// [`register`], for tests elsewhere that stand a fake daemon in for a
/// host's.
#[cfg(test)]
pub(crate) fn register_for_tests(host: &Host, link: &Arc<Link>) {
    register(host, link);
}

/// Wakes callers of [`await_link`]: `host` was found without bedside.
pub(super) fn notify_missing() {
    LINKS.changed.notify_all();
}

/// `host`'s bedside connection, while its system-load worker holds one.
pub(crate) fn link(host: &Host) -> Option<Arc<Link>> {
    let mut hosts = LINKS.hosts();
    hosts.retain(|_, link| link.strong_count() > 0);
    hosts.get(host).and_then(Weak::upgrade)
}

/// [`link`], waiting up to `timeout` for one while `host` may yet get one:
/// bedside is on and the host is not known to be without it. A feature
/// starting beside the system-load worker waits here rather than starting
/// the tools bedside replaces for a moment.
pub(crate) fn await_link(host: &Host, timeout: Duration) -> Option<Arc<Link>> {
    let deadline = Instant::now() + timeout;
    let mut hosts = LINKS.hosts();
    loop {
        if let Some(link) = hosts.get(host).and_then(Weak::upgrade) {
            return Some(link);
        }
        let now = Instant::now();
        if now >= deadline || !super::wanted(host, now) {
            return None;
        }
        hosts = LINKS
            .changed
            .wait_timeout(hosts, deadline - now)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}
