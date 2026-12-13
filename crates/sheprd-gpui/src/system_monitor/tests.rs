#![allow(clippy::expect_used, clippy::unwrap_used)]

#[cfg(feature = "bedside")]
mod catalog;
#[cfg(feature = "bedside")]
mod data;
mod en_xa;
#[cfg(feature = "bedside")]
mod feed;
#[cfg(feature = "bedside")]
mod grid;
mod page;
#[cfg(feature = "bedside")]
mod plot;
#[cfg(feature = "bedside")]
mod sensors;
#[cfg(feature = "bedside")]
mod summary;
#[cfg(feature = "bedside")]
mod tip_card;

/// Tests that put a bedside link where this machine's would be, or open a
/// monitor that would use it, take turns.
pub(super) static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(feature = "bedside")]
use crate::system_load::{Glance, bedside::Counts};
#[cfg(feature = "bedside")]
use bedside_client::{Info, testing::FakeDaemon};
#[cfg(feature = "bedside")]
use std::sync::Arc;

/// A Linux box with four cores, an NVIDIA card, two filesystems, a disk,
/// an interface, two temperature sensors, a fan, power and a battery,
/// serving processes, ports, agents, jobs and alerts.
#[cfg(feature = "bedside")]
pub(super) const INFO: &str = "proto=4\nhost=box\nversion=0.4.0\nos=linux\ncpu=Ryzen 5\n\
cores=4\nboot=1000\ninterval=1\ngpu.g0=RTX 3090\n\
gpu_series.g0=nvidia,g0.u,g0.mem,g0.memt,g0.pw,g0.t\nfs.root=/\nfs.data=/data\nhome_fs=root\n\
fan.0=CPU fan\nprocs=cpu,mem\nagents=claude\njobs=1\nalerts=1\n\
price_per_kwh=0.30\ncurrency=$\n";

#[cfg(feature = "bedside")]
pub(super) const SERIES: &[(&str, u32)] = &[
    ("cpu", 10),
    ("cpu.max", 10),
    ("c.0", 1),
    ("c.1", 1),
    ("c.2", 1),
    ("c.3", 1),
    ("load1", 100),
    ("load5", 100),
    ("load15", 100),
    ("mem.used", 1),
    ("mem.total", 1),
    ("mem.avail", 1),
    ("swap.used", 1),
    ("swap.total", 1),
    ("g0.u", 1),
    ("g0.mem", 1),
    ("g0.memt", 1),
    ("g0.pw", 10),
    ("g0.t", 1),
    ("fs.root.used", 1),
    ("fs.root.size", 1),
    ("fs.root.avail", 1),
    ("fs.data.used", 1),
    ("fs.data.size", 1),
    ("fs.data.avail", 1),
    ("d.nvme0n1.r", 1),
    ("d.nvme0n1.w", 1),
    ("n.eth0.rx", 1),
    ("n.eth0.tx", 1),
    ("t.cpu", 1),
    ("t.nvme0", 1),
    ("fan.0", 1),
    ("p.wall", 10),
    ("p.pkg", 10),
    ("batt", 1),
    ("ac", 1),
    ("batt.min", 1),
];

/// [`SERIES`]' values, with `cpu` as the total.
#[cfg(feature = "bedside")]
pub(super) fn values(cpu: f64) -> Vec<Option<f64>> {
    [
        cpu, 90., 10., 20., 30., 95., 1.5, 1.2, 0.9, 8_192., 16_384., 7_000., 512., 2_048., 45.,
        6_144., 24_576., 210., 64., 400_000., 1_000_000., 600_000., 100., 1_000., 900., 2_048.,
        512., 1_024., 256., 71., 48., 1_200., 120., 45., 80., 1., 95.,
    ]
    .into_iter()
    .map(Some)
    .collect()
}

/// A glance at the box with `cpu` busy at `time`, through bedside-client's
/// fake daemon.
#[cfg(feature = "bedside")]
pub(super) fn glance(time: i64, cpu: f64) -> Arc<Glance> {
    let (client, mut daemon) = FakeDaemon::pair().unwrap();
    daemon.directory(SERIES).unwrap();
    daemon.sample(time, &values(cpu)).unwrap();
    let mut live = client.subscribe().unwrap();
    let sample = live
        .latest_or_wait(Some(std::time::Duration::from_secs(5)))
        .unwrap()
        .to_owned();
    Arc::new(Glance {
        info: Arc::new(Info::parse(INFO.as_bytes())),
        sample,
        counts: Counts {
            agents_working: Some(2),
            agents_waiting: Some(1),
            jobs: Some(3),
            alerts: Some(1),
        },
        recent: [10., 30., 42.].into(),
    })
}

/// [`glance`] again on the same info, so it reads as the same connection.
#[cfg(feature = "bedside")]
pub(super) fn later(first: &Glance, time: i64, cpu: f64) -> Arc<Glance> {
    let next = glance(time, cpu);
    Arc::new(Glance {
        info: first.info.clone(),
        sample: next.sample.clone(),
        counts: first.counts,
        recent: first.recent.clone(),
    })
}
