//! `[system_load]`: how often each host's CPU, memory, GPU and disk are
//! read. Whether they are read at all stays with `show_system_load`,
//! `record_capacity` and the GPU and disk switches.
use serde::{Deserialize, Deserializer};
use std::time::Duration;

/// The shortest interval a config may ask for; a shorter one is raised to
/// it. It also holds against a bedside daemon that samples faster: each
/// sample redraws the windows showing it.
pub(crate) const MIN_INTERVAL: Duration = Duration::from_secs(1);
/// The longest; a longer one is lowered to it.
pub(crate) const MAX_INTERVAL: Duration = Duration::from_secs(60);

/// `[system_load]` in `config-gpui.toml`.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SystemLoadConfig {
    pub interval: Interval,
}

/// How often a host is read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Interval {
    /// A host read through its bedside daemon as often as the daemon
    /// samples (`interval` in its info, normally a second), never more
    /// than once a second; every other host every two seconds.
    #[default]
    Bedside,
    /// Every host this often, from [`MIN_INTERVAL`] to [`MAX_INTERVAL`].
    Every(Duration),
}

/// `interval` as written: `"bedside"` or a number of seconds.
#[derive(Deserialize)]
#[serde(untagged)]
enum Raw {
    Seconds(f64),
    Name(Name),
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Name {
    Bedside,
}

impl Interval {
    /// `seconds`, clamped to [`MIN_INTERVAL`]..=[`MAX_INTERVAL`]; not a
    /// number reads as the shortest.
    pub(crate) fn seconds(seconds: f64) -> Self {
        let (low, high) = (MIN_INTERVAL.as_secs_f64(), MAX_INTERVAL.as_secs_f64());
        let seconds = if seconds.is_nan() {
            low
        } else {
            seconds.clamp(low, high)
        };
        Self::Every(Duration::from_secs_f64(seconds))
    }
}

impl<'de> Deserialize<'de> for Interval {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Raw::deserialize(deserializer)? {
            Raw::Seconds(seconds) => Self::seconds(seconds),
            Raw::Name(Name::Bedside) => Self::Bedside,
        })
    }
}
