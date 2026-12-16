//! A bedside host's empty half hours filled from its daemon's minute
//! averages.
use super::*;
use bedside_client::{
    RFrame,
    proto::{Agg, QueryResult},
};

/// Minute buckets over `minutes.len()` minutes from slot `first`: CPU and
/// memory used and total (MiB), one raw value each, or none.
fn minutes(first: u64, minutes: &[Option<(i64, i64, i64)>]) -> RFrame {
    let start = (first * SLOT_SECONDS) as i64;
    let end = start + 60 * minutes.len() as i64;
    let mut result = QueryResult::new(&["cpu", "mem.used", "mem.total"], start, end, 60, "1m");
    result.series[0].scale = 10;
    result.series[1].scale = 1;
    result.series[2].scale = 1;
    for (bucket, minute) in minutes.iter().enumerate() {
        let Some((cpu, used, total)) = minute else {
            continue;
        };
        for (series, value) in [(0, *cpu), (1, *used), (2, *total)] {
            let mut agg = Agg::default();
            agg.add_raw(value);
            result.series[series].aggs[bucket] = agg;
        }
    }
    RFrame::from_result(&result)
}

/// A half hour is the 95th percentile of its minutes: one busy minute in
/// thirty is a spike, two are not. Memory is the share of the total in
/// use; a half hour the daemon has nothing for is left out.
#[test]
fn a_half_hour_is_the_95th_percentile_of_its_minutes() {
    let quiet = Some((100, 4096, 16384));
    let busy = Some((900, 12288, 16384));
    let mut day = vec![quiet; 30];
    day[7] = busy;
    day.extend(vec![quiet; 28]);
    day.extend([busy, busy]);
    day.extend(vec![None; 30]);
    let peaks = crate::capacity::bedside::peaks(&minutes(NOW, &day));
    assert_eq!(
        peaks.into_iter().collect::<Vec<_>>(),
        [(NOW, (Some(10), Some(25))), (NOW + 1, (Some(90), Some(75))),]
    );
}

/// A filled slot never replaces a recorded one, reaches back before the
/// first, and stops at the open slot and at 90 days.
#[test]
fn filling_only_takes_empty_closed_slots() {
    let mut track = Track::default();
    track.record(NOW - 2, Some(50.), Some(50.));
    track.record(NOW, Some(10.), Some(20.));
    assert!(track.empty(NOW - 1) && !track.empty(NOW - 2) && !track.empty(NOW));
    assert!(track.fill(NOW - 1, Some(70), Some(80)));
    assert!(!track.fill(NOW - 2, Some(99), Some(99)), "recorded wins");
    assert!(
        !track.fill(NOW, Some(99), Some(99)),
        "the open slot is sampled"
    );
    assert!(track.fill(NOW - 5, Some(30), None), "before the first");
    assert!(
        !track.fill(NOW - KEEP - 1, Some(30), None),
        "older than kept"
    );
    assert!(!track.fill(NOW - 4, None, None));
    assert_eq!(track.at(NOW - 1), (Some(70), Some(80)));
    assert_eq!(track.at(NOW - 2), (Some(50), Some(50)));
    assert_eq!(track.at(NOW - 5), (Some(30), None));
    assert_eq!(track.at(NOW - 4), (None, None));
    assert!(track.valid());
    // Closing the open slot after a fill keeps both.
    track.record(NOW + 1, Some(1.), Some(1.));
    assert_eq!(track.at(NOW), (Some(10), Some(20)));
    assert_eq!(track.at(NOW - 1), (Some(70), Some(80)));
}

/// The store remembers how far each host's daemon was asked, and saves it.
#[test]
fn the_store_remembers_how_far_bedside_was_asked() {
    let mut store = Capacity::for_test([]);
    let peaks = std::collections::BTreeMap::from([(NOW - 3, (Some(40), Some(60)))]);
    store.fill("ssh:box", &peaks, NOW);
    let track = store.track("ssh:box").unwrap();
    assert_eq!(track.asked(), Some(NOW));
    assert_eq!(track.at(NOW - 3), (Some(40), Some(60)));
    assert!(store.dirty);
    let saved: Track = serde_json::from_str(&serde_json::to_string(track).unwrap()).unwrap();
    assert_eq!(saved.asked(), Some(NOW));
    // A track saved before there was any is read as never asked.
    let old: Track = serde_json::from_str(r#"{"start":0,"cpu":[],"memory":[]}"#).unwrap();
    assert_eq!(old.asked(), None);
}

/// A malformed history response with a far-future slot trims before padding
/// instead of allocating beyond `KEEP`.
#[test]
fn filling_a_far_future_slot_stays_bounded_by_keep() {
    let mut track = Track::default();
    assert!(track.fill(NOW, Some(20), Some(30)));
    let far = NOW + 10_000_000;
    assert!(track.fill(far, Some(50), Some(60)));
    assert_eq!(track.at(NOW), (None, None));
    assert_eq!(track.at(far), (Some(50), Some(60)));
    assert!(track.valid());
    // Partially overlapping shift beyond `KEEP` keeps the newest suffix.
    let next = far + KEEP + 5;
    assert!(track.fill(far + 10, Some(40), None));
    assert!(track.fill(next, Some(70), None));
    assert_eq!(track.at(far), (None, None));
    assert_eq!(track.at(far + 10), (Some(40), None));
    assert_eq!(track.at(next), (Some(70), None));
    assert!(track.valid());
}

/// Advancing a persisted track on restart closes its old open slot so the
/// offline gap up to `current` is seen as empty and can be backfilled.
#[test]
fn advancing_a_persisted_track_opens_the_offline_gap_for_backfill() {
    let mut store = Capacity::for_test([]);
    let before = UNIX_EPOCH + Duration::from_secs((NOW - 10) * SLOT_SECONDS);
    store.record("ssh:box", Some(25.), Some(40.), before);
    // Before advancing, slots after the persisted open slot are rejected.
    assert!(!store.track("ssh:box").unwrap().empty(NOW - 5));
    assert_eq!(store.advance_for_bedside("ssh:box", NOW), None);
    let track = store.track("ssh:box").unwrap();
    assert_eq!(track.at(NOW - 10), (Some(25), Some(40)));
    assert!(track.empty(NOW - 5));
    assert!(store.dirty);
    let peaks = std::collections::BTreeMap::from([(NOW - 5, (Some(65), Some(70)))]);
    store.fill("ssh:box", &peaks, NOW);
    assert_eq!(
        store.track("ssh:box").unwrap().at(NOW - 5),
        (Some(65), Some(70))
    );
}

/// A misbehaving daemon reporting a huge `nb` with few real buckets cannot
/// spin the capacity backfill thread.
#[test]
fn peaks_bounds_bucket_loop_against_huge_nb() {
    let mut frame = minutes(NOW, &[Some((400, 8192, 16384))]);
    frame.nb = u32::MAX;
    let result = crate::capacity::bedside::peaks(&frame);
    assert_eq!(result.get(&NOW), Some(&(Some(40), Some(50))));
}
