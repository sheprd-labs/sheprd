//! `SHEPRD_BEDSIDE_HOSTS=lin-big-omarchy,lin-omarchy cargo test -p
//! sheprd-gpui --lib -- --ignored bedside_live_link`: this machine's daemon
//! and each named SSH host's, read-only. Each connection serves its
//! samples, a listening-sockets request when the daemon lists them, and a
//! day of minute history for the capacity record, in turns.
use super::super::bedside::Bedside;
use crate::usage::Host;
use bedside_client::SortKey;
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
        let started = Instant::now();
        let listening = link.listening(Duration::from_secs(10)).unwrap();
        eprintln!(
            "{host:?}: {} listening sockets (complete: {}) in {:?}",
            listening.listeners.len(),
            listening.complete,
            started.elapsed()
        );
        assert!(!listening.listeners.is_empty());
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

/// The System monitor's requests, each answered by every daemon that
/// serves it: processes (by CPU and by memory), agents with and without
/// their details, running jobs and alerts.
#[test]
#[ignore = "needs running bedside daemons"]
fn bedside_live_link_serves_the_monitors_requests() {
    let timeout = Duration::from_secs(10);
    for host in hosts() {
        let mut source = Bedside::open(&host, false).unwrap();
        let link = source.link().clone();
        source.sample(false).unwrap();
        let info = link.info().clone();
        if info.serves_procs() {
            for key in [SortKey::Cpu, SortKey::Mem] {
                let processes = link.processes(key, 20, timeout).unwrap();
                eprintln!(
                    "{host:?}: {} processes by {key:?}",
                    processes.processes.len()
                );
                assert!(!processes.processes.is_empty());
            }
        }
        if info.serves_agents() {
            for details in [true, false] {
                let answer = link.agents(details, timeout).unwrap();
                eprintln!("{host:?}: agents ({details}): {} bytes", answer.len());
            }
        }
        if info.tracks_jobs() {
            let answer = link.jobs(timeout).unwrap();
            eprintln!("{host:?}: jobs: {} bytes", answer.len());
        }
        if info.serves_alerts() {
            link.alerts(timeout).unwrap();
        }
        assert!(source.sample(false).unwrap().cpu.is_some());
    }
}
