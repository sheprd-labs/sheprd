//! Everything a bedside host's newest sample says, kept whole for the rich
//! tooltip and the System monitor's live graphs, with the daemon's info and
//! a few counts no sample carries: coding agents working and waiting, jobs
//! running and alerts active. The counts are asked for on the sampler's
//! own connection, only of a daemon that serves them: when its events
//! tell of a change of that kind, or every [`COUNTS`] from a daemon
//! without events.

use super::{Changed, Link, records};
use bedside_client::{Info, OwnedSample};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

/// How often the counts are asked for again, from a daemon without events.
pub(crate) const COUNTS: Duration = Duration::from_secs(15);
/// How often a count is asked for again from a daemon with events that
/// told of no change of its kind: a net for an event lost on the way.
pub(crate) const QUIET_COUNTS: Duration = Duration::from_secs(5 * 60);
/// The kinds counted, in the order [`Counter`] keeps them.
const KINDS: [Changed; 3] = [Changed::Agents, Changed::Jobs, Changed::Alerts];
/// The longest a count's answer is waited for: a slow one is skipped
/// rather than holding the next sample.
const COUNT_TIMEOUT: Duration = Duration::from_secs(2);

/// What a host's daemon counts beyond its samples; None where it does not
/// serve that kind, or its answer failed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub agents_working: Option<u32>,
    pub agents_waiting: Option<u32>,
    pub jobs: Option<u32>,
    pub alerts: Option<u32>,
}

impl Counts {
    /// Asks `link`'s daemon for each count it serves.
    #[cfg(test)]
    pub(crate) fn ask(link: &Link) -> Self {
        let mut counts = Self::default();
        for kind in KINDS {
            counts.ask_kind(link, kind);
        }
        counts
    }

    /// Asks `link`'s daemon for the count of `kind`, if it serves it.
    fn ask_kind(&mut self, link: &Link, kind: Changed) {
        let info = link.info();
        match kind {
            Changed::Agents => {
                let agents = info
                    .serves_agents()
                    .then(|| link.agents(false, COUNT_TIMEOUT))
                    .and_then(|answer| {
                        answer
                            .and_then(|json| records::agents(&json))
                            .map_err(note)
                            .ok()
                    });
                (self.agents_working, self.agents_waiting) = match agents {
                    Some(agents) => {
                        let (working, waiting) = Self::states(&agents);
                        (Some(working), Some(waiting))
                    }
                    None => (None, None),
                };
            }
            Changed::Jobs => {
                self.jobs = info
                    .tracks_jobs()
                    .then(|| link.jobs(COUNT_TIMEOUT))
                    .and_then(|answer| {
                        answer
                            .and_then(|json| records::jobs(&json))
                            .map_err(note)
                            .ok()
                    })
                    .map(|jobs| count(jobs.len()));
            }
            Changed::Alerts => {
                self.alerts = info
                    .serves_alerts()
                    .then(|| link.alerts(COUNT_TIMEOUT))
                    .and_then(|answer| answer.map_err(note).ok())
                    .map(|alerts| count(alerts.active().count()));
            }
            Changed::Listening => {}
        }
    }

    /// Sessions working, and those whose process waits for its user.
    pub(crate) fn states(agents: &[records::Agent]) -> (u32, u32) {
        agents
            .iter()
            .fold((0, 0), |(working, waiting), agent| match agent.state {
                records::AgentState::Working => (working + 1, waiting),
                records::AgentState::Idle => (working, waiting + 1),
                records::AgentState::Recent => (working, waiting),
            })
    }
}

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn note(error: crate::Error) -> crate::Error {
    tracing::debug!(
        category = "system-load",
        error = %crate::i18n::errors::with_causes(&error),
        "a bedside count was not read"
    );
    error
}

/// A bedside host's newest sample, its info, and its counts.
#[derive(Clone, Debug)]
pub(crate) struct Glance {
    pub info: Arc<Info>,
    pub sample: OwnedSample,
    pub counts: Counts,
    /// The CPU's share in the last [`RECENT`] samples, oldest first, for
    /// the tooltip's small graph.
    pub recent: Arc<[f32]>,
}

/// Samples the tooltip's CPU graph shows.
pub(crate) const RECENT: usize = 60;

/// The CPU's recent shares, kept by the sampler as it reads: one shared
/// copy per sample, which every glance of that sample holds.
#[derive(Debug, Default)]
pub(super) struct Recent {
    values: VecDeque<f32>,
    pub shared: Arc<[f32]>,
}

impl Recent {
    /// Adds the newest sample's share; a sample without one adds nothing.
    pub(super) fn push(&mut self, cpu: Option<f64>) {
        let Some(cpu) = cpu else {
            return;
        };
        if self.values.len() == RECENT {
            self.values.pop_front();
        }
        self.values.push_back(cpu as f32);
        self.shared = self.values.iter().copied().collect();
    }
}

/// Two glances are the same when they hold the same sample of the same
/// connection, with the same counts.
impl PartialEq for Glance {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.info, &other.info)
            && self.sample.live_time() == other.sample.live_time()
            && self.counts == other.counts
    }
}

/// When each count is due again, and the last read.
#[derive(Debug, Default)]
pub(crate) struct Counter {
    pub counts: Counts,
    /// For each of [`KINDS`], the link's changes of that kind when it was
    /// last asked for, and when.
    asked: [Option<(u64, Instant)>; 3],
}

impl Counter {
    /// Asks again for each count whose kind the daemon's events changed,
    /// or, without events, when [`COUNTS`] have passed; and for any when
    /// [`QUIET_COUNTS`] have.
    pub(crate) fn refresh(&mut self, link: &Link, now: Instant) {
        for (kind, asked) in KINDS.into_iter().zip(&mut self.asked) {
            let changes = link.changes(kind);
            let due = asked.is_none_or(|(seen, at)| {
                let quiet = now.saturating_duration_since(at);
                if link.has_events() {
                    seen != changes || quiet >= QUIET_COUNTS
                } else {
                    quiet >= COUNTS
                }
            });
            if due {
                // Marked before asking: an event during the answer asks
                // again.
                *asked = Some((changes, now));
                self.counts.ask_kind(link, kind);
            }
        }
    }
}
