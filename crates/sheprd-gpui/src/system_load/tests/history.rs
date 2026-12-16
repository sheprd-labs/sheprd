//! Sparkline history kept in time: a bar per two seconds, whatever the
//! sampling interval, and how often hosts are sampled and drawn.
use super::super::{
    Error, Taken, cadence,
    history::{BAR, HISTORY, History, Trend},
    wait_after,
};
use super::Sample;
use crate::config::system_load::Interval;
use std::time::Duration;

fn cpu(value: f32) -> Sample {
    Sample {
        cpu: Some(value),
        ..Sample::default()
    }
}

/// At one sample a second each bar averages two, so the graph still spans
/// [`HISTORY`] × [`BAR`] = 32 seconds rather than 16.
#[test]
fn a_bar_covers_two_seconds_at_any_cadence() {
    let mut every_second = History::default();
    for second in 0..64 {
        every_second.record(
            second * 1_000,
            Some(if second % 2 == 0 { 10. } else { 30. }),
        );
    }
    let bars: Vec<f32> = every_second.values().collect();
    assert_eq!(bars.len(), HISTORY);
    assert!(bars.iter().all(|bar| *bar == 20.), "{bars:?}");
    assert_eq!(BAR * HISTORY as u32, Duration::from_secs(32));
    let mut every_two = History::default();
    for step in 0..20 {
        // A little late each time, as a worker's sleep is.
        every_two.record(step * 2_013, Some(step as f32));
    }
    assert_eq!(every_two.values().len(), HISTORY);
    assert_eq!(every_two.values().last(), Some(19.));
}

/// A clock that steps back joins the newest bar rather than reordering
/// the graph; a sample with no value draws nothing.
#[test]
fn a_clock_that_goes_back_joins_the_newest_bar() {
    let mut history = History::default();
    history.record(10_000, Some(10.));
    history.record(4_000, Some(30.));
    history.record(12_000, None);
    history.record(12_000, Some(f32::NAN));
    assert_eq!(history.values().collect::<Vec<_>>(), [20.]);
}

/// Stored history fills empty slots, never one already drawn, and keeps
/// only the newest bars, in order.
#[test]
#[cfg(feature = "bedside")]
fn backfill_keeps_drawn_bars_and_the_newest_slots() {
    let mut history = History::default();
    history.record(40_000, Some(50.)); // slot 20
    history.backfill((0..30).map(|slot| (slot, 1., 2)));
    let bars: Vec<f32> = history.values().collect();
    assert_eq!(bars.len(), HISTORY);
    assert_eq!(history.newest(), Some(29));
    assert_eq!(bars[20 - (30 - HISTORY)], 50.);
    // Empty and broken buckets are skipped.
    let mut empty = History::default();
    empty.backfill([(1, 5., 0), (2, f64::NAN, 3)]);
    assert_eq!(empty.values().len(), 0);
}

/// A card that stops answering takes its graph with it.
#[test]
fn a_trend_drops_the_gpu_graph_with_the_card() {
    let mut trend = Trend::default();
    let mut sample = cpu(10.);
    sample.gpu = super::super::Gpu::combine([super::super::gpu::Card {
        busy: Some(70.),
        memory: None,
    }]);
    trend.record(0, &sample);
    assert_eq!(trend.gpu.values().collect::<Vec<_>>(), [70.]);
    trend.record(2_000, &cpu(10.));
    assert_eq!(trend.gpu.values().len(), 0);
    assert_eq!(trend.cpu.values().len(), 2);
}

/// "bedside" follows a bedside daemon and leaves other hosts at two
/// seconds; a number applies to all, within a second and a minute.
#[test]
fn the_interval_follows_the_setting_and_the_daemon() {
    let second = Duration::from_secs(1);
    assert_eq!(cadence::interval(Interval::Bedside, None), cadence::DEFAULT);
    assert_eq!(cadence::interval(Interval::Bedside, Some(second)), second);
    assert_eq!(
        cadence::interval(Interval::Bedside, Some(Duration::from_millis(100))),
        second,
        "a fast daemon is read once a second"
    );
    assert_eq!(
        cadence::interval(Interval::Bedside, Some(Duration::from_secs(3600))),
        Duration::from_secs(60)
    );
    let five = Interval::seconds(5.);
    assert_eq!(cadence::interval(five, None), Duration::from_secs(5));
    assert_eq!(
        cadence::interval(five, Some(second)),
        Duration::from_secs(5)
    );
}

/// Newer samples redraw as often as the most often sampled host, never
/// more than once a second.
#[test]
fn redraws_follow_the_fastest_host() {
    let second = Duration::from_secs(1);
    assert_eq!(cadence::redraw([]), cadence::DEFAULT);
    assert_eq!(cadence::redraw([second * 2, second]), second);
    assert_eq!(cadence::redraw([Duration::ZERO]), second);
}

/// A failing or slow host is tried again after [`super::super::RETRY`],
/// not at its sampling interval, so it is not dialled on every tick.
#[test]
fn a_failing_host_backs_off() {
    let taken = Taken {
        interval: Some(Duration::from_secs(1)),
        ..Taken::default()
    };
    assert_eq!(wait_after(&Ok(taken)), Duration::from_secs(1));
    assert_eq!(wait_after(&Ok(Taken::default())), cadence::DEFAULT);
    let failed = Error::Remote(Box::new(sheprd_usage::Error::Unreachable.into()));
    assert_eq!(wait_after(&Err(failed.into())), super::super::RETRY);
    assert!(super::super::RETRY >= Duration::from_secs(30));
}
