//! The sparklines' window from a bedside daemon's stored history, asked for
//! once per connection before subscribing, so a host's graphs are full as
//! soon as it is read, and a reconnect fills the slots missed while it was
//! away. The query is one request of a few buckets per series; when it
//! fails or is slow the graphs fill from live samples as before.

use super::super::history::{BAR, HISTORY, Trend, slot, slot_start};
use bedside_client::{Client, RFrame};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long the answer may take before the graphs start empty instead.
const TIMEOUT: Duration = Duration::from_secs(3);
/// Cards asked about: one series each, so a host listing more than this
/// cannot make the request large.
const MAX_CARDS: usize = 16;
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
    /// the busy share of each of `cards` (their `<prefix>.u` series). None
    /// when the daemon could not answer in time; why is logged.
    pub(super) fn query<'a>(
        client: &mut Client,
        cards: impl IntoIterator<Item = &'a str>,
        gpu: bool,
        now: SystemTime,
    ) -> Option<Self> {
        let now = i64::try_from(now.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()?;
        let newest = slot(now);
        let oldest = newest.saturating_sub(HISTORY as i64 - 1);
        let mut names = vec![CPU.to_owned()];
        if gpu {
            names.extend(
                cards
                    .into_iter()
                    .take(MAX_CARDS)
                    .map(|card| format!("{card}.u")),
            );
        }
        // One slot past the newest, for a daemon whose clock runs ahead.
        let (start, end) = (slot_start(oldest), slot_start(newest.saturating_add(2)));
        let previous = client.timeout();
        client.set_timeout(Some(TIMEOUT));
        let answer = client.history(start, end, BAR.as_secs() as u32, &names);
        client.set_timeout(previous);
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
    pub(super) fn read(frame: &RFrame, busy: &[String]) -> Self {
        let step = i64::from(frame.step.max(1));
        let slot_of = |index: usize| {
            let start = frame
                .start
                .saturating_add((index as i64).saturating_mul(step));
            slot(start.saturating_mul(1_000))
        };
        let bucket = |name: &str, index: usize| {
            let series = frame.find(name)?;
            let count = u32::try_from(series.b.get(index)?.n).ok()?;
            Some((series.avg(index)?.clamp(0., 100.), count))
        };
        let buckets = frame.nb as usize;
        let cpu = (0..buckets)
            .filter_map(|index| {
                let (mean, count) = bucket(CPU, index)?;
                Some((slot_of(index), mean, count))
            })
            .collect();
        let gpu = (0..buckets)
            .filter_map(|index| {
                let read: Vec<(f64, u32)> =
                    busy.iter().filter_map(|name| bucket(name, index)).collect();
                let count = read.iter().map(|(_, count)| *count).max()?;
                let mean = read.iter().map(|(mean, _)| mean).sum::<f64>() / read.len() as f64;
                Some((slot_of(index), mean, count))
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
