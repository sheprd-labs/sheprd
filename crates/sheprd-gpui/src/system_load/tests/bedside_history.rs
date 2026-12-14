//! A bedside host's graphs filled from the daemon's stored history when it
//! connects, and after a reconnect, through the fake daemon of
//! `tests/bedside.rs`; and how often it is read.
use super::super::{
    cadence,
    history::{HISTORY, Trend},
};
use super::Sample;
use super::bedside::answering;
use crate::config::system_load::Interval;
use bedside_client::{
    proto::{self, Agg, QueryResult, req},
    testing::FakeDaemon,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 2026-12-12 09:00:00 UTC, a whole number of bars after the epoch.
const NOW: i64 = 1_796_979_600;

fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(NOW as u64)
}

/// A history answer over `[start, start + 2 × buckets)` in 2-second buckets:
/// for each series its scale and, per bucket, the raw values in it.
fn history(start: i64, buckets: i64, series: &[(&str, u32, &[&[i64]])]) -> QueryResult {
    let names: Vec<&str> = series.iter().map(|(name, ..)| *name).collect();
    let mut result = QueryResult::new(&names, start, start + 2 * buckets, 2, "raw");
    for (index, (_, scale, values)) in series.iter().enumerate() {
        let series = &mut result.series[index];
        series.scale = *scale;
        for (bucket, values) in values.iter().enumerate() {
            let mut agg = Agg::default();
            for value in *values {
                agg.add_raw(*value);
            }
            series.aggs[bucket] = agg;
        }
    }
    result
}

/// The history query the client sent: start, end, step and names.
fn query(daemon: &mut FakeDaemon) -> (i64, i64, u32, Vec<String>) {
    assert_eq!(daemon.request().unwrap().0, req::INFO, "info first");
    let (kind, body) = daemon.request().unwrap();
    assert_eq!(kind, req::QUERY, "then the history query");
    let query = proto::decode_query(&body).unwrap();
    let names = query
        .names
        .iter()
        .map(|name| String::from_utf8(name.to_vec()).unwrap())
        .collect();
    assert_eq!(
        daemon.request().unwrap().0,
        req::SUBSCRIBE,
        "then the subscription"
    );
    (query.start, query.stop, query.step, names)
}

const CARDS: &str = "proto=4\nos=linux\ninterval=1\ngpu.g0=RTX 3090\n\
gpu_series.g0=nvidia,g0.u,g0.mem,g0.memt,,\ngpu.a0=Radeon\ngpu_series.a0=amd,a0.u,a0.vram,a0.vramt,,\n";

/// The window ends at the current bar, plus one for a clock running
/// ahead, and starts [`HISTORY`] bars back; each bar is the mean of the
/// samples stored in it, and the GPU's the mean of its cards'.
#[test]
fn connecting_fills_the_graphs_from_the_daemons_history() {
    let start = NOW - 2 * (HISTORY as i64 - 1);
    let mut cpu: Vec<&[i64]> = vec![&[100, 300]; HISTORY];
    // A bucket the daemon has nothing for is left out, not drawn as zero.
    cpu[3] = &[];
    let answer = history(
        start,
        HISTORY as i64 + 1,
        &[
            ("cpu", 10, &cpu),
            ("g0.u", 1, &[&[40, 60], &[80]]),
            ("a0.u", 1, &[&[10], &[]]),
        ],
    );
    let series: &[(&str, u32)] = &[("cpu", 10), ("g0.u", 1), ("a0.u", 1)];
    let (mut daemon, source) = answering(
        CARDS,
        Some(&answer),
        series,
        &[(NOW, &[555, 50, 30])],
        None,
        true,
        now(),
    );
    let mut source = source.unwrap();
    let (from, to, step, names) = query(&mut daemon);
    assert_eq!((from, to, step), (start, NOW + 4, 2));
    assert_eq!(names, ["cpu", "g0.u", "a0.u"]);
    assert_eq!(source.interval(), Duration::from_secs(1));
    let mut trend = Trend::default();
    source.take_backfill().unwrap().fill(&mut trend);
    assert!(source.take_backfill().is_none(), "taken once");
    let bars: Vec<f32> = trend.cpu.values().collect();
    assert_eq!(bars.len(), HISTORY - 1);
    assert!(bars.iter().all(|cpu| *cpu == 20.), "{bars:?}");
    let gpu: Vec<f32> = trend.gpu.values().collect();
    assert_eq!(gpu, [30., 80.]);
    // The live sample of the current bar joins it.
    let sample = source.sample(true).unwrap();
    assert_eq!(source.time(), Some(NOW * 1_000));
    trend.record(NOW * 1_000, &sample);
    assert_eq!(trend.cpu.values().last(), Some((20. * 2. + 55.5) / 3.));
}

/// Without `gpu` only CPU is asked for, and a daemon that refuses the query
/// (or has no history) leaves the graphs to fill from live samples.
#[test]
fn a_daemon_without_history_is_read_live() {
    let (mut daemon, source) = answering(
        CARDS,
        None,
        &[("cpu", 10)],
        &[(NOW, &[123])],
        None,
        false,
        now(),
    );
    let mut source = source.unwrap();
    assert_eq!(query(&mut daemon).3, ["cpu"]);
    assert!(source.take_backfill().is_none());
    assert_eq!(source.sample(false).unwrap().cpu, Some(12.3));
}

/// After a reconnect the slots missed while away are filled from the new
/// connection's history; those already drawn keep their bars, and only
/// the newest [`HISTORY`] stay.
#[test]
fn a_reconnect_fills_the_gap() {
    let mut trend = Trend::default();
    let before = NOW - 2 * 12;
    for second in 0..6 {
        let at = (before + second) * 1_000;
        trend.record(
            at,
            &Sample {
                cpu: Some(10.),
                ..Sample::default()
            },
        );
    }
    assert_eq!(trend.cpu.values().collect::<Vec<_>>(), [10., 10., 10.]);
    let start = NOW - 2 * (HISTORY as i64 - 1);
    let answer = history(
        start,
        HISTORY as i64,
        &[("cpu", 10, &[&[900][..]; HISTORY][..])],
    );
    let (_daemon, source) = answering(
        CARDS,
        Some(&answer),
        &[("cpu", 10)],
        &[(NOW, &[0])],
        None,
        false,
        now(),
    );
    source.unwrap().take_backfill().unwrap().fill(&mut trend);
    let bars: Vec<f32> = trend.cpu.values().collect();
    assert_eq!(bars.len(), HISTORY);
    let kept = bars.iter().filter(|cpu| **cpu == 10.).count();
    assert_eq!(kept, 3, "{bars:?}");
    assert_eq!(bars.last(), Some(&90.));
}

/// The daemon's interval sets the cadence under `"bedside"`, within a
/// second and a minute; a number applies to every host.
#[test]
fn a_bedside_host_is_read_as_often_as_its_daemon_samples() {
    let fast = |text: &str| {
        let (_daemon, source) = answering(text, None, &[], &[], None, false, now());
        source.unwrap().interval()
    };
    assert_eq!(
        fast("proto=4\n"),
        Duration::from_secs(1),
        "unsaid: a second"
    );
    let quarter = fast("proto=4\ninterval=0.25\n");
    assert_eq!(quarter, Duration::from_millis(250));
    assert_eq!(
        cadence::interval(Interval::Bedside, Some(quarter)),
        Duration::from_secs(1)
    );
    assert_eq!(
        cadence::interval(Interval::Bedside, Some(Duration::from_secs(5))),
        Duration::from_secs(5)
    );
    assert_eq!(
        cadence::interval(Interval::seconds(3.), Some(Duration::from_secs(1))),
        Duration::from_secs(3)
    );
}

/// A live sample's time is the daemon's, so it lands in the bar its
/// stored history put it in.
#[test]
fn live_samples_carry_the_daemons_clock() {
    let (mut daemon, source) = answering(
        "proto=4\n",
        Some(&history(NOW, 1, &[("cpu", 10, &[&[10]])])),
        &[("cpu", 10)],
        &[],
        None,
        false,
        now(),
    );
    let mut source = source.unwrap();
    assert_eq!(source.time(), None, "nothing read yet");
    daemon.live(NOW + 7, &[10]).unwrap();
    source.sample(false).unwrap();
    assert_eq!(source.time(), Some((NOW + 7) * 1_000));
}

/// A misbehaving daemon reporting a huge `nb` with few real buckets cannot
/// spin the backfill worker.
#[test]
fn backfill_bounds_bucket_loop_against_huge_nb() {
    let mut frame = bedside_client::RFrame::from_result(&history(
        NOW,
        2,
        &[("cpu", 10, &[&[250], &[350]]), ("g0.u", 1, &[&[40], &[60]])],
    ));
    frame.nb = u32::MAX;
    let backfill = super::super::bedside::Backfill::read(&frame, &["g0.u".to_owned()]);
    let mut trend = Trend::default();
    backfill.fill(&mut trend);
    assert_eq!(trend.cpu.values().collect::<Vec<_>>(), [25., 35.]);
    assert_eq!(trend.gpu.values().collect::<Vec<_>>(), [40., 60.]);
}

/// Switching between direct reads and bedside resets the sparkline trend so
/// clock skew between this machine and a remote daemon cannot freeze bars;
/// reconnecting on the same clock keeps them.
#[test]
fn switching_clocks_resets_trend_while_same_clock_keeps_it() {
    let mut clocked = super::super::ClockedTrend::default();
    let sample = |cpu| Sample {
        cpu: Some(cpu),
        ..Sample::default()
    };
    assert!(!clocked.switch_clock(false));
    clocked.trend.record((NOW + 300) * 1_000, &sample(20.));
    assert_eq!(clocked.trend.cpu.values().collect::<Vec<_>>(), [20.]);
    // Switching to bedside (clock 5 minutes behind local) clears stale bars
    // instead of folding the daemon's samples into the future local slot.
    assert!(clocked.switch_clock(true));
    clocked.trend.record(NOW * 1_000, &sample(40.));
    clocked.trend.record((NOW + 2) * 1_000, &sample(60.));
    assert_eq!(clocked.trend.cpu.values().collect::<Vec<_>>(), [40., 60.]);
    // Reconnecting on bedside keeps existing bars.
    assert!(!clocked.switch_clock(true));
    clocked.trend.record((NOW + 4) * 1_000, &sample(80.));
    assert_eq!(
        clocked.trend.cpu.values().collect::<Vec<_>>(),
        [40., 60., 80.]
    );
}
