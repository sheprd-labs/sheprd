//! What gathering this computer's load and listening ports costs Sheprd,
//! with and without its bedside daemon: the features' own workers, polled
//! as a window polls them, for a while. Run alone under `/usr/bin/time -l`
//! to read the process's CPU time, context switches and memory:
//!
//! ```text
//! SHEPRD_COST_BEDSIDE=1 SHEPRD_COST_SECONDS=120 /usr/bin/time -l \
//!   target/debug/deps/sheprd_gpui-… --ignored --exact \
//!   system_load::tests::cost::gathering_for_a_while
//! ```
use crate::{listening_ports::ListeningPorts, system_load::SystemLoad, usage::Host};
use std::time::{Duration, Instant};

#[test]
#[ignore = "a measurement: run alone, with SHEPRD_COST_BEDSIDE and SHEPRD_COST_SECONDS"]
fn gathering_for_a_while() {
    let bedside = std::env::var("SHEPRD_COST_BEDSIDE").is_ok_and(|value| value == "1");
    let seconds = std::env::var("SHEPRD_COST_SECONDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(60);
    #[cfg(feature = "bedside")]
    super::super::set_bedside(bedside);
    let mut load = SystemLoad::default();
    let mut ports = ListeningPorts::default();
    let until = Instant::now() + Duration::from_secs(seconds);
    let (mut samples, mut scans) = (0_u32, 0_u32);
    while Instant::now() < until {
        // As a window does: the GPU is sampled, the ports are shown.
        samples += u32::from(load.poll([Host::Local], true));
        scans += u32::from(ports.poll([Host::Local]));
        std::thread::sleep(Duration::from_millis(250));
    }
    let reading = load.get(&Host::Local);
    eprintln!(
        "bedside={bedside} seconds={seconds} load_changes={samples} port_changes={scans} \
         from_bedside={:?} error={:?}",
        reading.map(|reading| reading.bedside()),
        reading.and_then(|reading| reading.error()),
    );
    assert!(reading.is_some_and(|reading| reading.latest().is_some()));
}
