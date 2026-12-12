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
use bedside_client::{ConnError, Info, Listening, Subscription, proto};
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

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

/// One host's subscribed bedside connection and what its info said.
pub(crate) struct Link {
    info: Info,
    live: Mutex<Subscription>,
    /// The SSH host's shared channel. Declared after `live` so that it is
    /// freed after `ssh` is reaped; in a lock only so the link can be
    /// shared between threads.
    _channel: Mutex<Option<sheprd_client::SshChannel>>,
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
        channel: Option<sheprd_client::SshChannel>,
    ) -> Self {
        Self {
            info,
            live: Mutex::new(live),
            _channel: Mutex::new(channel),
        }
    }

    /// The daemon's info, as read on connecting.
    pub(crate) fn info(&self) -> &Info {
        &self.info
    }

    /// The subscription, for one sample or one request at a time.
    pub(super) fn live(&self) -> MutexGuard<'_, Subscription> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The host's listening sockets with the processes holding them, from
    /// a daemon that serves them (`Info::serves_listening`). Blocking: call
    /// it from a worker. Waits for the subscription while the sampler holds
    /// it, then up to `timeout` for the answer.
    pub(crate) fn listening(&self, timeout: Duration) -> crate::Result<Listening> {
        let mut frame = Vec::with_capacity(5);
        proto::simple(&mut frame, proto::req::LISTENING);
        let answer = self
            .live()
            .request_with_timeout(&frame, proto::resp::LISTENING, Some(timeout))
            .map_err(failed)?;
        proto::listening::parse(&answer)
            // i18n: data
            .map_err(|_| failed(ConnError::corrupt("listening sockets")))
    }

    /// The stored history of `names` over `start..end` (Unix seconds) in
    /// buckets of `step` seconds, as [`Self::listening`] waits.
    pub(crate) fn history(
        &self,
        start: i64,
        end: i64,
        step: u32,
        names: &[&str],
        timeout: Duration,
    ) -> crate::Result<bedside_client::RFrame> {
        self.live()
            .history_with_timeout(start, end, step, names, Some(timeout))
            .map_err(failed)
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
