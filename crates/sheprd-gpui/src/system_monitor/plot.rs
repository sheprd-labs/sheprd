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

/// Half the line's width: points keep inside the graph by it.
const INSET: f32 = 0.75;

/// `values` as runs of points across `width` by `height`, `ceiling` at the
/// top; at most one point per pixel.
pub(crate) fn runs(values: &Values, width: f32, height: f32, ceiling: f32) -> Runs {
    let count = values.len();
    if count == 0 || width <= 0. || height <= 0. {
        return Vec::new();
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
    let y_of = |value: f32| {
        let share = (value / ceiling).clamp(0., 1.);
        (height - share * height).clamp(INSET, (height - INSET).max(INSET))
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
    height: u32,
    ceiling: u32,
}

/// Lines kept at most before the oldest are let go.
const KEPT: usize = 512;

/// Runs by what they are made from, each with its readings held so their
/// slice, whose address is in the key, cannot be freed and reused.
type Kept = HashMap<Key, (Values, Rc<Runs>)>;

thread_local! {
    static RUNS: RefCell<Kept> = RefCell::new(HashMap::new());
}

/// [`runs`], made once per readings, size and ceiling.
pub(crate) fn cached(values: &Values, width: f32, height: f32, ceiling: f32) -> Rc<Runs> {
    let key = Key {
        values: values.identity(),
        count: values.len(),
        width: width.to_bits(),
        height: height.to_bits(),
        ceiling: ceiling.to_bits(),
    };
    RUNS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, runs)) = kept.get(&key) {
            return runs.clone();
        }
        if kept.len() >= KEPT {
            kept.clear();
        }
        let made = Rc::new(runs(values, width, height, ceiling));
        kept.insert(key, (values.clone(), made.clone()));
        made
    })
}
