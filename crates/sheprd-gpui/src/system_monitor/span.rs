//! How far back the monitor's graphs reach: live, from the samples that
//! arrive while the page is open (seeded with the last few minutes of the
//! daemon's history), or an hour, a day or a week of stored history in a
//! bounded number of buckets.

use crate::i18n::fl;
#[cfg(feature = "bedside")]
use std::time::Duration;

/// Buckets a stored span is read in: enough for a graph's width, few
/// enough that a week of every series is a small answer.
#[cfg(feature = "bedside")]
pub(crate) const BUCKETS: u32 = 120;
/// Live samples kept: five minutes at bedside's usual one a second.
#[cfg(feature = "bedside")]
pub(crate) const LIVE_POINTS: usize = 300;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Span {
    #[default]
    Live,
    Hour,
    Day,
    Week,
}

impl Span {
    /// In the order the picker shows them.
    pub(crate) const ALL: [Self; 4] = [Self::Live, Self::Hour, Self::Day, Self::Week];

    /// How far back it reaches.
    #[cfg(feature = "bedside")]
    pub(crate) fn length(self) -> Duration {
        Duration::from_secs(match self {
            Self::Live => LIVE_POINTS as u64,
            Self::Hour => 3_600,
            Self::Day => 86_400,
            Self::Week => 7 * 86_400,
        })
    }

    /// One bucket's width, seconds: a sample a second while live.
    #[cfg(feature = "bedside")]
    pub(crate) fn step(self) -> u32 {
        match self {
            Self::Live => 1,
            stored => (stored.length().as_secs() / u64::from(BUCKETS)) as u32,
        }
    }

    /// How long a stored span's answer serves before it is read again:
    /// a bucket's width, at least half a minute. The live span is read
    /// once, then grows from the samples.
    #[cfg(feature = "bedside")]
    pub(crate) fn refresh(self) -> Option<Duration> {
        match self {
            Self::Live => None,
            stored => Some(Duration::from_secs(u64::from(stored.step()).max(30))),
        }
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Live => fl!("system-monitor-span-live"),
            Self::Hour => fl!("system-monitor-span-hour"),
            Self::Day => fl!("system-monitor-span-day"),
            Self::Week => fl!("system-monitor-span-week"),
        }
    }

    /// Its selector, for tests and the inspector.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
        }
    }
}
