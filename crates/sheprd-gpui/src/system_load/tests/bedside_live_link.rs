//! `SHEPRD_BEDSIDE_HOSTS=lin-big-omarchy,lin-omarchy cargo test -p
//! sheprd-gpui --lib -- --ignored bedside_live_link`: this machine's daemon
//! and each named SSH host's, read-only. Each connection serves its
//! samples, a listening-sockets request when the daemon lists them, and a
//! day of minute history for the capacity record, in turns.
use super::super::bedside::Bedside;
use crate::usage::Host;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn hosts() -> Vec<Host> {
    let mut hosts = vec![Host::Local];
    if let Ok(names) = std::env::var("SHEPRD_BEDSIDE_HOSTS") {
        hosts.extend(
            names
                .split(',')
                .filter(|name| !name.is_empty())
                .map(|name| Host::Ssh(name.to_owned())),
        );
    }
    hosts
}

#[test]
#[ignore = "needs running bedside daemons"]
fn bedside_live_link_serves_requests_between_samples() {
    for host in hosts() {
        let mut source = Bedside::open(&host, false).unwrap();
        let link = source.link().clone();
        source.sample(false).unwrap();
        if link.info().serves_listening() {
            let started = Instant::now();
            let listening = link.listening(Duration::from_secs(10)).unwrap();
            eprintln!(
                "{host:?}: {} listening sockets (complete: {}) in {:?}",
                listening.listeners.len(),
                listening.complete,
                started.elapsed()
            );
            assert!(!listening.listeners.is_empty());
        } else {
            eprintln!("{host:?}: this daemon does not list listening sockets");
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let start = now - now % 1_800 - 86_400;
        let started = Instant::now();
        let frame = link
            .history(
                start,
                start + 86_400,
                60,
                &["cpu", "mem.used", "mem.total"],
                Duration::from_secs(10),
            )
            .unwrap();
        let peaks = crate::capacity::bedside_peaks(&frame);
        eprintln!(
            "{host:?}: a day of minutes ({} buckets) in {:?}: {} half hours, last {:?}",
            frame.nb,
            started.elapsed(),
            peaks.len(),
            peaks.iter().next_back()
        );
        assert!(!peaks.is_empty());
        // Samples go on after the requests.
        assert!(source.sample(false).unwrap().cpu.is_some());
    }
}
