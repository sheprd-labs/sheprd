//! Backoff shared by the desktop and standalone QUIC listeners.

use std::time::Duration;

/// Spread listener retries after a restart without shortening a relay's
/// requested wait. The caller doubles the minimum after each failure.
#[must_use]
pub fn reconnect_delay(minimum: Duration) -> Duration {
    let mut bytes = [0; 2];
    let sample = match getrandom::fill(&mut bytes) {
        Ok(()) => u16::from_be_bytes(bytes),
        Err(_) => u16::MAX / 2,
    };
    spread(minimum, sample)
}

fn spread(minimum: Duration, sample: u16) -> Duration {
    // The first wave has three seconds to spread. Widen that window after
    // repeated failures, but keep long policy waits close to their deadline.
    let window = minimum.saturating_mul(3).min(Duration::from_secs(12));
    minimum.saturating_add(window * u32::from(sample) / u32::from(u16::MAX))
}

#[cfg(test)]
mod tests {
    use crate::client::reconnect::spread;
    use std::time::Duration;

    #[test]
    fn reconnect_burst_spreads_with_backoff_and_respects_policy_waits() {
        for (minimum, maximum) in [(1, 4), (2, 8), (4, 16), (60, 72), (3600, 3612)] {
            let wait = Duration::from_secs(minimum);
            let end = Duration::from_secs(maximum);
            assert_eq!(spread(wait, 0), wait);
            assert_eq!(spread(wait, u16::MAX), end);
            let middle = spread(wait, u16::MAX / 2);
            assert!(wait < middle && middle < end);
        }
        assert_eq!(spread(Duration::MAX, u16::MAX), Duration::MAX);
    }
}
