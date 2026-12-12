//! Hosts sampled through bedside (`bedside` feature): a fake daemon on a
//! loopback TCP pair, which every platform has, the memory of hosts without
//! one, and, when asked for (`--ignored`), the real local daemon and the SSH
//! hosts named in `SHEPRD_BEDSIDE_HOSTS`.
use super::super::{
    Error, Reading, Taken,
    bedside::{Bedside, Missing, unreachable},
    history::{HISTORY, Trend},
};
use super::Sample;
use crate::{i18n::errors::Localize, usage::Host};
use bedside_client::{
    Client, Conn, ConnError,
    proto::{self, codec::Put, resp},
    transport::Stream,
};
use std::{
    io::Write,
    net::{TcpListener, TcpStream},
    path::Path,
    time::{Duration, Instant, SystemTime},
};

const MIB: u64 = 1 << 20;

/// The daemon's end and a client on the other, over loopback TCP.
fn pair() -> (TcpStream, Client) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (daemon, _) = listener.accept().unwrap();
    (daemon, Client::from_conn(Conn::new(Stream::Tcp(client))))
}

fn info(out: &mut Vec<u8>, text: &str) {
    let at = proto::begin(out, resp::INFO);
    out.extend_from_slice(text.as_bytes());
    proto::end(out, at);
}

fn directory(out: &mut Vec<u8>, series: &[(&str, u32)]) {
    let at = proto::begin(out, resp::DIRECTORY);
    out.u32le(1);
    out.u16le(u16::try_from(series.len()).unwrap());
    for (name, scale) in series {
        proto::str16(out, name);
        out.u32le(*scale);
    }
    proto::end(out, at);
}

pub(super) fn live(out: &mut Vec<u8>, time: i64, values: &[i32]) {
    let at = proto::begin(out, resp::LIVE);
    out.i64le(time);
    out.u16le(u16::try_from(values.len()).unwrap());
    for value in values {
        out.i32le(*value);
    }
    proto::end(out, at);
}

/// An `E` frame: the daemon refusing a request by `name`.
fn refused(out: &mut Vec<u8>, name: &str) {
    let at = proto::begin(out, resp::ERR);
    out.extend_from_slice(name.as_bytes());
    proto::end(out, at);
}

/// A source on a daemon that answers `info`, refuses the history query as
/// a daemon without one would, then sends `series` and `samples`, then
/// hangs up once the test drops the returned stream.
fn daemon(
    text: &str,
    series: &[(&str, u32)],
    samples: &[(i64, &[i32])],
    home: Option<&Path>,
) -> (TcpStream, crate::Result<Bedside>) {
    let mut history = Vec::new();
    refused(&mut history, "UnknownRequest");
    answering(
        text,
        &history,
        series,
        samples,
        home,
        false,
        SystemTime::now(),
    )
}

/// As [`daemon`], answering the history query with the frame `history`;
/// `gpu` asks for the cards' history too, and `now` ends the window.
pub(super) fn answering(
    text: &str,
    history: &[u8],
    series: &[(&str, u32)],
    samples: &[(i64, &[i32])],
    home: Option<&Path>,
    gpu: bool,
    now: SystemTime,
) -> (TcpStream, crate::Result<Bedside>) {
    let (mut daemon, client) = pair();
    let mut out = Vec::new();
    info(&mut out, text);
    out.extend_from_slice(history);
    directory(&mut out, series);
    for (time, values) in samples {
        live(&mut out, *time, values);
    }
    daemon.write_all(&out).unwrap();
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
    ];
    let older = [0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 1, 0, 0, 1];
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
    ];
    let (daemon, source) = daemon(
        "host=box\nproto=3\nos=linux\ncores=12\nboot=1000\nfs.root=/\nfs.root.dev=nvme0n1\n\
fs.models=/mnt/models\ngpu.g0=RTX 3090\ngpu.a0=Radeon\n",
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
    daemon.shutdown(std::net::Shutdown::Write).unwrap();
    let error = source.sample(false).unwrap_err();
    assert!(
        matches!(
            error,
            crate::Error::SystemLoad(Error::Bedside(ConnError::Closed))
        ),
        "no newer sample, then the end: {error:?}"
    );
}

/// Apple and Raspberry Pi GPUs share system memory; without `gpu` no card
/// is read at all.
#[test]
fn cards_without_their_own_memory_report_only_how_busy_they_are() {
    let (mut daemon, source) = daemon(
        "proto=3\nos=macos\ngpu.m0=Apple M1 Pro GPU\ngpu.v0=V3D\n",
        &[("m0.u", 1), ("v0.u", 1)],
        &[(10, &[30, 50])],
        None,
    );
    let mut source = source.unwrap();
    assert_eq!(source.sample(false).unwrap().gpu, None);
    let mut out = Vec::new();
    live(&mut out, 11, &[30, 50]);
    daemon.write_all(&out).unwrap();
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
    ];
    let values: &[i32] = &[10, 100, 20, 200, 30, 300];
    let disk = |text: &str, home: Option<&Path>| {
        let (_daemon, source) = daemon(text, series, &[(1, values)], home);
        source.unwrap().sample(false).unwrap().disk.unwrap().total / MIB
    };
    let linux = "proto=3\nos=linux\nfs.root=/\nfs.home=/home\nfs.data=/srv/data\n";
    assert_eq!(disk(linux, None), 200);
    assert_eq!(disk(linux, Some(Path::new("/srv/data/me"))), 300);
    // `/homework` is not under `/home`.
    assert_eq!(disk(linux, Some(Path::new("/homework"))), 100);
    let macos = "proto=3\nos=macos\nfs.root=/\nfs.data=/Volumes/Data\n";
    assert_eq!(disk(macos, None), 100);
}

#[test]
fn a_host_without_a_listed_home_filesystem_has_no_disk() {
    let (_daemon, source) = daemon(
        "proto=3\nos=linux\nfs.data=/srv/data\n",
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

/// A host whose `bedside connect --stdio` ends at once, as one without
/// bedside does, fails with the connection's error as the cause.
#[test]
fn a_connection_that_ends_at_once_fails_with_its_cause() {
    let (daemon, client) = pair();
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

/// SSH failing (255) or a host too slow to answer says nothing about its
/// bedside; a missing command (127), a daemon that is not running, or
/// another protocol does.
#[test]
fn only_an_unreachable_host_keeps_its_bedside_unknown() {
    let bedside = |error| crate::Error::from(Error::Bedside(error));
    assert!(unreachable(&bedside(ConnError::Exited(exited(255)))));
    assert!(unreachable(&bedside(ConnError::Timeout)));
    assert!(!unreachable(&bedside(ConnError::Exited(exited(127)))));
    assert!(!unreachable(&bedside(ConnError::Exited(exited(1)))));
    assert!(!unreachable(&bedside(ConnError::Closed)));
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
