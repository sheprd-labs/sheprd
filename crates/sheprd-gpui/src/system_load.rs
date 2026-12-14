//! CPU, memory and GPU of each host the window lists, for the status bar and
//! the sidebar's host rows. Every host has its own worker thread sampling it every
//! couple of seconds (`[system_load] interval`, `cadence`): this machine through `sysinfo`, a remote host over one
//! SSH shell (PowerShell on a Windows host), and a WSL distribution over one
//! `wsl.exe` shell, kept open between samples. With `[features] bedside` on,
//! this machine and SSH hosts that run a bedside daemon are read from it
//! instead (`bedside`). The UI thread only starts and stops
//! workers and takes their samples on later ticks, so a slow or unreachable
//! host never blocks rendering or delays another host.
// i18n: migrated

// Each host's bedside connection, which other features share (`link`).
#[cfg(feature = "bedside")]
pub(crate) mod bedside;
mod cadence;
mod error;
mod gpu;
mod history;
mod hosted;
pub(crate) mod hues;
mod live;
#[cfg(all(feature = "bedside", test))]
pub(crate) use live::Hint as LiveHint;
#[cfg(feature = "bedside")]
pub(crate) use live::Live;
pub(crate) use live::publish;
mod render;
mod sample;
mod windows;

#[cfg(test)]
mod tests;

// Each window's config turns bedside sampling on or off.
#[cfg(feature = "bedside")]
pub(crate) use bedside::set_enabled as set_bedside;
// ... and how often hosts are sampled.
pub(crate) use cadence::set as set_interval;
pub(crate) use error::Error;
// A host's load as data, for the layouts that draw it themselves.
pub(crate) use hosted::host_load;
// A bedside host's newest sample whole, for its tooltip and monitor.
#[cfg(feature = "bedside")]
pub(crate) use bedside::Glance;
/// No glance without bedside.
#[cfg(not(feature = "bedside"))]
#[derive(Debug, PartialEq)]
pub(crate) enum Glance {}

use crate::{
    Result,
    host_feed::{self, Feed, Reader},
    usage::{Host, Shell},
    windows_host::Session as WindowsSession,
};
pub(crate) use render::{
    CPU_WARN, DISK_WARN, GPU_WARN, MEMORY_WARN, VRAM_WARN, disk_line, gauges, gpu_line, line,
    severity, storage, tooltip, tooltip_text, uptime,
};
// The control socket reads samples too.
pub(crate) use sample::Sample;
// Settings' live preview and tests build samples with a GPU or disk.
pub(crate) use gpu::Gpu;
pub(crate) use history::HISTORY;
use history::Trend;
pub(crate) use sample::{Disk, Memory};
use sample::{Os, Ticks};
use sheprd_remote_control::disk::HomeDisk;
use std::{
    collections::HashMap,
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// A host that could not be reached is tried again after this long.
const RETRY: Duration = Duration::from_secs(30);
/// macOS hosts spend one second of this measuring CPU.
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// Each host takes a thread and a shell kept open. A fleet of dozens of
/// hosts all get one; an unbounded endpoint list still cannot start more.
const HOST_LIMIT: usize = 64;

/// Where samples come from.
enum Source {
    Local {
        /// Boxed: far larger than a remote shell's state.
        system: Box<sysinfo::System>,
        /// CPU usage is measured between two refreshes, so the first has none.
        primed: bool,
        disk: HomeDisk,
        gpu: gpu::Local,
    },
    Remote {
        shell: Shell,
        os: Os,
        ticks: Option<Ticks>,
    },
    /// This machine's or an SSH host's bedside daemon (`[features] bedside`).
    #[cfg(feature = "bedside")]
    Bedside(Box<bedside::Bedside>),
    /// A demo host: made-up numbers that move, from no machine.
    Demo {
        /// Samples taken, which set where the numbers are.
        count: u32,
    },
    /// A Windows SSH host, through PowerShell.
    Windows {
        session: WindowsSession,
        target: String,
        /// Whether the session's script probes the GPU.
        gpu: bool,
        /// How often the script answers.
        every: Duration,
        ticks: Option<Ticks>,
    },
}

impl Source {
    /// `windows` is whether `host` answered as a Windows host before, so a
    /// reconnect goes straight to PowerShell. `gpu` is whether a Windows
    /// host's script probes its cards.
    fn open(host: &Host, windows: bool, gpu: bool) -> Result<Self> {
        // A host running bedside answers from it. One without, or whose
        // daemon is down, is read directly; when that works, bedside is
        // missing there rather than the host being unreachable, and it is
        // not asked again for a while.
        #[cfg(feature = "bedside")]
        if only(host) {
            return Self::open_bedside_only(host, gpu);
        }
        #[cfg(feature = "bedside")]
        if !windows && !Self::demo(host) && bedside::wanted(host, Instant::now()) {
            match bedside::Bedside::open(host, gpu) {
                Ok(source) => {
                    bedside::record_found(host);
                    return Ok(Self::Bedside(Box::new(source)));
                }
                Err(error) => {
                    let direct = Self::open_direct(host, windows, gpu);
                    if direct.is_ok() {
                        bedside::record_failure(host, &error, Instant::now());
                    }
                    return direct;
                }
            }
        }
        Self::open_direct(host, windows, gpu)
    }

    /// `host`'s bedside, and nothing else: a host no window is connected
    /// to is read only from its daemon, never by commands over SSH, and
    /// one found without a daemon is asked again when `wanted` says.
    #[cfg(feature = "bedside")]
    fn open_bedside_only(host: &Host, gpu: bool) -> Result<Self> {
        let now = Instant::now();
        if !bedside::wanted(host, now) {
            return Err(Error::BedsideUnsupported.into());
        }
        match bedside::Bedside::open(host, gpu) {
            Ok(source) => {
                bedside::record_found(host);
                Ok(Self::Bedside(Box::new(source)))
            }
            Err(error) => {
                if !bedside::unreachable(&error) {
                    bedside::record_missing(host, &error, now);
                }
                Err(error)
            }
        }
    }

    /// Whether `host` shows made-up numbers rather than a machine's.
    #[cfg(feature = "bedside")]
    fn demo(host: &Host) -> bool {
        matches!(host, Host::Demo) || (matches!(host, Host::Local) && crate::demo::active())
    }

    /// `host` without its bedside: `sysinfo`, a shell, or PowerShell.
    fn open_direct(host: &Host, windows: bool, gpu: bool) -> Result<Self> {
        match host {
            // The demo samples no machine, its own computer included.
            Host::Demo => Ok(Self::Demo { count: 0 }),
            Host::Local if crate::demo::active() => Ok(Self::Demo { count: 0 }),
            Host::Local => Ok(Self::Local {
                system: Box::new(sysinfo::System::new()),
                primed: false,
                disk: HomeDisk::open(),
                gpu: gpu::Local::open(),
            }),
            Host::Ssh(target) if windows => Self::windows(target, gpu),
            // A Windows host's `cmd.exe` or PowerShell cannot start `/bin/sh`,
            // and Git Bash there names itself `MINGW64_NT-…`, which no POSIX
            // step reads; either is then tried through PowerShell. When that
            // fails too, the POSIX failure is the one reported.
            Host::Ssh(target) => Self::remote(Shell::connect(target).map_err(crate::Error::from))
                .or_else(|posix| Self::windows(target, gpu).map_err(|_| posix)),
            // A distribution is sampled as a Linux host, through `wsl.exe`.
            Host::Wsl(distro) => {
                Self::remote(Shell::connect_wsl(distro).map_err(crate::Error::from))
            }
            #[cfg(all(feature = "azure", unix))]
            Host::Azure { account, id } => Self::remote(azure_shell(account, id)),
            // A remote shell needs a Unix client, as an SSH host's does.
            #[cfg(all(feature = "azure", not(unix)))]
            Host::Azure { .. } => Err(crate::Error::CloudHostUnsupported),
        }
    }

    fn remote(shell: Result<Shell>) -> Result<Self> {
        let mut shell = shell.map_err(remote)?;
        let uname = shell.run("uname -s", STEP_TIMEOUT).map_err(remote)?;
        let os = Os::from_uname(&uname.stdout)
            .ok_or_else(|| Error::Unsupported(uname.stdout.trim().chars().take(32).collect()))?;
        Ok(Self::Remote {
            shell,
            os,
            ticks: None,
        })
    }

    /// A Windows host's PowerShell, which must give one answer that reads as
    /// a sample before it counts as one: an SSH failure, or a host with no
    /// PowerShell, gives none. Answers come a period apart, so its counters
    /// measure CPU usage up to the next.
    fn windows(target: &str, gpu: bool) -> Result<Self> {
        let every = cadence::interval(cadence::setting(), None);
        let mut session =
            WindowsSession::connect(target, &windows::script(gpu, every)).map_err(remote)?;
        let text = session.sample(STEP_TIMEOUT).map_err(remote)?;
        let ticks = sample::parse(&text, None)?.ticks;
        Ok(Self::Windows {
            session,
            target: target.to_owned(),
            gpu,
            every,
            ticks,
        })
    }

    fn is_bedside(&self) -> bool {
        self.bedside_interval().is_some()
    }

    /// How often the host's bedside daemon samples, when it is read
    /// through one.
    fn bedside_interval(&self) -> Option<Duration> {
        #[cfg(feature = "bedside")]
        if let Self::Bedside(source) = self {
            return Some(source.interval());
        }
        None
    }

    /// When the last sample was taken, Unix milliseconds: the daemon's
    /// clock for a bedside host, so its live samples and its stored
    /// history fall in the same sparkline bars; now for any other.
    fn time(&self) -> i64 {
        #[cfg(feature = "bedside")]
        if let Self::Bedside(source) = self
            && let Some(time) = source.time()
        {
            return time;
        }
        now_millis()
    }

    /// A bedside host's newest sample whole; None for any other.
    fn glance(&self) -> Option<std::sync::Arc<Glance>> {
        #[cfg(feature = "bedside")]
        if let Self::Bedside(source) = self {
            return source.glance().map(std::sync::Arc::new);
        }
        None
    }

    /// Fills `trend` from the history a bedside daemon gave on connecting.
    fn backfill(&mut self, trend: &mut Trend) {
        #[cfg(feature = "bedside")]
        if let Self::Bedside(source) = self
            && let Some(backfill) = source.take_backfill()
        {
            backfill.fill(trend);
        }
        #[cfg(not(feature = "bedside"))]
        let _ = trend;
    }

    /// `gpu` probes the host's cards too; without it no GPU tool runs.
    #[cfg(any(feature = "bedside", test))]
    fn sample(&mut self, gpu: bool) -> Result<Sample> {
        self.sample_until(gpu, &|| false)
    }

    /// As [`Self::sample`], stopping long bedside sample waits early when
    /// `stop()` returns true.
    fn sample_until(&mut self, gpu: bool, stop: &dyn Fn() -> bool) -> Result<Sample> {
        #[cfg(not(feature = "bedside"))]
        let _ = stop;
        match self {
            #[cfg(feature = "bedside")]
            Self::Bedside(source) => source.sample_until(gpu, stop),
            Self::Demo { count } => {
                *count = count.wrapping_add(1);
                Ok(demo_sample(*count))
            }
            Self::Local {
                system,
                primed,
                disk,
                gpu: cards,
            } => {
                system.refresh_cpu_usage();
                system.refresh_memory();
                let cpu = std::mem::replace(primed, true)
                    .then(|| system.global_cpu_usage().clamp(0., 100.));
                let load = sysinfo::System::load_average();
                Ok(Sample {
                    cpu,
                    memory: Some(Memory {
                        used: system.used_memory(),
                        total: system.total_memory(),
                    })
                    .filter(|memory| memory.total > 0),
                    cores: u32::try_from(system.cpus().len())
                        .ok()
                        .filter(|cores| *cores > 0),
                    // Windows keeps no load average; sysinfo reports zeros.
                    load: (!cfg!(windows)).then_some([
                        load.one as f32,
                        load.five as f32,
                        load.fifteen as f32,
                    ]),
                    disk: disk.sample(),
                    uptime: Some(sysinfo::System::uptime()).filter(|seconds| *seconds > 0),
                    gpu: if gpu { cards.sample() } else { None },
                })
            }
            Self::Remote { shell, os, ticks } => {
                let output = shell.run(&os.command(gpu), STEP_TIMEOUT).map_err(remote)?;
                let answer = sample::parse(&output.stdout, *ticks)?;
                *ticks = answer.ticks;
                Ok(answer.sample)
            }
            Self::Windows {
                session,
                target,
                gpu: probing,
                every,
                ticks,
            } => {
                // The script knows whether to probe the GPU, and how often
                // to answer, from its start.
                let wanted = cadence::interval(cadence::setting(), None);
                if *probing != gpu || *every != wanted {
                    *session = WindowsSession::connect(target, &windows::script(gpu, wanted))
                        .map_err(remote)?;
                    *probing = gpu;
                    *every = wanted;
                }
                let text = session
                    .sample(windows_sample_timeout(*every))
                    .map_err(remote)?;
                let answer = sample::parse(&text, *ticks)?;
                *ticks = answer.ticks;
                Ok(answer.sample)
            }
        }
    }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

/// A demo host's `count`th sample: busy, with CPU rising and falling as
/// agents work, and plenty of memory and disk.
fn demo_sample(count: u32) -> Sample {
    const GIB: u64 = 1 << 30;
    let wave = [38., 52., 71., 64., 47., 58., 83., 66.];
    Sample {
        cpu: Some(wave[count as usize % wave.len()]),
        memory: Some(Memory {
            used: 21 * GIB + u64::from(count % 5) * GIB / 2,
            total: 64 * GIB,
        }),
        cores: Some(12),
        load: Some([4.2, 3.8, 3.1]),
        disk: Some(Disk {
            available: 412 * GIB,
            total: 1024 * GIB,
        }),
        uptime: Some(9 * 86_400 + 3_600),
        gpu: None,
    }
}

/// An Azure machine's `sh`, through the command its connection uses; see
/// `crate::azure::monitor_command`.
#[cfg(all(feature = "azure", unix))]
fn azure_shell(account: &str, id: &str) -> Result<Shell> {
    let mut command = crate::azure::monitor_command(account, id)?;
    command
        .arg("exec /bin/sh -s")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    Ok(Shell::start(command)?)
}

/// How long a worker waits for a Windows PowerShell sample whose script
/// sleeps for `every` between answers: the script's rounded sleep plus
/// [`STEP_TIMEOUT`] for running the CIM/GPU probes.
fn windows_sample_timeout(every: Duration) -> Duration {
    windows::sleep(every).saturating_add(STEP_TIMEOUT)
}

fn remote(error: impl Into<crate::Error>) -> crate::Error {
    Error::Remote(Box::new(error.into())).into()
}

/// Tells a worker to stop, waking it from its wait between samples. The
/// listening-port scanners stop the same way.
#[derive(Default)]
pub(crate) struct Stop {
    stopped: Mutex<bool>,
    changed: Condvar,
}

impl Stop {
    pub(crate) fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    pub(crate) fn stopped(&self) -> bool {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until `due`; false once stopped.
    pub(crate) fn wait(&self, due: Instant) -> bool {
        let mut stopped = self.stopped.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if *stopped {
                return false;
            }
            let now = Instant::now();
            if now >= due {
                return true;
            }
            stopped = self
                .changed
                .wait_timeout(stopped, due - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Every host's sampler, shared by the windows that show it.
static FEEDS: std::sync::LazyLock<host_feed::Pool<Host, Taken>> =
    std::sync::LazyLock::new(host_feed::Pool::default);

/// Whether each window's samplers should probe GPUs, by window, read before
/// each sample so turning `show_gpu_load` on or off needs no new worker. A
/// worker probes while any window asks: a window whose settings have not
/// caught up yet (a reload waits while it shows Themes) cannot turn the GPU
/// off for the others.
static GPU: std::sync::LazyLock<Mutex<HashMap<u64, bool>>> =
    std::sync::LazyLock::new(Mutex::default);

/// Each [`SystemLoad`]'s hosts, by its id, and whether it wants each read
/// only from its bedside ([`SystemLoad::poll_with`]).
static ONLY: std::sync::LazyLock<Mutex<HashMap<u64, HashMap<Host, bool>>>> =
    std::sync::LazyLock::new(Mutex::default);

/// Whether `host` is read only from its bedside: some window wants it so,
/// and none reads it otherwise.
#[cfg(feature = "bedside")]
fn only(host: &Host) -> bool {
    let wants = ONLY.lock().unwrap_or_else(PoisonError::into_inner);
    let mut asked = wants
        .values()
        .filter_map(|hosts| hosts.get(host))
        .peekable();
    asked.peek().is_some() && asked.all(|only| *only)
}

fn gpu_wanted() -> bool {
    GPU.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .any(|wanted| *wanted)
}

/// A worker's sample, where it came from, and the host's recent history,
/// which the worker keeps so that every window shows all of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Taken {
    pub sample: Sample,
    /// Read from the host's bedside daemon.
    pub bedside: bool,
    pub trend: Trend,
    /// How long the worker waits before its next sample.
    pub interval: Option<Duration>,
    /// The sample whole, from a bedside daemon.
    pub glance: Option<std::sync::Arc<Glance>>,
}

fn spawn(host: Host) -> Option<Reader<Taken>> {
    FEEDS.read(&host.clone(), 4, move |feed| {
        let spawned = thread::Builder::new()
            .name("herdr-system-load".into())
            .spawn(move || run(&host, &feed));
        if let Err(error) = &spawned {
            tracing::warn!(category = "system-load", %error, "could not start a CPU and memory worker");
        }
        spawned.is_ok()
    })
}

/// Keeps a host's sparkline [`Trend`] tagged with the clock that supplied its
/// timestamps (daemon clock for bedside, local wall clock for direct reads).
/// Switching clocks resets the trend so clock skew between hosts cannot freeze
/// the graph.
#[derive(Default)]
struct ClockedTrend {
    trend: Trend,
    bedside: Option<bool>,
}

impl ClockedTrend {
    /// Switches clock domain if needed, returning `true` when the previous
    /// trend was cleared.
    fn switch_clock(&mut self, bedside: bool) -> bool {
        if self
            .bedside
            .replace(bedside)
            .is_some_and(|was| was != bedside)
        {
            self.trend = Trend::default();
            true
        } else {
            false
        }
    }

    fn record(&mut self, source: &mut Source, sample: &Sample) -> Trend {
        self.switch_clock(source.is_bedside());
        source.backfill(&mut self.trend);
        self.trend.record(source.time(), sample);
        self.trend.clone()
    }
}

fn run(host: &Host, feed: &Feed<Taken>) {
    let mut source: Option<Source> = None;
    // Once a host answers through PowerShell it stays a Windows host.
    let mut windows = false;
    // Kept across reconnects on the same clock, so a bedside daemon's history
    // fills the gap; reset when switching between bedside and direct clocks.
    let mut trend = ClockedTrend::default();
    loop {
        if feed.stopped() {
            return;
        }
        let gpu = gpu_wanted();
        #[cfg(feature = "bedside")]
        reconsider(host, &mut source, Instant::now(), gpu);
        let opened = match source.take() {
            Some(source) => Ok(source),
            None => Source::open(host, windows, gpu),
        };
        let result = opened.and_then(|mut opened| {
            windows |= matches!(opened, Source::Windows { .. });
            let bedside = opened.is_bedside();
            let interval = cadence::interval(cadence::setting(), opened.bedside_interval());
            let stop = || {
                #[cfg(feature = "bedside")]
                {
                    feed.stopped() || !bedside::enabled()
                }
                #[cfg(not(feature = "bedside"))]
                {
                    feed.stopped()
                }
            };
            match opened.sample_until(gpu, &stop) {
                Ok(sample) => {
                    let recorded = trend.record(&mut opened, &sample);
                    let glance = opened.glance();
                    source = Some(opened);
                    Ok(Taken {
                        sample,
                        bedside,
                        trend: recorded,
                        interval: Some(interval),
                        glance,
                    })
                }
                Err(error) => {
                    #[cfg(feature = "bedside")]
                    if bedside && !feed.stopped() && bedside::enabled() {
                        // Drop the dead bedside link before opening direct reads
                        // so other features stop using the failed subscription.
                        drop(opened);
                        return fallback_after_bedside_failure(
                            host,
                            error,
                            &mut windows,
                            gpu,
                            &mut source,
                            &mut trend,
                        );
                    }
                    // A failed remote step leaves the shell unusable; reconnect.
                    if matches!(opened, Source::Local { .. }) {
                        source = Some(opened);
                    }
                    Err(error)
                }
            }
        });
        if let Ok(taken) = &result {
            crate::capacity::record(host, &taken.sample, SystemTime::now());
        }
        let due = Instant::now() + wait_after(&result);
        if !feed.publish(result) || !feed.wait(due) {
            return;
        }
    }
}

/// Falls back to direct sampling when a live bedside subscription stops
/// producing samples, recording a bedside backoff when direct reads succeed
/// so the host recovers fresh load readings instead of retrying the broken
/// daemon on every tick.
#[cfg(feature = "bedside")]
fn fallback_after_bedside_failure(
    host: &Host,
    bedside_error: crate::Error,
    windows: &mut bool,
    gpu: bool,
    source: &mut Option<Source>,
    trend: &mut ClockedTrend,
) -> Result<Taken> {
    let Ok(mut direct) = Source::open_direct(host, *windows, gpu) else {
        return Err(bedside_error);
    };
    bedside::record_failure(host, &bedside_error, Instant::now());
    *windows |= matches!(direct, Source::Windows { .. });
    let interval = cadence::interval(cadence::setting(), None);
    let sample = direct.sample(gpu);
    let result = sample.map(|sample| {
        let recorded = trend.record(&mut direct, &sample);
        Taken {
            sample,
            bedside: false,
            trend: recorded,
            interval: Some(interval),
            glance: None,
        }
    });
    if result.is_ok() || matches!(direct, Source::Local { .. }) {
        *source = Some(direct);
    }
    result
}

/// How long a worker waits after `result`: its interval after a sample,
/// and [`RETRY`] after a failure, so a host that cannot be reached, or
/// answers too slowly, is not dialled again on every tick.
fn wait_after(result: &Result<Taken>) -> Duration {
    match result {
        Ok(taken) => taken.interval.unwrap_or(cadence::DEFAULT),
        Err(_) => RETRY,
    }
}

/// Moves `host`'s open source to or from its bedside daemon when
/// `[features] bedside` was turned off or on, when an SSH host's shared
/// master generation changed, or when a host found without one is due to be
/// asked again. A host still without one keeps its source, so its CPU
/// counters and shell carry on.
#[cfg(feature = "bedside")]
fn reconsider(host: &Host, source: &mut Option<Source>, now: Instant, gpu: bool) {
    reconsider_with(host, source, now, gpu, bedside::enabled());
}

#[cfg(feature = "bedside")]
fn reconsider_with(
    host: &Host,
    source: &mut Option<Source>,
    now: Instant,
    gpu: bool,
    enabled: bool,
) {
    match source {
        Some(Source::Bedside(bedside)) if !enabled || bedside.stale_ssh(host) => {
            *source = None;
        }
        Some(Source::Local { .. } | Source::Remote { .. })
            if enabled && bedside::wanted(host, now) =>
        {
            match bedside::Bedside::open(host, gpu) {
                Ok(opened) => {
                    bedside::record_found(host);
                    *source = Some(Source::Bedside(Box::new(opened)));
                }
                Err(error) => bedside::record_failure(host, &error, now),
            }
        }
        _ => {}
    }
}

/// One host's samples: the latest, and recent CPU and GPU usage for
/// sparklines.
#[derive(Clone, Default)]
pub(crate) struct Reading {
    latest: Option<Sample>,
    /// Recent CPU and GPU usage.
    trend: Trend,
    /// Why the latest sample failed; the last good one stays shown.
    error: Option<String>,
    /// The latest sample came from the host's bedside daemon.
    bedside: bool,
    /// How often the host is sampled, as its worker last said.
    interval: Option<Duration>,
    /// The latest sample whole, from a bedside daemon.
    glance: Option<std::sync::Arc<Glance>>,
}

impl Reading {
    /// A reading that took `samples` in order, for drawing without a host.
    pub fn sampled(samples: impl IntoIterator<Item = Sample>) -> Self {
        let mut reading = Self::default();
        for sample in samples {
            reading.apply(&Ok(sample));
        }
        reading
    }

    pub fn latest(&self) -> Option<&Sample> {
        self.latest.as_ref()
    }

    /// Recent CPU usage, a bar per [`history::BAR`], oldest first.
    pub fn history(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.trend.cpu.values()
    }

    /// Recent GPU usage, oldest first; empty on a host without one.
    pub fn gpu_history(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.trend.gpu.values()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether the latest sample came from the host's bedside daemon.
    pub fn bedside(&self) -> bool {
        self.bedside
    }

    /// The latest sample whole, while the host is read through bedside.
    #[cfg(feature = "bedside")]
    pub fn glance(&self) -> Option<&std::sync::Arc<Glance>> {
        self.glance.as_ref()
    }

    /// How often the host is sampled; None until its worker answers.
    pub fn interval(&self) -> Option<Duration> {
        self.interval
    }

    /// Takes a worker's answer, with the history it keeps. True as for
    /// [`Self::apply`], or when the sample's source changed.
    fn take(&mut self, answer: &Result<Taken>) -> bool {
        match answer {
            Ok(taken) => {
                let moved = std::mem::replace(&mut self.bedside, taken.bedside) != taken.bedside;
                self.interval = taken.interval;
                self.glance.clone_from(&taken.glance);
                self.trend.clone_from(&taken.trend);
                self.show(taken.sample) || moved
            }
            Err(error) => self.fail(error),
        }
    }

    /// Takes a sample with no history of its own, a bar per sample (a
    /// drawing fixture). True when it changes what a host shows at a
    /// glance: its first sample, or a failure starting or ending; a newer
    /// sample of a host already shown is not.
    fn apply(&mut self, result: &Result<Sample>) -> bool {
        match result {
            Ok(sample) => {
                self.trend.cpu.push(sample.cpu);
                match sample.gpu {
                    Some(gpu) => self.trend.gpu.push(gpu.busy),
                    None => self.trend.gpu.clear(),
                }
                self.show(*sample)
            }
            Err(error) => self.fail(error),
        }
    }

    /// Shows `sample` as the latest, as [`Self::apply`] says.
    fn show(&mut self, sample: Sample) -> bool {
        let first = self.latest.is_none();
        let failed = self.error.take().is_some();
        self.latest = Some(sample);
        first || failed
    }

    /// Takes a failed sample; true when the host was not failing before.
    fn fail(&mut self, error: &crate::Error) -> bool {
        // The display boundary: the cause says what went wrong remotely.
        self.error
            .replace(crate::i18n::errors::with_causes(error))
            .is_none()
    }
}

#[derive(Default)]
struct Monitor {
    /// None once its thread could not start.
    worker: Option<Reader<Taken>>,
    reading: Reading,
    /// Read only from its bedside: shown once it has a sample, so a host
    /// without one shows nothing, as before.
    only: bool,
}

/// Every sampled host's reading, keyed by host.
pub(crate) struct SystemLoad {
    /// Which window's wish [`GPU`] holds.
    id: u64,
    monitors: HashMap<Host, Monitor>,
    /// Newer samples taken since [`Self::poll`] last reported a change.
    pending: bool,
    /// When [`Self::poll`] last reported newer samples.
    reported: Option<Instant>,
}

impl Default for SystemLoad {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            monitors: HashMap::new(),
            pending: false,
            reported: None,
        }
    }
}

impl Drop for SystemLoad {
    fn drop(&mut self) {
        GPU.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
        ONLY.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

impl SystemLoad {
    pub fn get(&self, host: &Host) -> Option<&Reading> {
        self.monitors
            .get(host)
            .filter(|monitor| !monitor.only || monitor.reading.latest().is_some())
            .map(|monitor| &monitor.reading)
    }

    /// Records `sample` for `host` as if its worker had answered; no worker
    /// is started for it.
    #[cfg(any(test, feature = "integration-test"))]
    pub fn record(&mut self, host: Host, sample: Sample) {
        self.monitors
            .entry(host)
            .or_default()
            .reading
            .apply(&Ok(sample));
    }

    /// Records `sample` for `host` with its bedside `glance`, as a bedside
    /// worker's answer; no worker is started for it.
    #[cfg(all(test, feature = "bedside"))]
    pub fn record_glance(&mut self, host: Host, sample: Sample, glance: std::sync::Arc<Glance>) {
        let reading = &mut self.monitors.entry(host).or_default().reading;
        reading.take(&Ok(Taken {
            sample,
            bedside: true,
            glance: Some(glance),
            ..Taken::default()
        }));
    }

    /// Samples exactly `hosts` (at most [`HOST_LIMIT`]): starts workers for
    /// new ones, stops and forgets the rest, and takes finished samples.
    /// `gpu` has them probe GPUs from their next sample on. Returns whether
    /// the window should draw again.
    ///
    /// Every host samples on its own clock, so with many hosts a sample
    /// lands every few frames. Newer samples of hosts already shown are
    /// therefore reported at most once per interval of the most often
    /// sampled host (`cadence::redraw`), drawing them all together; a host
    /// added, dropped, answering for the first time, or starting or ending
    /// a failure is reported at once.
    pub fn poll(&mut self, hosts: impl IntoIterator<Item = Host>, gpu: bool) -> bool {
        self.poll_with(hosts, Vec::new(), gpu)
    }

    /// [`Self::poll`], and `only` too, read only from their bedside
    /// daemons; one without is not shown.
    pub fn poll_with(
        &mut self,
        hosts: impl IntoIterator<Item = Host>,
        only: Vec<Host>,
        gpu: bool,
    ) -> bool {
        let hosts: Vec<Host> = hosts.into_iter().collect();
        let only: Vec<Host> = only
            .into_iter()
            .filter(|host| !hosts.contains(host))
            .collect();
        ONLY.lock().unwrap_or_else(PoisonError::into_inner).insert(
            self.id,
            hosts
                .iter()
                .map(|host| (host.clone(), false))
                .chain(only.iter().map(|host| (host.clone(), true)))
                .collect(),
        );
        let changed = self.poll_at(
            hosts.into_iter().chain(only.iter().cloned()),
            gpu,
            Instant::now(),
        );
        for (host, monitor) in &mut self.monitors {
            monitor.only = only.contains(host);
        }
        changed
    }

    fn poll_at(&mut self, hosts: impl IntoIterator<Item = Host>, gpu: bool, now: Instant) -> bool {
        GPU.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(self.id, gpu);
        let wanted: Vec<Host> = hosts.into_iter().take(HOST_LIMIT).collect();
        let before = self.monitors.len();
        self.monitors.retain(|host, _| wanted.contains(host));
        let mut changed = self.monitors.len() != before;
        for host in wanted {
            self.monitors
                .entry(host)
                .or_insert_with_key(|host| Monitor {
                    worker: spawn(host.clone()),
                    reading: Reading::default(),
                    only: false,
                });
        }
        for monitor in self.monitors.values_mut() {
            while let Some(worker) = &monitor.worker {
                match worker.try_recv() {
                    Ok(result) => {
                        changed |= monitor.reading.take(&result);
                        self.pending = true;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => monitor.worker = None,
                }
            }
        }
        let every = cadence::redraw(
            self.monitors
                .values()
                .filter_map(|monitor| monitor.reading.interval),
        );
        let due = self
            .reported
            .is_none_or(|at| now.saturating_duration_since(at) >= every);
        if self.pending && (changed || due) {
            self.pending = false;
            self.reported = Some(now);
            changed = true;
        }
        changed
    }
}
