//! Recent CPU or GPU usage for a sparkline, kept in time rather than in
//! samples: each bar covers one [`BAR`] slot of the clock, so a host sampled
//! every second shows the same span as one sampled every two, its bar the
//! mean of the samples that fell in it. A host sampled less often than that
//! gets a bar per sample; slots with none are not drawn as gaps. The worker
//! keeps its host's history, so a window that joins late or falls behind
//! still gets the whole graph, and a bedside daemon's stored history can
//! fill it at once ([`History::backfill`]).

use super::Sample;
use std::{collections::VecDeque, time::Duration};

/// Bars a sparkline shows.
pub(crate) const HISTORY: usize = 16;
/// The time one bar covers: [`HISTORY`] bars show the last 32 seconds,
/// whatever the sampling interval.
pub(crate) const BAR: Duration = Duration::from_secs(2);
/// [`BAR`] in milliseconds, the unit sample times are kept in.
const BAR_MS: i64 = BAR.as_millis() as i64;

/// One bar: its slot of the clock and the samples it averages.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bar {
    /// Unix milliseconds divided by [`BAR_MS`].
    slot: i64,
    sum: f64,
    count: u32,
}

impl Bar {
    fn mean(&self) -> f32 {
        (self.sum / f64::from(self.count.max(1))) as f32
    }
}

/// A host's CPU and GPU histories, as its worker keeps them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Trend {
    pub cpu: History,
    /// Empty on a host without a card that reports how busy it is.
    pub gpu: History,
}

/// Keeps a host's sparkline [`Trend`] tagged with the clock that supplied its
/// timestamps (daemon clock for bedside, local wall clock for direct reads).
/// Switching clocks resets the trend so clock skew between hosts cannot freeze
/// the graph.
#[derive(Default)]
pub(super) struct ClockedTrend {
    pub(super) trend: Trend,
    bedside: Option<bool>,
}

impl ClockedTrend {
    /// Switches clock domain if needed, returning `true` when the previous
    /// trend was cleared.
    pub(super) fn switch_clock(&mut self, bedside: bool) -> bool {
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
}

impl Trend {
    /// `sample`, taken at `at` (Unix milliseconds). A card that stops
    /// answering takes its graph with it.
    pub(crate) fn record(&mut self, at: i64, sample: &Sample) {
        self.cpu.record(at, sample.cpu);
        match sample.gpu {
            Some(gpu) => self.gpu.record(at, gpu.busy),
            None => self.gpu.clear(),
        }
    }
}

/// The last [`HISTORY`] bars, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct History {
    bars: VecDeque<Bar>,
}

/// The slot `at` (Unix milliseconds) falls in.
pub(crate) fn slot(at: i64) -> i64 {
    at.div_euclid(BAR_MS)
}

/// When `slot` begins, Unix seconds.
#[cfg(feature = "bedside")]
pub(crate) fn slot_start(slot: i64) -> i64 {
    slot.saturating_mul(BAR_MS) / 1_000
}

impl History {
    /// Each bar's mean, oldest first.
    pub(crate) fn values(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.bars.iter().map(Bar::mean)
    }

    pub(crate) fn clear(&mut self) {
        self.bars.clear();
    }

    /// The slot of the newest bar.
    pub(crate) fn newest(&self) -> Option<i64> {
        self.bars.back().map(|bar| bar.slot)
    }

    /// A sample taken at `at` (Unix milliseconds) joins the newest bar when
    /// it falls in that bar's slot, or in an earlier one (a clock that went
    /// back), and starts a bar of its own otherwise.
    pub(crate) fn record(&mut self, at: i64, value: Option<f32>) {
        let Some(value) = value.filter(|value| value.is_finite()) else {
            return;
        };
        let slot = slot(at);
        if let Some(bar) = self.bars.back_mut().filter(|bar| slot <= bar.slot) {
            bar.sum += f64::from(value);
            bar.count = bar.count.saturating_add(1);
            return;
        }
        self.add(Bar {
            slot,
            sum: f64::from(value),
            count: 1,
        });
    }

    /// A bar of its own for a sample without a time (a drawing fixture).
    pub(crate) fn push(&mut self, value: Option<f32>) {
        let slot = self.newest().map_or(0, |slot| slot.saturating_add(1));
        self.record(slot.saturating_mul(BAR_MS), value);
    }

    /// Fills the slots this history has no bar for from stored history:
    /// `(slot, mean, samples)`, in any order. A slot already drawn keeps
    /// its own bar; only the newest [`HISTORY`] slots are kept.
    #[cfg(feature = "bedside")]
    pub(crate) fn backfill(&mut self, bars: impl IntoIterator<Item = (i64, f64, u32)>) {
        let mut merged: Vec<Bar> = self.bars.drain(..).collect();
        for (slot, mean, count) in bars {
            if count == 0 || !mean.is_finite() || merged.iter().any(|bar| bar.slot == slot) {
                continue;
            }
            merged.push(Bar {
                slot,
                sum: mean * f64::from(count),
                count,
            });
        }
        merged.sort_by_key(|bar| bar.slot);
        let skip = merged.len().saturating_sub(HISTORY);
        self.bars.extend(merged.into_iter().skip(skip));
    }

    fn add(&mut self, bar: Bar) {
        if self.bars.len() == HISTORY {
            self.bars.pop_front();
        }
        self.bars.push_back(bar);
    }
}
