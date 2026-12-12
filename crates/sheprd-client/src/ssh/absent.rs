//! Hosts a bridge found without Herdr 1. Such a host refuses every attempt
//! the same way until someone installs it, so the attempts back off, from
//! [`FIRST`] doubling to [`LONGEST`], and an attempt inside its wait is
//! answered with the same refusal without starting `ssh` at all. A bridge
//! that connects, or the user asking again (`forget_missing_herdr`), ends the
//! wait.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// The wait after a host is first found without Herdr 1.
const FIRST: Duration = Duration::from_secs(30);
/// The longest wait between attempts.
const LONGEST: Duration = Duration::from_secs(10 * 60);

/// Each SSH target found without Herdr 1, with its failures in a row and
/// until when it is not tried again; bounded by the saved hosts.
#[derive(Debug, Default)]
pub(super) struct Absences {
    hosts: HashMap<String, Absence>,
}

#[derive(Debug, Clone, Copy)]
struct Absence {
    failures: u32,
    until: Instant,
}

impl Absences {
    /// Whether `target` was found without Herdr 1 and its wait has not ended.
    pub(super) fn waiting(&self, target: &str, now: Instant) -> bool {
        self.hosts
            .get(target)
            .is_some_and(|absence| now < absence.until)
    }

    /// An attempt found no Herdr 1 on `target`: wait twice as long as last
    /// time before the next.
    pub(super) fn missing(&mut self, target: &str, now: Instant) {
        let absence = self.hosts.entry(target.to_owned()).or_insert(Absence {
            failures: 0,
            until: now,
        });
        absence.failures = absence.failures.saturating_add(1);
        absence.until = now + wait(absence.failures);
    }

    /// `target` has a Herdr 1 again, or the user asks to look again.
    pub(super) fn forget(&mut self, target: &str) {
        self.hosts.remove(target);
    }
}

/// The wait after `failures` attempts in a row found no Herdr 1.
fn wait(failures: u32) -> Duration {
    FIRST
        .saturating_mul(1 << failures.saturating_sub(1).min(16))
        .min(LONGEST)
}

fn absences() -> &'static Mutex<Absences> {
    static ABSENCES: OnceLock<Mutex<Absences>> = OnceLock::new();
    ABSENCES.get_or_init(Mutex::default)
}

fn with<T>(f: impl FnOnce(&mut Absences) -> T) -> T {
    f(&mut absences().lock().unwrap_or_else(PoisonError::into_inner))
}

pub(super) fn waiting(target: &str) -> bool {
    with(|absences| absences.waiting(target, Instant::now()))
}

pub(super) fn missing(target: &str) {
    with(|absences| absences.missing(target, Instant::now()));
}

pub(super) fn forget(target: &str) {
    with(|absences| absences.forget(target));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_double_from_thirty_seconds_to_ten_minutes() {
        let waits: Vec<u64> = (1..=8).map(|n| wait(n).as_secs()).collect();
        assert_eq!(waits, [30, 60, 120, 240, 480, 600, 600, 600]);
        assert_eq!(wait(u32::MAX), LONGEST);
    }

    #[test]
    fn a_host_without_herdr_is_left_alone_until_its_wait_ends() {
        let mut absences = Absences::default();
        let now = Instant::now();
        assert!(!absences.waiting("devbox", now));
        absences.missing("devbox", now);
        assert!(absences.waiting("devbox", now + Duration::from_secs(29)));
        assert!(!absences.waiting("devbox", now + FIRST));
        assert!(!absences.waiting("other", now), "hosts wait apart");
        let later = now + FIRST;
        absences.missing("devbox", later);
        assert!(absences.waiting("devbox", later + Duration::from_secs(59)));
        assert!(!absences.waiting("devbox", later + Duration::from_secs(60)));
    }

    #[test]
    fn forgetting_a_host_tries_it_at_once_and_starts_the_backoff_over() {
        let mut absences = Absences::default();
        let now = Instant::now();
        (0..5).for_each(|_| absences.missing("devbox", now));
        assert!(absences.waiting("devbox", now + Duration::from_secs(479)));
        absences.forget("devbox");
        assert!(!absences.waiting("devbox", now));
        absences.missing("devbox", now);
        assert!(!absences.waiting("devbox", now + FIRST));
    }

    #[test]
    fn a_waiting_host_is_refused_without_starting_ssh() {
        // A host no `ssh` could reach: anything but the gate would fail
        // another way, and slowly.
        let target = "absent-gate.invalid";
        missing(target);
        let stop = std::sync::atomic::AtomicBool::new(false);
        let started = Instant::now();
        let refused = crate::ssh::connect(target, "default", &stop).err();
        assert!(
            matches!(
                refused,
                Some(crate::Error::Ssh(crate::ssh::Error::Refused(
                    crate::SshFailure::HerdrMissing
                )))
            ),
            "{refused:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        crate::ssh::forget_missing_herdr(target);
        assert!(!waiting(target));
    }
}
