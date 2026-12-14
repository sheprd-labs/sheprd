//! A bedside host's history filled from its daemon's store (`[features]
//! bedside`). While Sheprd runs, a bedside host's samples come from its
//! daemon anyway and are recorded as any host's; the daemon also keeps
//! minute averages from the hours Sheprd was not running, which this fills
//! the empty half hours with.
//!
//! Each half hour asked for is the 95th percentile of its 30 minute means,
//! as a recorded half hour is the 95th percentile of its samples: all but
//! the busiest minute. A minute's mean already smooths spikes shorter than
//! a minute, so a filled half hour of bursty load reads a little lower than
//! one Sheprd sampled; a steady load reads the same.
//!
//! When a host connects, the half hours since its daemon was last asked
//! (at most [`KEEP`], the history's length) are read a day per request, on
//! the connection the system-load worker keeps, by a thread of their own so
//! that the host's load is not held up. A day with no empty half hour is
//! not asked for, and a host's track remembers how far it was asked, so a
//! restart asks only for the time since.

use super::{
    key, slot, store,
    track::{Histogram, KEEP, SLOT_SECONDS, SLOTS_PER_DAY},
};
use crate::{
    system_load::bedside::{self, Link},
    usage::Host,
};
use bedside_client::{RFrame, series};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex, PoisonError, Weak, atomic::Ordering},
    thread,
    time::{Duration, SystemTime},
};

/// Minute buckets, the daemon's `1m` tier.
const STEP: u32 = 60;
/// How long one day's answer may take.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Hard upper bound on minute buckets processed from one day's history answer,
/// so a daemon claiming a huge `frame.nb` cannot spin the capacity thread.
const MAX_BUCKETS: usize = (SLOTS_PER_DAY as usize * SLOT_SECONDS as usize / STEP as usize) + 60;

/// Hosts currently being backfilled from bedside; `Some(link)` queues one
/// follow-up pass if recording was re-enabled while an earlier pass was
/// exiting, guaranteeing per-host deduplication without losing resumes.
static IN_FLIGHT: LazyLock<Mutex<HashMap<String, Option<Weak<Link>>>>> =
    LazyLock::new(Mutex::default);

/// Removes `key` from [`IN_FLIGHT`] if the backfill thread unwinds.
struct InFlightGuard(Option<String>);

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Some(key) = self.0.take() {
            IN_FLIGHT
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
        }
    }
}

/// Fills `host`'s empty half hours from `link`'s daemon, on a thread of
/// its own; nothing while recording or bedside is off, or no store is
/// installed. Holds only a weak reference so the sampler controls how long
/// the link lives. Deduplicated per host so concurrent triggers do not run
/// overlapping history fills.
pub(crate) fn fill(host: &Host, link: Weak<Link>) {
    if !active() || store().is_none() {
        return;
    }
    let key = key(host);
    {
        let mut in_flight = IN_FLIGHT.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pending) = in_flight.get_mut(&key) {
            *pending = Some(link);
            return;
        }
        in_flight.insert(key.clone(), None);
    }
    let guard = InFlightGuard(Some(key.clone()));
    let spawned = thread::Builder::new()
        .name("herdr-capacity-bedside".into())
        .spawn(move || run_loop(key, link, guard));
    if let Err(error) = spawned {
        tracing::warn!(category = "capacity", %error, "could not read a bedside host's history");
    }
}

/// Starts or resumes capacity backfill for every host that already has a live
/// bedside link (e.g. when recording transitions from off to on or once the
/// capacity store is installed).
pub(crate) fn resume_all() {
    if !active() || store().is_none() {
        return;
    }
    for (host, link) in bedside::active_links() {
        fill(&host, link);
    }
}

fn run_loop(key: String, mut link: Weak<Link>, mut guard: InFlightGuard) {
    loop {
        run(&key, &link, SystemTime::now());
        let next = {
            let mut in_flight = IN_FLIGHT.lock().unwrap_or_else(PoisonError::into_inner);
            match in_flight.get_mut(&key).and_then(Option::take) {
                Some(next) if active() && store().is_some() => Some(next),
                _ => {
                    in_flight.remove(&key);
                    guard.0 = None;
                    None
                }
            }
        };
        match next {
            Some(next) => link = next,
            None => break,
        }
    }
}

fn active() -> bool {
    super::RECORDING.load(Ordering::Relaxed) && bedside::enabled()
}

fn run(key: &str, link: &Weak<Link>, now: SystemTime) {
    // The half hour being sampled is recorded live; only closed ones fill.
    let current = slot(now);
    let Some(asked) = store().map(|mut store| store.advance_for_bedside(key, current)) else {
        return;
    };
    let from = asked.unwrap_or(0).max(current.saturating_sub(KEEP));
    let mut day = from;
    while day < current {
        if !active() {
            break;
        }
        let end = (day + SLOTS_PER_DAY).min(current);
        let empty = store().is_some_and(|mut store| {
            store.advance_for_bedside(key, current);
            store
                .track(key)
                .is_none_or(|track| (day..end).any(|slot| track.empty(slot)))
        });
        let peaks = if empty {
            let Some(live) = link.upgrade() else {
                break;
            };
            match ask(&live, day, end) {
                Ok(peaks) => peaks,
                Err(error) => {
                    tracing::debug!(
                        category = "capacity",
                        error = %crate::i18n::errors::with_causes(&error),
                        "no bedside history; the empty half hours stay empty"
                    );
                    break;
                }
            }
        } else {
            if link.strong_count() == 0 {
                break;
            }
            BTreeMap::new()
        };
        if !active() {
            break;
        }
        let Some(mut store) = store() else {
            return;
        };
        store.fill(key, &peaks, end);
        day = end;
    }
    if let Some(mut store) = store()
        && store.dirty
    {
        store.save(None);
    }
}

/// The half hours `start..end` of `link`'s daemon.
fn ask(link: &Link, start: u64, end: u64) -> crate::Result<BTreeMap<u64, Peak>> {
    let seconds = |slot: u64| i64::try_from(slot.saturating_mul(SLOT_SECONDS)).unwrap_or(i64::MAX);
    let frame = link.history(
        seconds(start),
        seconds(end),
        STEP,
        &[series::CPU, series::MEM_USED, series::MEM_TOTAL],
        TIMEOUT,
    )?;
    let mut result = peaks(&frame);
    result.retain(|slot, _| (start..end).contains(slot));
    Ok(result)
}

/// One half hour's busy peaks, percent.
pub(crate) type Peak = (Option<u8>, Option<u8>);

/// Each half hour in `frame` that has data: the 95th percentile of its
/// minute means of CPU, and of memory in use as a share of the total.
pub(crate) fn peaks(frame: &RFrame) -> BTreeMap<u64, Peak> {
    let mut slots: BTreeMap<u64, (Histogram, Histogram)> = BTreeMap::new();
    let mean = |name: &str, index: usize| frame.find(name)?.avg(index);
    let present = [series::CPU, series::MEM_USED, series::MEM_TOTAL]
        .into_iter()
        .filter_map(|name| frame.find(name))
        .map(|series| series.buckets.len())
        .max()
        .unwrap_or(0);
    let buckets = (frame.nb as usize).min(present).min(MAX_BUCKETS);
    for index in 0..buckets {
        let Ok(start) = u64::try_from(frame.bucket_start(index)) else {
            continue;
        };
        let cpu = mean(series::CPU, index);
        let memory = mean(series::MEM_USED, index)
            .zip(mean(series::MEM_TOTAL, index))
            .filter(|(_, total)| *total > 0.)
            .map(|(used, total)| used / total * 100.);
        if cpu.is_none() && memory.is_none() {
            continue;
        }
        let (cpus, memories) = slots.entry(start / SLOT_SECONDS).or_default();
        if let Some(cpu) = cpu {
            cpus.add(cpu as f32);
        }
        if let Some(memory) = memory {
            memories.add(memory as f32);
        }
    }
    slots
        .into_iter()
        .map(|(slot, (cpu, memory))| (slot, (cpu.peak(), memory.peak())))
        .collect()
}
