//! A host sampled through its bedside daemon (`[features] bedside`, the
//! `bedside` Cargo feature). This machine's daemon answers on its default
//! socket or pipe; an SSH host's through `ssh HOST bedside connect --stdio`,
//! which carries bedside's protocol to the host's local socket, so no TCP
//! listener or token is needed and SSH authenticates the connection as it
//! does the shell. The daemon pushes a sample every second (its info's
//! `interval`); each of ours takes the newest one it sent, as often as the
//! daemon samples unless `[system_load] interval` says otherwise
//! (`cadence`). On connecting, the sparklines' window is read from the
//! daemon's stored history first (`backfill`), so the graphs start full.
//!
//! A host without a usable bedside (not installed, not running, or another
//! protocol) is sampled as before, through `sysinfo` or its SSH shell, and
//! remembered here so that it is not asked again on every reconnect; it is
//! asked again after [`MISSING_SSH`] (this machine after [`MISSING_LOCAL`],
//! as looking costs only a socket connect).
//!
//! The connection is the host's only one: other features send their
//! requests on the same subscription, finding it by host (`link`).

mod backfill;
mod glance;
mod link;
mod read;
pub(crate) mod records;

pub(super) use backfill::Backfill;
pub(crate) use glance::{Counts, Glance, RECENT};
pub(super) use link::register;
#[cfg(test)]
pub(crate) use link::register_for_tests;
pub(crate) use link::{Changed, Link, active_links, await_link, link};

use super::{Error, STEP_TIMEOUT, Sample, cadence};
use crate::{Result, usage::Host};
use bedside_client::{Addr, Client, ConnError, Failure, Info, OwnedSample, Subscription, proto};
use read::Described;
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

/// Finds `bedside` where per-user installs put it: a noninteractive SSH
/// shell does not read the profile that adds these to `PATH`. A host
/// without it exits 127 here ([`Failure::NotInstalled`]).
// i18n: data
const SCRIPT: &str = "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\" \
     exec bedside connect --stdio 2>/dev/null";

/// An SSH host found without a usable bedside is asked again after this.
const MISSING_SSH: Duration = Duration::from_secs(10 * 60);
/// This machine is asked again sooner: its daemon may start at any time,
/// and asking costs a socket connect.
const MISSING_LOCAL: Duration = Duration::from_secs(60);
/// A host whose bedside timed out or dropped while direct sampling worked
/// is backed off this long so it is not probed on every sample.
const RETRY_UNREACHABLE: Duration = Duration::from_secs(60);
/// Each sample-wait slice held on the shared subscription before releasing
/// the lock for pending requests, event drains, and cancellation checks.
const SAMPLE_SLICE: Duration = Duration::from_millis(200);

/// Maximum time [`Bedside::sample_until`] waits for a live sample: at least
/// [`STEP_TIMEOUT`], and at most two clamped daemon intervals so an untrusted
/// or misconfigured daemon reporting a huge interval cannot hang host workers.
pub(super) fn sample_wait(interval: Duration) -> Duration {
    let clamped = interval.min(crate::config::system_load::MAX_INTERVAL);
    STEP_TIMEOUT.max(clamped.saturating_mul(2))
}

/// `[features] bedside`, as the windows' config last set it.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Hosts found without a usable bedside, until they are asked again.
static MISSING: std::sync::LazyLock<Mutex<Missing>> = std::sync::LazyLock::new(Mutex::default);

/// Turns bedside sampling on or off for every host, from the next sample:
/// a host on bedside goes back to its shell, and one on its shell is asked
/// whether it runs bedside.
pub(crate) fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Whether `host` should be asked for its bedside now.
pub(super) fn wanted(host: &Host, now: Instant) -> bool {
    enabled() && missing().due(host, now)
}

#[cfg(test)]
pub(super) fn backed_off(host: &Host, now: Instant) -> bool {
    !missing().due(host, now)
}

/// Records a bedside failure with the right backoff: transient transport or
/// timeout errors back off briefly; missing daemon or protocol mismatch
/// backs off longer.
pub(super) fn record_failure(host: &Host, error: &crate::Error, now: Instant) {
    if unreachable(error) {
        record_unreachable(host, error, now);
    } else {
        record_missing(host, error, now);
    }
}

/// Records that `host` has no usable bedside, as `error` showed.
pub(super) fn record_missing(host: &Host, error: &crate::Error, now: Instant) {
    tracing::debug!(
        category = "system-load",
        host = ?host,
        error = %crate::i18n::errors::with_causes(error),
        "no bedside on this host; sampling it directly"
    );
    missing().insert(host, now);
    link::notify_missing();
}

/// Records a transient transport or timeout failure probing `host`'s
/// bedside while direct sampling works, with its own backoff so the worker
/// does not block every sample re-probing a slow or hung daemon.
pub(super) fn record_unreachable(host: &Host, error: &crate::Error, now: Instant) {
    tracing::debug!(
        category = "system-load",
        host = ?host,
        error = %crate::i18n::errors::with_causes(error),
        "bedside timed out or dropped; backing off before retrying"
    );
    missing().insert_retry(host, now);
    link::notify_missing();
}

/// Whether `error` says only that the host could not be reached (SSH
/// itself or the network failed, or nothing answered in time), and nothing
/// about its bedside: such a host is asked again on the next try. Not
/// installed, no daemon, or another protocol are about its bedside.
pub(super) fn unreachable(error: &crate::Error) -> bool {
    match error {
        crate::Error::SystemLoad(Error::Bedside(error)) => {
            matches!(error.failure(), Failure::Transport | Failure::Timeout)
        }
        _ => false,
    }
}

/// Records that `host` answered through bedside.
pub(super) fn record_found(host: &Host) {
    missing().remove(host);
}

fn missing() -> std::sync::MutexGuard<'static, Missing> {
    MISSING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// When each host without bedside is asked again.
#[derive(Debug, Default)]
pub(super) struct Missing(HashMap<Host, Instant>);

impl Missing {
    /// Whether `host` may be asked at `now`: one bedside can serve, not
    /// found missing lately.
    pub(super) fn due(&self, host: &Host, now: Instant) -> bool {
        matches!(host, Host::Local | Host::Ssh(_))
            && self.0.get(host).is_none_or(|again| now >= *again)
    }

    pub(super) fn insert(&mut self, host: &Host, now: Instant) {
        let wait = match host {
            Host::Local => MISSING_LOCAL,
            _ => MISSING_SSH,
        };
        self.0.insert(host.clone(), now + wait);
    }

    pub(super) fn insert_retry(&mut self, host: &Host, now: Instant) {
        self.0.insert(host.clone(), now + RETRY_UNREACHABLE);
    }

    pub(super) fn remove(&mut self, host: &Host) {
        self.0.remove(host);
    }
}

/// Subscribes `client`, with events when `events`: a daemon that refuses
/// them hands the connection back, which then subscribes without. Whether
/// the subscription has events too.
fn subscribe(client: Client, events: bool) -> Result<(Subscription, bool)> {
    if !events {
        return Ok((
            client.subscribe().map_err(|error| failed(error.into()))?,
            false,
        ));
    }
    match client.subscribe_events() {
        Ok(live) => Ok((live, true)),
        Err(refused) => match refused.into_parts() {
            (error, Some(client)) => {
                tracing::debug!(
                    category = "system-load",
                    %error,
                    "a bedside daemon refused events; reading it without"
                );
                Ok((
                    client.subscribe().map_err(|error| failed(error.into()))?,
                    false,
                ))
            }
            (error, None) => Err(failed(error)),
        },
    }
}

/// `error` as a load error: a daemon of another protocol version, which
/// says so in its hello, is [`Error::BedsideProtocol`], so the host shows
/// which side to upgrade.
pub(super) fn failed(error: ConnError) -> crate::Error {
    match error {
        ConnError::Version { daemon } => Error::BedsideProtocol(Some(daemon)),
        error => Error::Bedside(error),
    }
    .into()
}

pub(super) struct Bedside {
    /// Live samples, shared with the host's other features; over SSH it
    /// owns `ssh`, killed and reaped once the last holder drops it.
    link: std::sync::Arc<Link>,
    host: Described,
    /// How often the daemon samples.
    interval: Duration,
    /// When the newest sample read was taken, Unix seconds by the host's
    /// clock.
    time: i64,
    /// The stored history read on connecting, until the worker takes it.
    backfill: Option<Backfill>,
    /// The shared SSH connection generation when this link opened, so a
    /// master retirement/reconnect invalidates and reopens it.
    ssh_generation: Option<u64>,
    /// The daemon's info, shared with every glance.
    info: std::sync::Arc<Info>,
    /// The newest sample read, whole.
    last: Option<OwnedSample>,
    /// The counts no sample carries.
    counter: glance::Counter,
    /// The CPU's recent shares.
    recent: glance::Recent,
}

impl Bedside {
    /// Connects to `host`'s bedside, reads the sparklines' window from its
    /// history (`gpu`: each card's too) and subscribes to its samples;
    /// fails when the host has none, it is not running, or it speaks
    /// another protocol. May wait up to [`STEP_TIMEOUT`] for each answer:
    /// call it off the UI thread. Once open, `host`'s other features find
    /// the connection ([`link`]).
    pub(super) fn open(host: &Host, gpu: bool) -> Result<Self> {
        let source = Self::connect(host, gpu)?;
        register(host, &source.link);
        crate::capacity::fill_from_bedside(host, std::sync::Arc::downgrade(&source.link));
        Ok(source)
    }

    fn connect(host: &Host, gpu: bool) -> Result<Self> {
        let now = SystemTime::now();
        match host {
            Host::Local => {
                let client = Client::connect(&Addr::default_local()).map_err(failed)?;
                let home = crate::config::home().ok();
                Self::start(client, None, home.as_deref(), gpu, now)
            }
            Host::Ssh(target) => {
                let generation = sheprd_client::shared_generation(target);
                let (mut command, channel) = sheprd_client::shared_script_command(
                    target,
                    SCRIPT,
                    sheprd_client::SshLane::Quick,
                )?;
                command.stderr(Stdio::null());
                let client = Client::over_command(command).map_err(failed)?;
                let mut source = Self::start(client, channel, None, gpu, now)?;
                source.ssh_generation = Some(generation);
                Ok(source)
            }
            _ => Err(Error::BedsideUnsupported.into()),
        }
    }

    /// Reads the daemon's info and history up to `now`, and subscribes;
    /// `channel` carries the connection, if one does. `home` is the home
    /// directory, when known, whose filesystem is the disk shown; else it
    /// is guessed. A daemon that says it pushes events is subscribed to
    /// them too.
    pub(super) fn start(
        mut client: Client,
        channel: Option<sheprd_client::SshChannel>,
        home: Option<&std::path::Path>,
        gpu: bool,
        now: SystemTime,
    ) -> Result<Self> {
        // On failure the client is dropped, and with it `ssh`, before
        // `channel` goes.
        client.set_timeout(Some(STEP_TIMEOUT));
        let info = client.info().map_err(failed)?;
        if info.proto() != Some(proto::VERSION) {
            return Err(Error::BedsideProtocol(info.proto()).into());
        }
        let host = Described::new(&info, home);
        let backfill = Backfill::query(&mut client, host.usage_series(), gpu, now);
        let interval = info.interval_duration().unwrap_or(cadence::BEDSIDE_DEFAULT);
        let (live, events) = subscribe(client, info.serves_events())?;
        let shared = std::sync::Arc::new(info.clone());
        Ok(Self {
            info: shared,
            last: None,
            counter: glance::Counter::default(),
            recent: glance::Recent::default(),
            link: std::sync::Arc::new(Link::new(info, live, events, channel)),
            host,
            interval,
            time: 0,
            backfill,
            ssh_generation: None,
        })
    }

    /// Whether this SSH bedside link was opened under an older shared master
    /// generation and should be dropped and reopened on the current one.
    pub(super) fn stale_ssh(&self, host: &Host) -> bool {
        matches!(
            (host, self.ssh_generation),
            (Host::Ssh(target), Some(generation))
                if sheprd_client::shared_generation(target) != generation
        )
    }

    #[cfg(test)]
    pub(super) fn set_ssh_generation(&mut self, generation: u64) {
        self.ssh_generation = Some(generation);
    }

    /// Reads the newest sample the daemon sent since the last call, waiting
    /// in short slices up to [`sample_wait`] so pending requests, event drains,
    /// and cancellation checks interleave cleanly rather than blocking behind
    /// the shared subscription lock. `gpu` reads the host's cards too.
    #[cfg(test)]
    pub(super) fn sample(&mut self, gpu: bool) -> Result<Sample> {
        self.sample_until(gpu, &|| false)
    }

    /// As [`Self::sample`], stopping early once `stop()` returns true.
    pub(super) fn sample_until(&mut self, gpu: bool, stop: &dyn Fn() -> bool) -> Result<Sample> {
        let deadline = Instant::now() + sample_wait(self.interval);
        let sample = loop {
            if stop() {
                return Err(failed(ConnError::Closed));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(failed(ConnError::Timeout));
            }
            let mut subscription = self.link.acquire_sampler(left).map_err(failed)?;
            if stop() {
                return Err(failed(ConnError::Closed));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(failed(ConnError::Timeout));
            }
            let slice = left.min(SAMPLE_SLICE);
            match subscription.latest_or_wait(Some(slice)) {
                Ok(live) => {
                    self.time = live.time();
                    self.last = Some(live.to_owned());
                    self.recent
                        .push(self.last.as_ref().and_then(|last| last.cpu()));
                    let sample = self.host.sample(&live, gpu);
                    // The events that came with it; a closed connection shows at
                    // the next sample.
                    if self.link.has_events()
                        && let Ok(drained) = subscription.drain_events()
                    {
                        self.link.record_drained(drained);
                    }
                    break sample;
                }
                Err(ConnError::Timeout) => {
                    if self.link.has_events()
                        && let Ok(drained) = subscription.drain_events()
                    {
                        self.link.record_drained(drained);
                    }
                    // Release the lease so waiting requests or event drains run
                    // before the next slice.
                    drop(subscription);
                }
                Err(error) => return Err(failed(error)),
            }
        };
        self.counter.refresh(&self.link, Instant::now());
        Ok(sample)
    }

    /// The newest sample whole, with the daemon's info and counts; None
    /// before the first.
    pub(super) fn glance(&self) -> Option<Glance> {
        Some(Glance {
            info: self.info.clone(),
            sample: self.last.clone()?,
            counts: self.counter.counts,
            recent: self.recent.shared.clone(),
        })
    }

    /// How often the daemon samples (its info's `interval`).
    pub(super) fn interval(&self) -> Duration {
        self.interval
    }

    /// When the newest sample read was taken, Unix milliseconds by the
    /// host's clock; None before the first.
    pub(super) fn time(&self) -> Option<i64> {
        (self.time > 0).then(|| self.time.saturating_mul(1_000))
    }

    /// The history read on connecting, once.
    pub(super) fn take_backfill(&mut self) -> Option<Backfill> {
        self.backfill.take()
    }

    /// The connection, as other features find it.
    #[cfg(test)]
    pub(super) fn link(&self) -> &std::sync::Arc<Link> {
        &self.link
    }
}
