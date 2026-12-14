//! Everything a bedside host's newest sample says, kept whole for the rich
//! tooltip and the System monitor's live graphs, with the daemon's info and
//! the CPU's recent shares.

use bedside_client::{Info, OwnedSample};
use std::{collections::VecDeque, sync::Arc};

/// A bedside host's newest sample and its info.
#[derive(Clone, Debug)]
pub(crate) struct Glance {
    pub info: Arc<Info>,
    pub sample: OwnedSample,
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
/// connection.
impl PartialEq for Glance {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.info, &other.info) && self.sample.live_time() == other.sample.live_time()
    }
}
