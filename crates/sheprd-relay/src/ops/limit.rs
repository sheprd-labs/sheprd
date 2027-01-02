//! Rate limits as token buckets in memory, and the keys addresses are
//! limited by. A restart resets them, and their keys never reach the disk
//! or the logs.

use std::{
    collections::HashMap,
    hash::Hash,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};
/// The most keys one limiter tracks, which bounds its memory.
const MAX_KEYS: usize = 65_536;
const MINUTE_MS: u64 = 60_000;

/// A bucket's size and how fast it refills.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rate {
    pub burst: u32,
    pub per_minute: u32,
}

impl Rate {
    /// `per_minute`, with a quarter of it (at least five) allowed at once.
    #[must_use]
    pub fn per_minute(per_minute: u32) -> Self {
        Self {
            burst: (per_minute / 4).max(5),
            per_minute,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Bucket {
    /// One token costs MINUTE_MS units. Each millisecond earns exactly
    /// per_minute units, even across frequent denied requests.
    credit: u64,
    updated_ms: u64,
}

/// What a limiter says to one request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Allowed,
    /// The key spent its bucket: the caller is going too fast.
    Limited,
    /// The limiter tracks as many keys as it may and this one is new: the
    /// caller is refused, but did nothing wrong.
    Full,
}

/// One token bucket per key, up to a bound.
#[derive(Debug)]
pub struct Limiter<K> {
    buckets: HashMap<K, Bucket>,
    max_keys: usize,
    rate: Rate,
}

impl<K: Eq + Hash> Limiter<K> {
    #[must_use]
    pub fn new(rate: Rate) -> Self {
        Self::bounded(rate, MAX_KEYS)
    }

    #[must_use]
    pub fn bounded(rate: Rate, max_keys: usize) -> Self {
        Self {
            buckets: HashMap::new(),
            max_keys,
            rate,
        }
    }

    /// Whether `key` may go ahead at `now_ms`, spending one if so.
    pub fn allow(&mut self, key: K, now_ms: u64) -> bool {
        self.check(key, now_ms) == Outcome::Allowed
    }

    /// What [`Limiter::check`] would say for `key` at `now_ms`, without
    /// spending or tracking anything: a new key with room is allowed.
    #[must_use]
    pub fn peek(&self, key: &K, now_ms: u64) -> Outcome {
        match self.buckets.get(key) {
            Some(bucket) if refilled(*bucket, self.rate, now_ms) < MINUTE_MS => Outcome::Limited,
            Some(_) => Outcome::Allowed,
            // Full only if no slot would come free: `check` would drop the
            // buckets that refilled first.
            None if self.buckets.len() >= self.max_keys
                && self.buckets.values().all(|bucket| {
                    refilled(*bucket, self.rate, now_ms) < u64::from(self.rate.burst) * MINUTE_MS
                }) =>
            {
                Outcome::Full
            }
            None => Outcome::Allowed,
        }
    }

    /// [`Limiter::allow`], saying why not. When every slot is held by a
    /// key that has spent something, a new key is refused as
    /// [`Outcome::Full`] rather than pushing out one that is being limited.
    /// `now_ms` must come from a monotonic clock: a clock stepping back
    /// would stop refills.
    pub fn check(&mut self, key: K, now_ms: u64) -> Outcome {
        let rate = self.rate;
        let full = u64::from(rate.burst) * MINUTE_MS;
        if self.buckets.len() >= self.max_keys && !self.buckets.contains_key(&key) {
            self.buckets
                .retain(|_, bucket| refilled(*bucket, rate, now_ms) < full);
            if self.buckets.len() >= self.max_keys {
                return Outcome::Full;
            }
        }
        let bucket = self.buckets.entry(key).or_insert(Bucket {
            credit: full,
            updated_ms: now_ms,
        });
        bucket.credit = refilled(*bucket, rate, now_ms);
        bucket.updated_ms = bucket.updated_ms.max(now_ms);
        if bucket.credit < MINUTE_MS {
            return Outcome::Limited;
        }
        bucket.credit -= MINUTE_MS;
        Outcome::Allowed
    }
}

/// `bucket`'s level at `now_ms`. A clock that went back adds nothing.
fn refilled(bucket: Bucket, rate: Rate, now_ms: u64) -> u64 {
    let elapsed = now_ms.saturating_sub(bucket.updated_ms);
    let gained = elapsed.saturating_mul(u64::from(rate.per_minute));
    bucket
        .credit
        .saturating_add(gained)
        .min(u64::from(rate.burst) * MINUTE_MS)
}

#[test]
fn extreme_rate_refills_to_the_burst_without_overflow() {
    let rate = Rate::per_minute(u32::MAX);
    let empty = Bucket {
        credit: 0,
        updated_ms: 0,
    };
    assert_eq!(
        refilled(empty, rate, u64::MAX),
        u64::from(rate.burst) * MINUTE_MS
    );
}

/// What a source is limited by: its IPv4 address, or its IPv6 /64, since one
/// customer usually holds a whole /64.
#[must_use]
pub fn source_key(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => {
            let bits = u128::from(address) & !u128::from(u64::MAX);
            IpAddr::V6(Ipv6Addr::from(bits))
        }
        address => address,
    }
}

/// The wide block `address` falls in: its IPv6 /48 or IPv4 /24, where an
/// attacker's many addresses usually sit together.
#[must_use]
pub fn wide_key(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V4(address) => IpAddr::V4(Ipv4Addr::from(u32::from(address) & 0xffff_ff00)),
        IpAddr::V6(address) => {
            IpAddr::V6(Ipv6Addr::from(u128::from(address) & !((1u128 << 80) - 1)))
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::ops::limit::{Limiter, Rate};

    #[test]
    fn reconnect_burst_keeps_partial_credit_through_denials() {
        for (per_minute, burst, interval) in [(30, 7, 2000), (60, 15, 1000), (120, 30, 500)] {
            let mut limiter = Limiter::new(Rate::per_minute(per_minute));
            for _ in 0..burst {
                assert!(limiter.allow(1, 0));
            }
            assert!(limiter.allow(2, 0));
            for ms in 0..interval {
                assert!(!limiter.allow(1, ms));
            }
            assert!(limiter.allow(1, interval));
            assert!(!limiter.allow(1, interval));
        }
    }

    #[test]
    fn reconnect_burst_caps_credit_and_never_refills_twice_after_clock_regression() {
        let mut limiter = Limiter::new(Rate {
            per_minute: 7,
            burst: 1,
        });
        assert!(limiter.allow(1, 100));
        assert!(!limiter.allow(1, 0));
        assert!(!limiter.allow(1, 8671));
        assert!(limiter.allow(1, 8672));
        assert!(limiter.allow(1, u64::MAX));
        assert!(!limiter.allow(1, u64::MAX));
    }
}
