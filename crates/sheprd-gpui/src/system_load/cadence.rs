//! How long each host's worker waits between samples: `[system_load]
//! interval`, as the windows' config last set it, and for a host read
//! through bedside the daemon's own interval.

use crate::config::system_load::{Interval, MAX_INTERVAL, MIN_INTERVAL};
use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};

/// A host not read through bedside, unless the setting names a number.
pub(crate) const DEFAULT: Duration = Duration::from_secs(2);
/// A bedside daemon that does not say how often it samples is taken to
/// sample every second, as one started with default settings does.
#[cfg(feature = "bedside")]
pub(super) const BEDSIDE_DEFAULT: Duration = Duration::from_secs(1);

static SETTING: Mutex<Interval> = Mutex::new(Interval::Bedside);

/// Sets the interval every worker uses from its next sample on.
pub(crate) fn set(interval: Interval) {
    *SETTING.lock().unwrap_or_else(PoisonError::into_inner) = interval;
}

pub(super) fn setting() -> Interval {
    *SETTING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The wait between samples of a host under `setting`; `bedside` is the
/// daemon's interval when the host is read through one. A daemon is
/// followed within [`MIN_INTERVAL`]..=[`MAX_INTERVAL`].
pub(crate) fn interval(setting: Interval, bedside: Option<Duration>) -> Duration {
    match (setting, bedside) {
        (Interval::Every(every), _) => every.clamp(MIN_INTERVAL, MAX_INTERVAL),
        (Interval::Bedside, Some(daemon)) => daemon.clamp(MIN_INTERVAL, MAX_INTERVAL),
        (Interval::Bedside, None) => DEFAULT,
    }
}

/// A daemon's `interval` info key, in seconds, as a wait.
#[cfg(feature = "bedside")]
pub(super) fn from_info(seconds: Option<f64>) -> Duration {
    seconds
        .filter(|seconds| seconds.is_finite() && *seconds > 0.)
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
        .unwrap_or(BEDSIDE_DEFAULT)
}

/// How often the windows redraw for newer samples of hosts already shown:
/// as often as the most often sampled of `intervals`, never more than
/// once per [`MIN_INTERVAL`]; every [`DEFAULT`] with none.
pub(super) fn redraw(intervals: impl IntoIterator<Item = Duration>) -> Duration {
    intervals
        .into_iter()
        .min()
        .unwrap_or(DEFAULT)
        .max(MIN_INTERVAL)
}
