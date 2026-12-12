#![allow(clippy::unwrap_used)]
use super::{super::battery, *};
use std::sync::{Arc, Mutex};

/// A stand-in Mac whose network and battery a test sets, and which records
/// each change to lid sleep.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    offline: bool,
    battery_low: bool,
    /// The helper cannot start.
    broken: bool,
    probes: usize,
    holds: Vec<bool>,
}

impl Fake {
    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.0.lock().unwrap());
    }

    fn holds(&self) -> Vec<bool> {
        self.0.lock().unwrap().holds.clone()
    }

    fn probes(&self) -> usize {
        self.0.lock().unwrap().probes
    }
}

impl Machine for Fake {
    fn hold(&mut self, held: bool) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.broken {
            return Err(io::Error::other("no helper"));
        }
        state.holds.push(held);
        Ok(())
    }

    fn online(&mut self) -> bool {
        let mut state = self.0.lock().unwrap();
        state.probes += 1;
        !state.offline
    }

    fn battery_low(&mut self) -> bool {
        self.0.lock().unwrap().battery_low
    }
}

#[test]
fn online_holds_while_the_internet_answers_and_releases_after_two_misses() {
    let fake = Fake::default();
    let mut lid = Lid::new(fake.clone());
    assert_eq!(lid.step(LidClosed::Online), Some(CHECK));
    assert_eq!(lid.step(LidClosed::Online), Some(CHECK));
    assert_eq!(fake.holds(), [true]);

    // One lost probe keeps the hold and looks again soon.
    fake.set(|state| state.offline = true);
    assert_eq!(lid.step(LidClosed::Online), Some(RETRY));
    assert_eq!(fake.holds(), [true]);
    assert_eq!(lid.step(LidClosed::Online), Some(RETRY));
    assert_eq!(fake.holds(), [true, false]);

    // Offline holds nothing; the first answer holds again.
    assert_eq!(lid.step(LidClosed::Online), Some(RETRY));
    fake.set(|state| state.offline = false);
    assert_eq!(lid.step(LidClosed::Online), Some(CHECK));
    assert_eq!(fake.holds(), [true, false, true]);
}

#[test]
fn a_probe_that_answers_again_forgets_the_miss_before_it() {
    let fake = Fake::default();
    let mut lid = Lid::new(fake.clone());
    lid.step(LidClosed::Online);
    for _ in 0..3 {
        fake.set(|state| state.offline = true);
        assert_eq!(lid.step(LidClosed::Online), Some(RETRY));
        fake.set(|state| state.offline = false);
        assert_eq!(lid.step(LidClosed::Online), Some(CHECK));
    }
    assert_eq!(fake.holds(), [true]);
}

#[test]
fn awake_holds_without_probing_the_network() {
    let fake = Fake::default();
    fake.set(|state| state.offline = true);
    let mut lid = Lid::new(fake.clone());
    assert_eq!(lid.step(LidClosed::Awake), Some(CHECK));
    assert_eq!((fake.holds(), fake.probes()), (vec![true], 0));
}

#[test]
fn a_low_battery_releases_either_policy_until_it_charges() {
    for policy in [LidClosed::Online, LidClosed::Awake] {
        let fake = Fake::default();
        let mut lid = Lid::new(fake.clone());
        lid.step(policy);
        fake.set(|state| state.battery_low = true);
        assert_eq!(lid.step(policy), Some(RETRY));
        assert_eq!(fake.holds(), [true, false]);
        fake.set(|state| state.battery_low = false);
        assert_eq!(lid.step(policy), Some(CHECK));
        assert_eq!(fake.holds(), [true, false, true]);
    }
}

#[test]
fn sleep_releases_at_once_and_needs_no_further_check() {
    let fake = Fake::default();
    let mut lid = Lid::new(fake.clone());
    lid.step(LidClosed::Awake);
    assert_eq!(lid.step(LidClosed::Sleep), None);
    assert_eq!(lid.step(LidClosed::Sleep), None);
    assert_eq!(fake.holds(), [true, false]);
}

#[test]
fn a_hold_that_fails_is_tried_again_soon() {
    let fake = Fake::default();
    fake.set(|state| state.broken = true);
    let mut lid = Lid::new(fake.clone());
    assert_eq!(lid.step(LidClosed::Awake), Some(RETRY));
    fake.set(|state| state.broken = false);
    assert_eq!(lid.step(LidClosed::Awake), Some(CHECK));
    assert_eq!(fake.holds(), [true]);
}

#[test]
fn the_thread_follows_each_policy_and_releases_when_its_sender_drops() {
    let fake = Fake::default();
    let (watch, policies) = std::sync::mpsc::channel();
    let thread = {
        let fake = fake.clone();
        std::thread::spawn(move || run(&policies, Lid::new(fake)))
    };
    watch.send(LidClosed::Awake).unwrap();
    watch.send(LidClosed::Sleep).unwrap();
    watch.send(LidClosed::Awake).unwrap();
    drop(watch);
    thread.join().unwrap();
    assert_eq!(fake.holds(), [true, false, true, false]);
}

#[test]
fn the_battery_is_low_only_on_battery_below_a_fifth() {
    let on_battery = |percent: u8| {
        format!(
            "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=24576099)\t{percent}%; discharging; 6:35 remaining present: true\n"
        )
    };
    assert!(battery::low(&on_battery(19)));
    assert!(battery::low(&on_battery(5)));
    assert!(!battery::low(&on_battery(20)));
    assert!(!battery::low(&on_battery(100)));
    // Charging, a desktop Mac, and a report that says nothing.
    assert!(!battery::low(
        "Now drawing from 'AC Power'\n -InternalBattery-0 (id=24576099)\t9%; charging; 1:10 remaining present: true\n"
    ));
    assert!(!battery::low("Now drawing from 'AC Power'\n"));
    assert!(!battery::low(""));
}
