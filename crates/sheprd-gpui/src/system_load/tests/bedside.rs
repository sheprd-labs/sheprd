//! Hosts sampled through bedside (`bedside` feature): bedside-client's
//! fake daemon, the memory of hosts without one, and, when asked for
//! (`--ignored`), the real local daemon and the SSH hosts named in
//! `SHEPRD_BEDSIDE_HOSTS`.
use super::super::{
    Error, Reading, Taken,
    bedside::{Bedside, Missing, failed, unreachable},
    history::{HISTORY, Trend},
};
use super::Sample;
use crate::{i18n::errors::Localize, usage::Host};
#[cfg(unix)]
use bedside_client::Client;
use bedside_client::{ConnError, proto, proto::QueryResult, testing::FakeDaemon};
use std::{
    path::Path,
    time::{Duration, Instant, SystemTime},
};

const MIB: u64 = 1 << 20;

/// A source on a daemon that answers `info`, refuses the history query as
/// a daemon without one would, then sends `series` and `samples`; it hangs
/// up once the test drops the returned daemon.
fn daemon(
    text: &str,
    series: &[(&str, u32)],
    samples: &[(i64, &[i32])],
    home: Option<&Path>,
) -> (FakeDaemon, crate::Result<Bedside>) {
    answering(text, None, series, samples, home, false, SystemTime::now())
}

/// As [`daemon`], answering the history query with `history` (None: an
/// unknown request, as a daemon without history answers); `gpu` asks for
/// the cards' history too, and `now` ends the window.
pub(super) fn answering(
    text: &str,
    history: Option<&QueryResult>,
    series: &[(&str, u32)],
    samples: &[(i64, &[i32])],
    home: Option<&Path>,
    gpu: bool,
    now: SystemTime,
) -> (FakeDaemon, crate::Result<Bedside>) {
    let (client, mut daemon) = FakeDaemon::pair().unwrap();
    daemon.info(text).unwrap();
    match history {
        Some(history) => daemon.history(history).unwrap(),
        None => daemon.error(proto::err::UNKNOWN_REQUEST).unwrap(),
    }
    daemon.directory(series).unwrap();
    for (time, values) in samples {
        daemon.live(*time, values).unwrap();
    }
    (daemon, Bedside::start(client, None, home, gpu, now))
}

/// The newer of two samples is the one read, with NVIDIA and AMD cards and
/// the root filesystem holding home directories.
#[test]
fn a_bedside_host_reads_its_newest_sample() {
    let series: &[(&str, u32)] = &[
        ("cpu", 10),
        ("load1", 100),
        ("load5", 100),
        ("load15", 100),
        ("mem.used", 1),
        ("mem.total", 1),
        ("fs.root.used", 1),
        ("fs.root.size", 1),
        ("fs.models.used", 1),
        ("fs.models.size", 1),
        ("g0.u", 1),
        ("g0.mem", 1),
        ("g0.memt", 1),
        ("a0.u", 1),
        ("a0.vram", 1),
        ("a0.vramt", 1),
        ("fs.root.avail", 1),
        ("fs.models.avail", 1),
    ];
    let older = [0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0];
    let newer = [
        255,
        150,
        120,
        90,
        4096,
        16384,
        1000,
        4000,
        7,
        9,
        40,
        2048,
        24576,
        20,
        proto::NONE,
        512,
        3000,
        2,
    ];
    let (mut daemon, source) = daemon(
        "host=box\nproto=4\nos=linux\ncores=12\nboot=1000\nfs.root=/\nfs.root.dev=nvme0n1\n\
fs.models=/mnt/models\ngpu.g0=RTX 3090\ngpu_series.g0=nvidia,g0.u,g0.mem,g0.memt,,\n\
gpu.a0=Radeon\ngpu_series.a0=amd,a0.u,a0.vram,a0.vramt,,\n",
        series,
        &[(1_500, &older), (1_501, &newer)],
        None,
    );
    let mut source = source.unwrap();
    let sample = source.sample(true).unwrap();
    assert_eq!(sample.cpu, Some(25.5));
    assert_eq!(sample.cores, Some(12));
    assert_eq!(sample.load, Some([1.5, 1.2, 0.9]));
    assert_eq!(sample.uptime, Some(501));
    let memory = sample.memory.unwrap();
    assert_eq!((memory.used, memory.total), (4096 * MIB, 16384 * MIB));
    let disk = sample.disk.unwrap();
    assert_eq!((disk.available, disk.total), (3000 * MIB, 4000 * MIB));
    let gpu = sample.gpu.unwrap();
    assert_eq!((gpu.count, gpu.busy), (2, Some(30.)));
    // The AMD card's used VRAM is missing this time, so only NVIDIA's counts.
    let vram = gpu.memory.unwrap();
    assert_eq!((vram.used, vram.total), (2048 * MIB, 24576 * MIB));
    // The daemon hangs up: an end of stream, not a reset for requests it
    // never read.
    daemon.close().unwrap();
    let error = source.sample(false).unwrap_err();
    assert!(
        matches!(
            error,
            crate::Error::SystemLoad(Error::Bedside(ConnError::Closed))
        ),
        "no newer sample, then the end: {error:?}"
    );
}

/// Apple and Raspberry Pi GPUs share system memory: what an Apple GPU has
/// in use of it is not shown as video memory. Without `gpu` no card is
/// read at all.
#[test]
fn cards_without_their_own_memory_report_only_how_busy_they_are() {
    let (mut daemon, source) = daemon(
        "proto=4\nos=macos\ngpu.m0=Apple M1 Pro GPU\ngpu_series.m0=apple,m0.u,m0.mem,,,\n\
gpu.v0=V3D\ngpu_series.v0=broadcom,v0.u,,,,\n",
        &[("m0.u", 1), ("m0.mem", 1), ("m0.memt", 1), ("v0.u", 1)],
        &[(10, &[30, 2048, 32768, 50])],
        None,
    );
    let mut source = source.unwrap();
    assert_eq!(source.sample(false).unwrap().gpu, None);
    daemon.live(11, &[30, 2048, 32768, 50]).unwrap();
    let gpu = source.sample(true).unwrap().gpu.unwrap();
    assert_eq!((gpu.count, gpu.busy, gpu.memory), (2, Some(40.), None));
}

/// The disk is the filesystem whose mount point holds home directories:
/// a `/home` of its own over the root, `/` on macOS, and this machine's
/// real home when it is known.
#[test]
fn the_disk_is_the_filesystem_holding_home_directories() {
    let series: &[(&str, u32)] = &[
        ("fs.root.used", 1),
        ("fs.root.size", 1),
        ("fs.home.used", 1),
        ("fs.home.size", 1),
        ("fs.data.used", 1),
        ("fs.data.size", 1),
        ("fs.root.avail", 1),
        ("fs.home.avail", 1),
        ("fs.data.avail", 1),
    ];
    let values: &[i32] = &[10, 100, 20, 200, 30, 300, 90, 180, 270];
    let disk = |text: &str, home: Option<&Path>| {
        let (_daemon, source) = daemon(text, series, &[(1, values)], home);
        source.unwrap().sample(false).unwrap().disk.unwrap().total / MIB
    };
    let linux = "proto=4\nos=linux\nfs.root=/\nfs.home=/home\nfs.data=/srv/data\n";
    assert_eq!(disk(linux, None), 200);
    assert_eq!(disk(linux, Some(Path::new("/srv/data/me"))), 300);
    // `/homework` is not under `/home`.
    assert_eq!(disk(linux, Some(Path::new("/homework"))), 100);
    let macos = "proto=4\nos=macos\nfs.root=/\nfs.data=/Volumes/Data\n";
    assert_eq!(disk(macos, None), 100);
}

/// A daemon that says which filesystem holds its user's home (`home_fs`,
/// bedside after 0.3.0) is believed over the mount points, on any host.
#[test]
fn the_daemons_home_filesystem_is_the_disk() {
    let series: &[(&str, u32)] = &[
        ("fs.root.used", 1),
        ("fs.root.size", 1),
        ("fs.home.used", 1),
        ("fs.home.size", 1),
        ("fs.home.avail", 1),
        ("fs.root.avail", 1),
    ];
    let (_daemon, source) = daemon(
        "proto=4\nos=linux\nfs.root=/\nfs.home=/home\nhome_fs=root\n",
        series,
        &[(1, &[10, 100, 20, 200, 150, 90])],
        Some(Path::new("/home/me")),
    );
    let disk = source.unwrap().sample(false).unwrap().disk.unwrap();
    assert_eq!((disk.available, disk.total), (90 * MIB, 100 * MIB));
    // What is free to users is the filesystem's `.avail`.
    let (_daemon, source) = daemon(
        "proto=4\nos=linux\nfs.root=/\nfs.home=/home\nhome_fs=home\n",
        series,
        &[(1, &[10, 100, 20, 200, 150, 90])],
        None,
    );
    let disk = source.unwrap().sample(false).unwrap().disk.unwrap();
    assert_eq!((disk.available, disk.total), (150 * MIB, 200 * MIB));
}

/// A card is read by the series its daemon names for it
/// (`gpu_series.<prefix>`), whatever its vendor or prefix letter.
#[test]
fn a_card_is_read_by_the_series_its_daemon_names() {
    let (_daemon, source) = daemon(
        "proto=4\nos=linux\ngpu.x0=Arc A770\ngpu_series.x0=intel,x0.busy,x0.vr,x0.vrt,,\n",
        &[("x0.busy", 1), ("x0.vr", 1), ("x0.vrt", 1)],
        &[(1, &[64, 1024, 16384])],
        None,
    );
    let gpu = source.unwrap().sample(true).unwrap().gpu.unwrap();
    assert_eq!((gpu.count, gpu.busy), (1, Some(64.)));
    let vram = gpu.memory.unwrap();
    assert_eq!((vram.used, vram.total), (1024 * MIB, 16384 * MIB));
}

#[test]
fn a_host_without_a_listed_home_filesystem_has_no_disk() {
    let (_daemon, source) = daemon(
        "proto=4\nos=linux\nfs.data=/srv/data\n",
        &[("fs.data.used", 1), ("fs.data.size", 1)],
        &[(1, &[1, 2])],
        None,
    );
    assert_eq!(source.unwrap().sample(false).unwrap().disk, None);
}

/// A daemon of another protocol, or one that does not say, is refused
/// before subscribing, so the host is read directly instead.
#[test]
fn another_protocol_is_refused() {
    let (_daemon, source) = daemon("proto=2\n", &[], &[], None);
    let error = source.err().unwrap();
    assert!(matches!(
        error,
        crate::Error::SystemLoad(Error::BedsideProtocol(Some(2)))
    ));
    assert!(error.localize().contains('2'));
    let (_daemon, source) = daemon("host=box\n", &[], &[], None);
    assert!(matches!(
        source.err().unwrap(),
        crate::Error::SystemLoad(Error::BedsideProtocol(None))
    ));
}

/// A daemon whose hello names another protocol says which side to upgrade.
#[test]
fn a_hello_of_another_version_says_which_side_to_upgrade() {
    let older = failed(ConnError::Version { daemon: 3 });
    assert!(matches!(
        older,
        crate::Error::SystemLoad(Error::BedsideProtocol(Some(3)))
    ));
    assert!(
        older.localize().contains("bedside there"),
        "{}",
        older.localize()
    );
    let newer = failed(ConnError::Version { daemon: 5 }).localize();
    assert!(newer.contains("Sheprd."), "{newer}");
    assert!(!unreachable(&failed(ConnError::Version { daemon: 3 })));
}

/// A host whose `bedside connect --stdio` ends at once, as one without
/// bedside does, fails with the connection's error as the cause.
#[test]
fn a_connection_that_ends_at_once_fails_with_its_cause() {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    drop(daemon);
    let error = Bedside::start(client, None, None, false, SystemTime::now())
        .err()
        .unwrap();
    let crate::Error::SystemLoad(inner @ Error::Bedside(_)) = &error else {
        panic!("{error:?}");
    };
    assert!(std::error::Error::source(inner).is_some());
    assert_eq!(
        inner.localize(),
        "Could not read this host's bedside daemon."
    );
}

fn exited(code: i32) -> std::process::ExitStatus {
    #[cfg(unix)]
    let status = std::os::unix::process::ExitStatusExt::from_raw(code << 8);
    #[cfg(windows)]
    let status = std::os::windows::process::ExitStatusExt::from_raw(code.cast_unsigned());
    status
}

/// SSH failing (255), a connection that drops, or a host too slow to
/// answer says nothing about its bedside; a missing command (127), a
/// daemon that is not running (69, or 1 from bedside 0.3.0), or another
/// protocol does: bedside-client's `failure()` sorts them.
#[test]
fn only_an_unreachable_host_keeps_its_bedside_unknown() {
    let bedside = |error| crate::Error::from(Error::Bedside(error));
    assert!(unreachable(&bedside(ConnError::Exited(exited(255)))));
    assert!(unreachable(&bedside(ConnError::Timeout)));
    assert!(unreachable(&bedside(ConnError::Closed)));
    assert!(!unreachable(&bedside(ConnError::Exited(exited(127)))));
    assert!(!unreachable(&bedside(ConnError::Exited(exited(
        proto::NO_DAEMON_EXIT
    )))));
    assert!(!unreachable(&bedside(ConnError::Exited(exited(1)))));
    assert!(!unreachable(&bedside(ConnError::Server(
        bedside_client::ServerError::UnknownRequest
    ))));
    assert!(!unreachable(&Error::BedsideProtocol(Some(2)).into()));
}

/// A host without bedside runs a shell that cannot find it, which exits
/// 127: the connection's first request reports that status.
#[cfg(unix)]
#[test]
fn a_host_without_bedside_reports_the_missing_command() {
    let mut command = sheprd_client::new_command("/bin/sh");
    command.args(["-c", "exit 127"]);
    let client = Client::over_command(command).unwrap();
    let error = Bedside::start(client, None, None, false, SystemTime::now())
        .err()
        .unwrap();
    assert!(
        matches!(
            &error,
            crate::Error::SystemLoad(Error::Bedside(ConnError::Exited(status)))
                if status.code() == Some(127)
        ),
        "{error:?}"
    );
    assert!(!unreachable(&error));
}

/// A host found without bedside is not asked again until its wait is over:
/// a minute for this machine, ten for an SSH host. Kinds of host bedside
/// does not serve are never asked.
#[test]
fn hosts_without_bedside_are_asked_again_later() {
    let now = Instant::now();
    let ssh = Host::Ssh("box".into());
    let mut missing = Missing::default();
    assert!(missing.due(&ssh, now) && missing.due(&Host::Local, now));
    missing.insert(&ssh, now);
    missing.insert(&Host::Local, now);
    let minute = now + Duration::from_secs(60);
    assert!(!missing.due(&ssh, minute));
    assert!(missing.due(&Host::Local, minute));
    assert!(!missing.due(&ssh, now + Duration::from_secs(599)));
    assert!(missing.due(&ssh, now + Duration::from_secs(600)));
    // Another host is not affected, and an answer clears the memory.
    assert!(missing.due(&Host::Ssh("other".into()), now));
    missing.remove(&ssh);
    assert!(missing.due(&ssh, now));
    // Transport/timeout failures get their own retry backoff.
    missing.insert_retry(&ssh, now);
    assert!(!missing.due(&ssh, now + Duration::from_secs(59)));
    assert!(missing.due(&ssh, now + Duration::from_secs(60)));
    for host in [Host::Wsl("Ubuntu".into()), Host::Demo] {
        assert!(!missing.due(&host, now), "{host:?}");
    }
}

/// Where a reading came from shows with its sample, and moving between
/// bedside and the host's shell redraws.
#[test]
fn a_reading_remembers_whether_bedside_supplied_it() {
    let mut reading = Reading::default();
    let taken = |bedside| {
        Ok(Taken {
            sample: Sample::default(),
            bedside,
            ..Taken::default()
        })
    };
    assert!(reading.take(&taken(true)), "the first sample shows");
    assert!(reading.bedside());
    assert!(!reading.take(&taken(true)));
    assert!(reading.take(&taken(false)), "the source changed");
    assert!(!reading.bedside());
    let error = Error::Bedside(ConnError::Closed).into();
    assert!(reading.take(&Err(error)), "a failure shows");
    assert!(
        reading
            .error()
            .is_some_and(|error| error.contains("bedside"))
    );
}

/// An SSH bedside link opened under an older shared master generation is
/// invalidated by `reconsider` so the worker reopens on the new generation.
#[test]
fn reconsider_drops_bedside_source_when_ssh_generation_changes() {
    let host = Host::Ssh("stale-ssh-gen-bedside-test".into());
    let current = sheprd_client::shared_generation("stale-ssh-gen-bedside-test");
    let (_daemon, source) = daemon("proto=4\nos=linux\n", &[("cpu", 10)], &[], None);
    let mut bedside = source.unwrap();
    bedside.set_ssh_generation(current);
    assert!(!bedside.stale_ssh(&host));
    let mut active = Some(super::super::Source::Bedside(Box::new(bedside)));
    super::super::reconsider_with(&host, &mut active, Instant::now(), false, true, false);
    assert!(active.is_some(), "matching SSH generation keeps the link");
    if let Some(super::super::Source::Bedside(ref mut bedside)) = active {
        bedside.set_ssh_generation(current.wrapping_add(1));
        assert!(bedside.stale_ssh(&host));
    }
    super::super::reconsider_with(&host, &mut active, Instant::now(), false, true, false);
    assert!(active.is_none(), "stale SSH generation must drop the link");
}

/// Moving a host to bedside-only drops an existing direct sampler so a
/// disconnected SSH host stops running shell probes.
#[test]
fn reconsider_drops_direct_source_when_host_becomes_bedside_only() {
    let host = Host::Ssh("bedside-only-drop-test".into());
    let mut active = Some(super::super::Source::open_direct(&Host::Local, false, false).unwrap());
    super::super::reconsider_with(&host, &mut active, Instant::now(), false, false, false);
    assert!(active.is_some(), "connected host keeps direct source");
    super::super::reconsider_with(&host, &mut active, Instant::now(), false, false, true);
    assert!(
        active.is_none(),
        "bedside-only host must drop direct source instead of running probes"
    );
}

/// A live sample failure on a bedside connection falls back to direct reads,
/// resets the trend clock, and backs off retrying bedside.
#[test]
fn live_sample_failure_falls_back_to_direct_reads() {
    let mut windows = false;
    let mut source = None;
    let mut trend = super::super::ClockedTrend::default();
    trend.switch_clock(true);
    let taken = super::super::fallback_after_bedside_failure(
        &Host::Demo,
        failed(ConnError::Timeout),
        &mut windows,
        false,
        &mut source,
        &mut trend,
    )
    .unwrap();
    assert!(!taken.bedside);
    assert!(taken.sample.cpu.is_some());
    assert!(source.is_some());
    // Recording a timeout failure on an SSH host puts it into backoff.
    let ssh_host = Host::Ssh("live-sample-failure-backoff-test".into());
    let now = Instant::now();
    assert!(!super::super::bedside::backed_off(&ssh_host, now));
    super::super::bedside::record_failure(&ssh_host, &failed(ConnError::Timeout), now);
    assert!(super::super::bedside::backed_off(&ssh_host, now));
}

/// A daemon advertising more than 16 GPUs is capped so `sample` cannot be
/// forced to iterate an unbounded card list on every tick.
#[test]
fn daemon_gpu_list_is_capped_per_host() {
    let mut info = String::from("proto=4\nos=linux\n");
    let mut series_owned = Vec::new();
    for i in 0..24 {
        info.push_str(&format!(
            "gpu.g{i}=Card {i}\ngpu_series.g{i}=nvidia,g{i}.u,g{i}.mem,g{i}.memt,,\n"
        ));
        series_owned.push((format!("g{i}.u"), 1u32));
    }
    let series: Vec<(&str, u32)> = series_owned.iter().map(|(n, s)| (n.as_str(), *s)).collect();
    // First 16 cards at 50%, cards 16..24 at 100%: if capped at 16, mean is 50%.
    let values: Vec<i32> = (0..24).map(|i| if i < 16 { 50 } else { 100 }).collect();
    let (_daemon, source) = daemon(&info, &series, &[(1_500, &values)], None);
    let sample = source.unwrap().sample(true).unwrap();
    assert_eq!(sample.gpu.and_then(|gpu| gpu.busy), Some(50.));
}

/// `cargo test -p sheprd-gpui -- --ignored bedside_live` with this
/// machine's daemon running on its default socket; read-only.
#[test]
#[ignore = "needs a running bedside daemon"]
fn bedside_live_local_daemon() {
    let mut source = Bedside::open(&Host::Local, true).unwrap();
    live_history(&mut source, "local");
    for _ in 0..3 {
        let sample = source.sample(true).unwrap();
        eprintln!("local: {sample:?}");
        assert!(sample.cpu.is_some() && sample.memory.is_some() && sample.cores.is_some());
        assert!(sample.disk.is_some() && sample.uptime.is_some());
        std::thread::sleep(source.interval());
    }
}

/// `SHEPRD_BEDSIDE_HOSTS=lin-big-omarchy,lin-omarchy cargo test … --
/// --ignored bedside_live`: each host through `ssh HOST bedside connect
/// --stdio`.
#[test]
#[ignore = "needs SSH hosts running bedside"]
fn bedside_live_ssh_hosts() {
    let Ok(hosts) = std::env::var("SHEPRD_BEDSIDE_HOSTS") else {
        return;
    };
    for host in hosts.split(',').filter(|host| !host.is_empty()) {
        let started = Instant::now();
        let mut source = Bedside::open(&Host::Ssh(host.to_owned()), true).unwrap();
        eprintln!("{host}: open took {:?}", started.elapsed());
        live_history(&mut source, host);
        for _ in 0..3 {
            let sample = source.sample(true).unwrap();
            eprintln!("{host}: {sample:?}");
            assert!(sample.cpu.is_some() && sample.memory.is_some());
            assert!(sample.disk.is_some() && sample.uptime.is_some());
            std::thread::sleep(source.interval());
        }
    }
}

/// A live daemon's history fills the CPU graph at once, and it says how
/// often it samples.
fn live_history(source: &mut Bedside, name: &str) {
    let interval = source.interval();
    let mut trend = Trend::default();
    source
        .take_backfill()
        .expect("the daemon answers history")
        .fill(&mut trend);
    let bars: Vec<f32> = trend.cpu.values().collect();
    eprintln!("{name}: every {interval:?}, backfilled {bars:?}");
    assert!(interval >= Duration::from_millis(100) && interval <= Duration::from_secs(60));
    assert!(bars.len() >= HISTORY - 2, "{name}: {} bars", bars.len());
    assert!(bars.iter().all(|cpu| (0.0..=100.).contains(cpu)));
}
