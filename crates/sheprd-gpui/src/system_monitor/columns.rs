//! A span's readings as columns, one per series, on one time axis: read
//! from a history answer's buckets, or grown a sample at a time while
//! live (at most [`LIVE_POINTS`], the oldest dropped). Graphs and their
//! legends are shaped from these (`charts`).

use super::span::LIVE_POINTS;
use bedside_client::{OwnedSample, RFrame};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Columns {
    /// Each point's time, Unix seconds, oldest first.
    times: VecDeque<i64>,
    /// Fixed bucket width in seconds for stored history answers; None for
    /// live sample streams whose spacing comes from `times` directly.
    step: Option<u64>,
    /// Each series' value at each point; None where it has none.
    values: HashMap<Arc<str>, VecDeque<Option<f32>>>,
}

impl Columns {
    /// The buckets of `frame`: each bucket's average.
    pub(crate) fn from_frame(frame: &RFrame) -> Self {
        let count = frame.nb as usize;
        let times = (0..count)
            .map(|bucket| frame.bucket_start(bucket))
            .collect();
        let values = frame
            .series
            .iter()
            .map(|series| {
                let column = (0..count)
                    .map(|bucket| series.avg(bucket).map(|value| value as f32))
                    .collect();
                (Arc::from(series.name.as_str()), column)
            })
            .collect();
        Self {
            times,
            step: Some(u64::from(frame.step).max(1)),
            values,
        }
    }

    /// Treats these columns as a live sample stream rather than fixed-width
    /// stored history buckets.
    pub(crate) fn clear_step(&mut self) {
        self.step = None;
    }

    /// Adds `sample` as the newest point, reading `series`, unless it is
    /// no newer than the newest; drops the oldest past [`LIVE_POINTS`].
    /// True when it was added.
    pub(crate) fn push(&mut self, sample: &OwnedSample, series: &[Arc<str>]) -> bool {
        let time = sample.time();
        if self.times.back().is_some_and(|newest| *newest >= time) {
            return false;
        }
        self.step = None;
        let len = self.times.len();
        self.times.push_back(time);
        for name in series {
            let column = self
                .values
                .entry(name.clone())
                .or_insert_with(|| VecDeque::from(vec![None; len]));
            column.push_back(sample.get(name).map(|value| value as f32));
        }
        // A series the sample was not asked for keeps its place.
        for column in self.values.values_mut() {
            if column.len() < self.times.len() {
                column.push_back(None);
            }
        }
        while self.times.len() > LIVE_POINTS {
            self.times.pop_front();
            for column in self.values.values_mut() {
                column.pop_front();
            }
        }
        true
    }

    pub(crate) fn len(&self) -> usize {
        self.times.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// Each point's timestamp, Unix seconds, oldest first.
    pub(crate) fn times(&self) -> Arc<[i64]> {
        self.times.iter().copied().collect()
    }

    /// Fixed bucket width in seconds for stored history, or None while live.
    pub(crate) fn step(&self) -> Option<u64> {
        self.step
    }

    /// The newest point's time.
    pub(crate) fn newest(&self) -> Option<i64> {
        self.times.back().copied()
    }

    /// The oldest point's time.
    pub(crate) fn oldest(&self) -> Option<i64> {
        self.times.front().copied()
    }

    /// `series`' values, oldest first; None when it has no column.
    pub(crate) fn column(&self, series: &str) -> Option<&VecDeque<Option<f32>>> {
        self.values.get(series)
    }
}
