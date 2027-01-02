//! Watches this computer's herdr-core for a holder that stopped answering:
//! the core then names no program in any terminal, so chats show their
//! terminal instead of the chat view, and nothing starts. Once the core
//! itself confirms it, Sheprd restarts the core, which the programs in its
//! terminals survive, and a window says so. Another computer's core is
//! watched by the Sheprd running there.
//!
//! The restart gives the holder a core with a fresh link. It cannot wake a
//! holder that is itself frozen: the restart then fails, the window says so,
//! and the new core serves the same programs once the holder goes on.

use super::{Error, hub};
use sheprd_core_client::{Core, Endpoint, stall};
use std::{
    sync::{Mutex, Once, PoisonError},
    time::{Duration, Instant},
};

/// How often a core that looks healthy is asked.
const EVERY: Duration = Duration::from_secs(30);
/// How often one that names no program is asked again.
const SUSPECT_EVERY: Duration = Duration::from_secs(3);
/// How many looks in a row must name no program before a probe is started:
/// a core that just started takes a moment to name them.
const LOOKS: u32 = 3;
/// How long after a probe no other is made, whatever it found, so a core
/// that stays stuck is not restarted over and over.
const REST: Duration = Duration::from_secs(10 * 60);

static WATCH: Once = Once::new();
/// The last restart's outcome, until a window shows it.
static OUTCOME: Mutex<Option<Result<(), Error>>> = Mutex::new(None);

/// Starts the watcher, once per process.
pub(super) fn watch(endpoint: &Endpoint) {
    // The App Store build may not start a core, the demo has none, and a
    // test must never reach the user's. The probe is a Unix program.
    if cfg!(any(test, not(unix), feature = "mas")) || crate::demo::active() {
        return;
    }
    WATCH.call_once(|| {
        let endpoint = endpoint.clone();
        let spawned = std::thread::Builder::new()
            .name("herdr-core-watch".into())
            .spawn(move || {
                let mut looks = Looks::default();
                loop {
                    if let Err(error) = look(&endpoint, &mut looks) {
                        tracing::debug!(%error, "Could not check herdr-core's holder");
                    }
                    std::thread::sleep(looks.pause());
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "Could not watch herdr-core's holder");
        }
    });
}

/// The outcome of a restart no window has shown yet.
pub(super) fn take_outcome() -> Option<Result<(), Error>> {
    OUTCOME
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

fn look(endpoint: &Endpoint, looks: &mut Looks) -> Result<(), sheprd_core_client::Error> {
    // Read first: a restart made while this looks is not made again.
    let seen = hub::restarts();
    let core = match Core::connect(endpoint) {
        Ok(core) => core,
        Err(error) => {
            looks.clear();
            return Err(error);
        }
    };
    let suspected = stall::suspected(&core.list(false)?.terminals);
    if !looks.probe(suspected, Instant::now()) || !stall::confirm(&core)? {
        return Ok(());
    }
    tracing::warn!("Restarting this computer's herdr-core, whose holder stopped answering");
    let outcome = hub::repair(seen).map(drop);
    if let Err(error) = &outcome {
        tracing::warn!(%error, "Could not restart herdr-core");
    }
    *OUTCOME.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
    Ok(())
}

/// When to probe, from what each look found.
#[derive(Default)]
struct Looks {
    probed: Option<Instant>,
    suspicious: u32,
}

impl Looks {
    /// Takes one look's finding; true when a probe should decide.
    fn probe(&mut self, suspected: bool, now: Instant) -> bool {
        let resting = self
            .probed
            .is_some_and(|probed| now.saturating_duration_since(probed) < REST);
        if !suspected || resting {
            self.clear();
            return false;
        }
        self.suspicious += 1;
        if self.suspicious < LOOKS {
            return false;
        }
        self.clear();
        self.probed = Some(now);
        true
    }

    fn clear(&mut self) {
        self.suspicious = 0;
    }

    fn pause(&self) -> Duration {
        if self.suspicious > 0 {
            SUSPECT_EVERY
        } else {
            EVERY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_looks_in_a_row_that_name_no_program_probe() {
        let mut looks = Looks::default();
        let now = Instant::now();
        assert!(!looks.probe(true, now));
        assert_eq!(looks.pause(), SUSPECT_EVERY);
        assert!(!looks.probe(true, now));
        assert!(!looks.probe(false, now));
        assert_eq!(looks.pause(), EVERY);
        assert!(!looks.probe(true, now));
        assert!(!looks.probe(true, now));
        assert!(looks.probe(true, now));
    }

    #[test]
    fn a_core_that_stays_stuck_is_left_alone_for_a_while() {
        let mut looks = Looks::default();
        let now = Instant::now();
        let probes = |looks: &mut Looks, now| (0..LOOKS).any(|_| looks.probe(true, now));
        assert!(probes(&mut looks, now));
        assert!(!probes(&mut looks, now + REST / 2));
        assert_eq!(looks.pause(), EVERY);
        assert!(probes(&mut looks, now + REST));
    }
}
