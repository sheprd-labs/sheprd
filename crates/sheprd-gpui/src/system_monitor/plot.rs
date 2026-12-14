//! A graph's geometry, apart from painting it: a line's readings brought
//! down to about one point per pixel (each the mean of the readings it
//! covers), scaled to the graph's ceiling, and broken where readings are
//! missing rather than drawn down to zero. Made once per line, size and
//! ceiling and kept ([`cached`]), so a frame only walks the points.
// i18n: migrated

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

/// A line's readings, oldest first.
#[derive(Clone, Debug)]
pub(crate) enum Values {
    /// None where there was no reading.
    Gaps(Arc<[Option<f32>]>),
    /// A reading at every point.
    Full(Arc<[f32]>),
}

impl Values {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Gaps(values) => values.len(),
            Self::Full(values) => values.len(),
        }
    }

    pub(crate) fn get(&self, index: usize) -> Option<f32> {
        match self {
            Self::Gaps(values) => values.get(index).copied().flatten(),
            Self::Full(values) => values.get(index).copied(),
        }
    }

    /// Which readings these are: a new slice is new readings.
    fn identity(&self) -> usize {
        match self {
            Self::Gaps(values) => Arc::as_ptr(values).cast::<()>() as usize,
            Self::Full(values) => Arc::as_ptr(values).cast::<()>() as usize,
        }
    }

    /// The smallest and largest reading.
    pub(crate) fn range(&self) -> Option<(f32, f32)> {
        (0..self.len())
            .filter_map(|index| self.get(index))
            .fold(None, |range, value| match range {
                None => Some((value, value)),
                Some((low, high)) => Some((low.min(value), high.max(value))),
            })
    }
}

/// Timestamps paired with a graph's readings so horizontal positions,
/// interruption gaps, and hover ages reflect wall time rather than index.
#[derive(Clone, Debug)]
pub(crate) struct Timeline {
    pub times: Arc<[i64]>,
    /// Maximum seconds between adjacent points before treating the gap as a break.
    pub max_gap: i64,
}

impl Timeline {
    /// Builds a timeline from `times` (Unix seconds, oldest first) and an
    /// optional fixed bucket width `step`.
    pub(crate) fn new(times: Arc<[i64]>, step: Option<u64>) -> Self {
        let max_gap = match step {
            Some(step) => {
                let s = (step as i64).max(1);
                s.saturating_add((s / 2).max(1))
            }
            None => {
                let nominal = times
                    .windows(2)
                    .filter_map(|pair| {
                        let dt = pair[1].saturating_sub(pair[0]);
                        (dt > 0).then_some(dt)
                    })
                    .min()
                    .map_or(1, |dt| dt.clamp(1, 60));
                nominal.saturating_mul(3).max(nominal.saturating_add(2))
            }
        };
        Self { times, max_gap }
    }

    fn identity(&self) -> (usize, usize, i64) {
        (
            Arc::as_ptr(&self.times).cast::<()>() as usize,
            self.times.len(),
            self.max_gap,
        )
    }

    pub(crate) fn x_of(&self, index: usize, count: usize, width: f32) -> f32 {
        if self.times.len() == count && count > 1 {
            let start = self.times[0];
            let end = self.times[count - 1];
            let span = end.saturating_sub(start);
            if span > 0 {
                let share =
                    (self.times[index].saturating_sub(start) as f64 / span as f64).clamp(0., 1.);
                return share as f32 * width;
            }
        }
        uniform_x(index, count, width)
    }

    pub(crate) fn breaks_between(&self, index: usize, count: usize) -> bool {
        self.times.len() == count
            && index + 1 < count
            && self.times[index + 1].saturating_sub(self.times[index]) > self.max_gap
    }

    /// Nearest point index for horizontal fraction `at` (0 to 1), or `None`
    /// when `at` falls inside a timestamp interruption gap.
    pub(crate) fn index_at(&self, at: f32, count: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        if count == 1 {
            return Some(0);
        }
        if self.times.len() != count {
            return Some(uniform_index(at, count));
        }
        let start = self.times[0];
        let end = self.times[count - 1];
        let span = end.saturating_sub(start);
        if span <= 0 {
            return Some(uniform_index(at, count));
        }
        let target =
            start.saturating_add((f64::from(at.clamp(0., 1.)) * span as f64).round() as i64);
        let pos = self.times.partition_point(|&t| t < target);
        if pos == 0 {
            return Some(0);
        }
        if pos >= count {
            return Some(count - 1);
        }
        let left = self.times[pos - 1];
        let right = self.times[pos];
        let gap = right.saturating_sub(left);
        if gap > self.max_gap {
            let edge = (self.max_gap / 2).max(1);
            if target.saturating_sub(left) > edge && right.saturating_sub(target) > edge {
                return None;
            }
        }
        if target.saturating_sub(left) <= right.saturating_sub(target) {
            Some(pos - 1)
        } else {
            Some(pos)
        }
    }

    /// Unix timestamp (or bucket end when `step` is `Some`) at fraction `at`.
    pub(crate) fn time_at(&self, at: f32, step: Option<u64>) -> Option<i64> {
        let count = self.times.len();
        if count == 0 {
            return None;
        }
        let offset = step.map_or(0, |s| s as i64);
        if count == 1 {
            return Some(self.times[0].saturating_add(offset));
        }
        let start = self.times[0];
        let end = self.times[count - 1];
        let span = end.saturating_sub(start);
        if span <= 0 {
            return Some(end.saturating_add(offset));
        }
        if let Some(index) = self.index_at(at, count) {
            return Some(self.times[index].saturating_add(offset));
        }
        let target =
            start.saturating_add((f64::from(at.clamp(0., 1.)) * span as f64).round() as i64);
        Some(target.saturating_add(offset))
    }
}

fn uniform_x(index: usize, count: usize, width: f32) -> f32 {
    if count <= 1 {
        width
    } else {
        index as f32 * width / (count - 1) as f32
    }
}

fn uniform_index(at: f32, count: usize) -> usize {
    if count <= 1 {
        return 0;
    }
    ((at.clamp(0., 1.) * (count - 1) as f32).round() as usize).min(count - 1)
}

/// The runs of points between missing readings, in pixels from the
/// graph's top left; a run of one point is a lone reading.
pub(crate) type Runs = Vec<Vec<(f32, f32)>>;

/// One contiguous run of a stacked band: `(x, y_top, y_bottom)` per point
/// in pixels from the graph's top left, with `y_top <= y_bottom`.
pub(crate) type BandRun = Vec<(f32, f32, f32)>;

/// The contiguous runs of one stacked layer across missing-sample gaps.
pub(crate) type BandRuns = Vec<BandRun>;

/// Direction a series grows from its baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Direction {
    /// Baseline at the bottom of the band; higher values move upward (`y` decreases).
    Up,
    /// Baseline at the top of the band; higher values move downward (`y` increases).
    Down,
}

/// Half the line's width: points keep inside the graph by it.
const INSET: f32 = 0.75;

/// `values` as runs of points across `width` inside the vertical band
/// `[top, bottom]`, spanning `[floor, ceiling]` in `direction`; contiguous
/// non-missing runs are reduced independently so gaps are never bridged.
#[allow(clippy::too_many_arguments)]
pub(crate) fn runs_in_band_with(
    values: &Values,
    timeline: Option<&Timeline>,
    width: f32,
    top: f32,
    bottom: f32,
    floor: f32,
    ceiling: f32,
    direction: Direction,
) -> Runs {
    let count = values.len();
    let band_height = bottom - top;
    if count == 0 || width <= 0. || band_height <= 0. {
        return Vec::new();
    }
    let span = (ceiling - floor).max(f32::EPSILON);
    let inset = INSET.min(band_height / 2.);
    let min_y = top + inset;
    let max_y = (bottom - inset).max(min_y);
    let x_of = |index: usize| match timeline {
        Some(timeline) => timeline.x_of(index, count, width),
        None => uniform_x(index, count, width),
    };
    let y_of = |value: f32| {
        let share = ((value - floor) / span).clamp(0., 1.);
        let raw = match direction {
            Direction::Up => bottom - share * band_height,
            Direction::Down => top + share * band_height,
        };
        raw.clamp(min_y, max_y)
    };
    let mut runs: Runs = Vec::new();
    let mut index = 0;
    while index < count {
        if values.get(index).is_none() {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < count
            && values.get(index).is_some()
            && !timeline.is_some_and(|t| t.breaks_between(index - 1, count))
        {
            index += 1;
        }
        let end = index;
        let run_len = end - start;
        if run_len == 1 {
            if let Some(value) = values.get(start) {
                runs.push(vec![(x_of(start), y_of(value))]);
            }
            continue;
        }
        let run_px = (x_of(end - 1) - x_of(start)).abs();
        let target_points = run_len.min((run_px.round().max(1.) as usize).max(1));
        let mut run = Vec::with_capacity(target_points);
        for point in 0..target_points {
            let from = start + point * run_len / target_points;
            let to = (start + (point + 1) * run_len / target_points)
                .max(from + 1)
                .min(end);
            let (sum, seen) = (from..to)
                .filter_map(|i| values.get(i))
                .fold((0f32, 0usize), |(sum, seen), v| (sum + v, seen + 1));
            if seen > 0 {
                let x = if target_points == 1 {
                    (x_of(start) + x_of(end - 1)) * 0.5
                } else if point == 0 {
                    x_of(start)
                } else if point + 1 == target_points {
                    x_of(end - 1)
                } else {
                    (x_of(from) + x_of(to - 1)) * 0.5
                };
                run.push((x, y_of(sum / seen as f32)));
            }
        }
        if !run.is_empty() {
            runs.push(run);
        }
    }
    runs
}

/// `values` as runs of points across `width` inside the vertical band
/// `[top, bottom]`, growing in `direction` up to `ceiling`; at most one
/// point per pixel.
#[cfg(test)]
pub(crate) fn runs_in_band(
    values: &Values,
    width: f32,
    top: f32,
    bottom: f32,
    ceiling: f32,
    direction: Direction,
) -> Runs {
    runs_in_band_with(values, None, width, top, bottom, 0., ceiling, direction)
}

/// `values` as runs of points across `width` by `height`, `ceiling` at the
/// top; at most one point per pixel.
#[cfg(test)]
pub(crate) fn runs(values: &Values, width: f32, height: f32, ceiling: f32) -> Runs {
    runs_in_band(values, width, 0., height, ceiling, Direction::Up)
}

/// Stacked band geometry for `layers` (bottom-to-top) across `width` by
/// `height` up to `ceiling`. Contiguous non-missing runs are reduced
/// independently so gaps are never bridged.
pub(crate) fn stacked_bands_with(
    layers: &[Values],
    timeline: Option<&Timeline>,
    width: f32,
    height: f32,
    ceiling: f32,
) -> Vec<BandRuns> {
    if layers.is_empty() {
        return Vec::new();
    }
    let count = layers.iter().map(Values::len).max().unwrap_or(0);
    if count == 0 || width <= 0. || height <= 0. {
        return vec![Vec::new(); layers.len()];
    }
    let ceiling = ceiling.max(f32::EPSILON);
    let x_of = |index: usize| match timeline {
        Some(timeline) => timeline.x_of(index, count, width),
        None => uniform_x(index, count, width),
    };
    let y_of = |value: f32| (height - (value / ceiling).clamp(0., 1.) * height).clamp(0., height);
    let has_any = |index: usize| layers.iter().any(|layer| layer.get(index).is_some());
    let mut out: Vec<BandRuns> = vec![Vec::new(); layers.len()];
    let mut index = 0;
    while index < count {
        if !has_any(index) {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < count
            && has_any(index)
            && !timeline.is_some_and(|t| t.breaks_between(index - 1, count))
        {
            index += 1;
        }
        let end = index;
        let run_len = end - start;
        let run_px = if run_len <= 1 {
            1.
        } else {
            (x_of(end - 1) - x_of(start)).abs()
        };
        let target_points = run_len.min((run_px.round().max(1.) as usize).max(1));
        let mut active: Vec<BandRun> = vec![Vec::with_capacity(target_points); layers.len()];
        for point in 0..target_points {
            let from = start + point * run_len / target_points;
            let to = (start + (point + 1) * run_len / target_points)
                .max(from + 1)
                .min(end);
            let x = if run_len == 1 {
                x_of(start)
            } else if target_points == 1 {
                (x_of(start) + x_of(end - 1)) * 0.5
            } else if point == 0 {
                x_of(start)
            } else if point + 1 == target_points {
                x_of(end - 1)
            } else {
                (x_of(from) + x_of(to - 1)) * 0.5
            };
            let mut acc = 0f32;
            for (layer_idx, values) in layers.iter().enumerate() {
                let (sum, seen) = (from..to)
                    .filter_map(|i| values.get(i))
                    .fold((0f32, 0usize), |(sum, seen), v| (sum + v, seen + 1));
                let mean = if seen > 0 {
                    (sum / seen as f32).max(0.)
                } else {
                    0.
                };
                let prev = acc;
                let next = (acc + mean).min(ceiling);
                let y_bottom = y_of(prev);
                let y_top = y_of(next).min(y_bottom);
                active[layer_idx].push((x, y_top, y_bottom));
                acc = next;
            }
        }
        for (layer_idx, run) in active.into_iter().enumerate() {
            if !run.is_empty() {
                out[layer_idx].push(run);
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) fn stacked_bands(
    layers: &[Values],
    width: f32,
    height: f32,
    ceiling: f32,
) -> Vec<BandRuns> {
    stacked_bands_with(layers, None, width, height, ceiling)
}

/// A scale's top with some room over `peak`, rounded to 1, 2, 2.5 or 5
/// times a power of ten.
pub(crate) fn nice_ceiling(peak: f32) -> f32 {
    if !peak.is_finite() || peak <= 0. {
        return 1.;
    }
    let target = peak * 1.1;
    let magnitude = 10f32.powf(target.log10().floor());
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|step| step * magnitude)
        .find(|top| *top >= target)
        .unwrap_or(10. * magnitude)
}

/// `(floor, ceiling)` for a series spanning `[low, high]`. Nonnegative series
/// stay anchored at `0`; signed series (e.g. discharging battery power) extend
/// below zero so negative readings plot cleanly below the zero baseline.
pub(crate) fn signed_bounds(low: f32, high: f32) -> (f32, f32) {
    if !low.is_finite() || low >= 0. {
        return (0., nice_ceiling(high));
    }
    let floor = -nice_ceiling(low.abs());
    let ceiling = if high.is_finite() && high > 0. {
        nice_ceiling(high)
    } else {
        0.
    };
    (floor, ceiling)
}

/// What a line's runs are made from.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    values: usize,
    count: usize,
    timeline: Option<(usize, usize, i64)>,
    width: u32,
    top: u32,
    bottom: u32,
    floor: u32,
    ceiling: u32,
    direction: Direction,
}

/// What a stacked graph's bands are made from.
#[derive(Clone, PartialEq, Eq, Hash)]
struct StackedKey {
    layers: Vec<(usize, usize)>,
    timeline: Option<(usize, usize, i64)>,
    width: u32,
    height: u32,
    ceiling: u32,
}

/// Lines kept at most before the oldest are let go.
const KEPT: usize = 512;

/// Runs by what they are made from, each with its readings and timeline held
/// so their slices, whose addresses are in the key, cannot be freed and reused.
type Kept = HashMap<Key, (Values, Option<Arc<[i64]>>, Rc<Runs>)>;
type KeptStacked = HashMap<StackedKey, (Vec<Values>, Option<Arc<[i64]>>, Rc<Vec<BandRuns>>)>;

thread_local! {
    static RUNS: RefCell<Kept> = RefCell::new(HashMap::new());
    static STACKED: RefCell<KeptStacked> = RefCell::new(HashMap::new());
}

/// [`runs_in_band_with`], made once per readings, timeline, band, bounds and direction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cached_band_with(
    values: &Values,
    timeline: Option<&Timeline>,
    width: f32,
    top: f32,
    bottom: f32,
    floor: f32,
    ceiling: f32,
    direction: Direction,
) -> Rc<Runs> {
    let key = Key {
        values: values.identity(),
        count: values.len(),
        timeline: timeline.map(Timeline::identity),
        width: width.to_bits(),
        top: top.to_bits(),
        bottom: bottom.to_bits(),
        floor: floor.to_bits(),
        ceiling: ceiling.to_bits(),
        direction,
    };
    RUNS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, _, runs)) = kept.get(&key) {
            return runs.clone();
        }
        if kept.len() >= KEPT {
            kept.clear();
        }
        let made = Rc::new(runs_in_band_with(
            values, timeline, width, top, bottom, floor, ceiling, direction,
        ));
        kept.insert(
            key,
            (
                values.clone(),
                timeline.map(|t| t.times.clone()),
                made.clone(),
            ),
        );
        made
    })
}

/// [`runs_in_band`], made once per readings, band, direction and ceiling.
#[cfg(test)]
pub(crate) fn cached_band(
    values: &Values,
    width: f32,
    top: f32,
    bottom: f32,
    ceiling: f32,
    direction: Direction,
) -> Rc<Runs> {
    cached_band_with(values, None, width, top, bottom, 0., ceiling, direction)
}

/// [`runs`], made once per readings, size and ceiling.
#[cfg(test)]
pub(crate) fn cached(values: &Values, width: f32, height: f32, ceiling: f32) -> Rc<Runs> {
    cached_band(values, width, 0., height, ceiling, Direction::Up)
}

/// [`stacked_bands_with`], made once per layer set, timeline, size and ceiling.
pub(crate) fn cached_stacked_with(
    layers: &[Values],
    timeline: Option<&Timeline>,
    width: f32,
    height: f32,
    ceiling: f32,
) -> Rc<Vec<BandRuns>> {
    let key = StackedKey {
        layers: layers
            .iter()
            .map(|values| (values.identity(), values.len()))
            .collect(),
        timeline: timeline.map(Timeline::identity),
        width: width.to_bits(),
        height: height.to_bits(),
        ceiling: ceiling.to_bits(),
    };
    STACKED.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, _, bands)) = kept.get(&key) {
            return bands.clone();
        }
        if kept.len() >= KEPT {
            kept.clear();
        }
        let made = Rc::new(stacked_bands_with(layers, timeline, width, height, ceiling));
        kept.insert(
            key,
            (
                layers.to_vec(),
                timeline.map(|t| t.times.clone()),
                made.clone(),
            ),
        );
        made
    })
}

#[cfg(test)]
pub(crate) fn cached_stacked(
    layers: &[Values],
    width: f32,
    height: f32,
    ceiling: f32,
) -> Rc<Vec<BandRuns>> {
    cached_stacked_with(layers, None, width, height, ceiling)
}
