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
/// `[top, bottom]`, growing in `direction` up to `ceiling`; at most one
/// point per pixel.
pub(crate) fn runs_in_band(
    values: &Values,
    width: f32,
    top: f32,
    bottom: f32,
    ceiling: f32,
    direction: Direction,
) -> Runs {
    let count = values.len();
    let band_height = bottom - top;
    if count == 0 || width <= 0. || band_height <= 0. {
        return Vec::new();
    }
    let points = count.min(width.round().max(1.) as usize);
    let ceiling = ceiling.max(f32::EPSILON);
    let inset = INSET.min(band_height / 2.);
    let min_y = top + inset;
    let max_y = (bottom - inset).max(min_y);
    let x_of = |point: usize| {
        if points == 1 {
            width
        } else {
            point as f32 * width / (points - 1) as f32
        }
    };
    let y_of = |value: f32| {
        let share = (value / ceiling).clamp(0., 1.);
        let raw = match direction {
            Direction::Up => bottom - share * band_height,
            Direction::Down => top + share * band_height,
        };
        raw.clamp(min_y, max_y)
    };
    let mut runs: Runs = Vec::new();
    let mut run: Vec<(f32, f32)> = Vec::new();
    for point in 0..points {
        let (from, to) = (point * count / points, (point + 1) * count / points);
        let (sum, seen) = (from..to.max(from + 1))
            .filter_map(|index| values.get(index))
            .fold((0f32, 0usize), |(sum, seen), value| (sum + value, seen + 1));
        if seen == 0 {
            if !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
            continue;
        }
        run.push((x_of(point), y_of(sum / seen as f32)));
    }
    if !run.is_empty() {
        runs.push(run);
    }
    runs
}

/// `values` as runs of points across `width` by `height`, `ceiling` at the
/// top; at most one point per pixel.
#[cfg(test)]
pub(crate) fn runs(values: &Values, width: f32, height: f32, ceiling: f32) -> Runs {
    runs_in_band(values, width, 0., height, ceiling, Direction::Up)
}

/// Stacked band geometry for `layers` (bottom-to-top) across `width` by
/// `height` up to `ceiling`. Each layer's bands sit directly on top of the
/// previous layer's top edge (`y_top <= y_bottom`, monotonic, never crossing
/// or overlapping).
pub(crate) fn stacked_bands(
    layers: &[Values],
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
    let points = count.min(width.round().max(1.) as usize);
    let ceiling = ceiling.max(f32::EPSILON);
    let x_of = |point: usize| {
        if points == 1 {
            width
        } else {
            point as f32 * width / (points - 1) as f32
        }
    };
    let y_of = |value: f32| (height - (value / ceiling).clamp(0., 1.) * height).clamp(0., height);
    let mut out: Vec<BandRuns> = vec![Vec::new(); layers.len()];
    let mut active: Vec<BandRun> = vec![Vec::new(); layers.len()];
    let mut means: Vec<f32> = vec![0.; layers.len()];
    for point in 0..points {
        let (from, to) = (point * count / points, (point + 1) * count / points);
        let range_end = to.max(from + 1);
        let mut any_seen = false;
        for (layer_idx, values) in layers.iter().enumerate() {
            let (sum, seen) = (from..range_end)
                .filter_map(|index| values.get(index))
                .fold((0f32, 0usize), |(sum, seen), value| (sum + value, seen + 1));
            if seen > 0 {
                any_seen = true;
                means[layer_idx] = (sum / seen as f32).max(0.);
            } else {
                means[layer_idx] = 0.;
            }
        }
        if !any_seen {
            for (layer_idx, run) in active.iter_mut().enumerate() {
                if !run.is_empty() {
                    out[layer_idx].push(std::mem::take(run));
                }
            }
            continue;
        }
        let x = x_of(point);
        let mut acc = 0f32;
        for (layer_idx, &value) in means.iter().enumerate() {
            let prev = acc;
            let next = (acc + value).min(ceiling);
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
    out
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

/// What a line's runs are made from.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    values: usize,
    count: usize,
    width: u32,
    top: u32,
    bottom: u32,
    ceiling: u32,
    direction: Direction,
}

/// What a stacked graph's bands are made from.
#[derive(Clone, PartialEq, Eq, Hash)]
struct StackedKey {
    layers: Vec<(usize, usize)>,
    width: u32,
    height: u32,
    ceiling: u32,
}

/// Lines kept at most before the oldest are let go.
const KEPT: usize = 512;

/// Runs by what they are made from, each with its readings held so their
/// slice, whose address is in the key, cannot be freed and reused.
type Kept = HashMap<Key, (Values, Rc<Runs>)>;
type KeptStacked = HashMap<StackedKey, (Vec<Values>, Rc<Vec<BandRuns>>)>;

thread_local! {
    static RUNS: RefCell<Kept> = RefCell::new(HashMap::new());
    static STACKED: RefCell<KeptStacked> = RefCell::new(HashMap::new());
}

/// [`runs_in_band`], made once per readings, band, direction and ceiling.
pub(crate) fn cached_band(
    values: &Values,
    width: f32,
    top: f32,
    bottom: f32,
    ceiling: f32,
    direction: Direction,
) -> Rc<Runs> {
    let key = Key {
        values: values.identity(),
        count: values.len(),
        width: width.to_bits(),
        top: top.to_bits(),
        bottom: bottom.to_bits(),
        ceiling: ceiling.to_bits(),
        direction,
    };
    RUNS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, runs)) = kept.get(&key) {
            return runs.clone();
        }
        if kept.len() >= KEPT {
            kept.clear();
        }
        let made = Rc::new(runs_in_band(values, width, top, bottom, ceiling, direction));
        kept.insert(key, (values.clone(), made.clone()));
        made
    })
}

/// [`runs`], made once per readings, size and ceiling.
pub(crate) fn cached(values: &Values, width: f32, height: f32, ceiling: f32) -> Rc<Runs> {
    cached_band(values, width, 0., height, ceiling, Direction::Up)
}

/// [`stacked_bands`], made once per layer set, size and ceiling.
pub(crate) fn cached_stacked(
    layers: &[Values],
    width: f32,
    height: f32,
    ceiling: f32,
) -> Rc<Vec<BandRuns>> {
    let key = StackedKey {
        layers: layers
            .iter()
            .map(|values| (values.identity(), values.len()))
            .collect(),
        width: width.to_bits(),
        height: height.to_bits(),
        ceiling: ceiling.to_bits(),
    };
    STACKED.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, bands)) = kept.get(&key) {
            return bands.clone();
        }
        if kept.len() >= KEPT {
            kept.clear();
        }
        let made = Rc::new(stacked_bands(layers, width, height, ceiling));
        kept.insert(key, (layers.to_vec(), made.clone()));
        made
    })
}
