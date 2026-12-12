//! When to hold lid sleep off: one check per step, on a thread of its own.

use crate::config::status_bar::LidClosed;
use std::{
    io,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};

/// How long a hold stands before the next check.
const CHECK: Duration = Duration::from_secs(5 * 60);
/// How soon to look again after a check that failed, and while not holding.
const RETRY: Duration = Duration::from_secs(60);
/// Failed checks in a row that end a hold, so one lost packet does not.
const MISSES: u8 = 2;

/// What the thread reads and changes; tests stand in for the real machine.
pub(super) trait Machine {
    /// Stops the sleep a closing lid starts, or allows it again.
    fn hold(&mut self, held: bool) -> io::Result<()>;
    fn online(&mut self) -> bool;
    /// On battery, with little charge left.
    fn battery_low(&mut self) -> bool;
}

pub(super) struct Lid<M> {
    machine: M,
    held: bool,
    /// Checks in a row that found no internet.
    misses: u8,
}

impl<M: Machine> Lid<M> {
    pub(super) fn new(machine: M) -> Self {
        Self {
            machine,
            held: false,
            misses: 0,
        }
    }

    /// Checks once and holds or releases; how long until the next check,
    /// `None` while the policy needs none.
    fn step(&mut self, policy: LidClosed) -> Option<Duration> {
        if policy == LidClosed::Sleep {
            self.misses = 0;
            self.set(false);
            return None;
        }
        // The battery first: reading it is cheap, and a low one needs no probe.
        let wanted = if self.machine.battery_low() {
            false
        } else if policy == LidClosed::Awake || self.machine.online() {
            self.misses = 0;
            true
        } else {
            self.misses = self.misses.saturating_add(1);
            self.held && self.misses < MISSES
        };
        let settled = self.set(wanted);
        Some(if settled && self.held && self.misses == 0 {
            CHECK
        } else {
            RETRY
        })
    }

    /// Whether the machine now does what was asked.
    fn set(&mut self, held: bool) -> bool {
        if held == self.held {
            return true;
        }
        match self.machine.hold(held) {
            Ok(()) => self.held = held,
            Err(error) => {
                tracing::warn!(category = "caffeine", %error, held, "could not change lid sleep");
            }
        }
        self.held == held
    }
}

/// Follows each policy sent until the sender drops, then allows lid sleep.
pub(super) fn run<M: Machine>(policies: &Receiver<LidClosed>, mut lid: Lid<M>) {
    let mut policy = LidClosed::Sleep;
    let mut wait = None;
    loop {
        let next = match wait {
            Some(wait) => policies.recv_timeout(wait),
            None => policies.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match next {
            Ok(sent) => policy = sent,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        wait = lid.step(policy);
    }
    lid.set(false);
}

#[cfg(test)]
mod tests;
