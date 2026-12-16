//! The sparklines' window from a bedside daemon's stored history, asked for
//! once per connection before subscribing, so a host's graphs are full as
//! soon as it is read, and a reconnect fills the slots missed while it was
//! away. The query is one request of a few buckets per series; when it
//! fails or is slow the graphs fill from live samples as before.

use super::super::history::{BAR, HISTORY, Trend, slot, slot_start};
use super::read::MAX_CARDS;
use bedside_client::{Client, RFrame};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long the answer may take before the graphs start empty instead.
const TIMEOUT: Duration = Duration::from_secs(3);
/// Hard upper bound on history buckets read from one sparkline backfill
/// answer, so a daemon reporting a huge `frame.nb` cannot spin the worker.
const MAX_BUCKETS: usize = HISTORY * 2;
// i18n: data
const CPU: &str = "cpu";

/// Stored bars for one connection: `(slot, mean, samples)` per series.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in super::super) struct Backfill {
    cpu: Vec<(i64, f64, u32)>,
    gpu: Vec<(i64, f64, u32)>,
}

impl Backfill {
    /// Asks `client` for the window ending at `now`: CPU, and with `gpu`
    /// each card's busy share (`busy`, their usage series). None when the
    /// daemon could not answer in time; why is logged.
    pub(super) fn query<'a>(
        client: &mut Client,
        busy: impl IntoIterator<Item = &'a str>,
        gpu: bool,
        now: SystemTime,
    ) -> Option<Self> {
        let now = i64::try_from(now.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()?;
        let newest = slot(now);
        let oldest = newest.saturating_sub(HISTORY as i64 - 1);
        let mut names = vec![CPU.to_owned()];
        if gpu {
            names.extend(busy.into_iter().take(MAX_CARDS).map(str::to_owned));
        }
        // One slot past the newest, for a daemon whose clock runs ahead.
        let (start, end) = (slot_start(oldest), slot_start(newest.saturating_add(2)));
        let answer =
            client
                .with_timeout(Some(TIMEOUT))
                .history(start, end, BAR.as_secs() as u32, &names);
        match answer {
            Ok(frame) => Some(Self::read(&frame, &names[1..])),
            Err(error) => {
                tracing::debug!(
                    category = "system-load",
                    %error,
                    "no bedside history; the graphs fill from live samples"
                );
                None
            }
        }
    }

    /// The bars in `frame`: CPU, and the mean of the `busy` series (one per
    /// card) in each slot any of them has data for.
    pub(in super::super) fn read(frame: &RFrame, busy: &[String]) -> Self {
        let step = i64::from(frame.step.max(1));
        let slot_of = |index: usize| {
            let start = frame
                .start
                .saturating_add((index as i64).saturating_mul(step));
            slot(start.saturating_mul(1_000))
        };
        let bucket = |name: &str, index: usize| {
            let series = frame.find(name)?;
            let count = u32::try_from(series.buckets.get(index)?.n).ok()?;
            Some((series.avg(index)?.clamp(0., 100.), count))
        };
        let busy: Vec<&str> = busy.iter().take(MAX_CARDS).map(String::as_str).collect();
        let present = std::iter::once(CPU)
            .chain(busy.iter().copied())
            .filter_map(|name| frame.find(name))
            .map(|series| series.buckets.len())
            .max()
            .unwrap_or(0);
        let buckets = (frame.nb as usize).min(present).min(MAX_BUCKETS);
        let cpu = (0..buckets)
            .filter_map(|index| {
                let (mean, count) = bucket(CPU, index)?;
                Some((slot_of(index), mean, count))
            })
            .collect();
        let gpu = (0..buckets)
            .filter_map(|index| {
                let mut sum = 0.0;
                let mut cards = 0usize;
                let mut count = 0u32;
                for name in &busy {
                    if let Some((mean, n)) = bucket(name, index) {
                        sum += mean;
                        cards += 1;
                        count = count.max(n);
                    }
                }
                (cards > 0).then(|| (slot_of(index), sum / cards as f64, count))
            })
            .collect();
        Self { cpu, gpu }
    }

    /// Fills the slots `trend` has no bar for.
    pub(in super::super) fn fill(self, trend: &mut Trend) {
        trend.cpu.backfill(self.cpu);
        trend.gpu.backfill(self.gpu);
    }
}
