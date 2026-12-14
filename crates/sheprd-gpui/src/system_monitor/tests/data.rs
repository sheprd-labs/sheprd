//! A page's data: live samples shaped into graphs, a stored span's
//! history, the energy a span used, and the reader's answers.
use super::*;
use crate::system_monitor::{
    catalog::{Kind, Title},
    columns::Columns,
    data::Data,
    feed::{Part, Update},
    span::{LIVE_POINTS, Span},
};
use bedside_client::{RFrame, proto::QueryResult};

/// A stored span's answer: `cpu` and `p.sys` at `values`, a bucket each.
fn frame(cpu: &[i64], watts: &[i64]) -> Columns {
    let mut result = QueryResult::new(&["cpu", "p.sys"], 0, 3_600 * cpu.len() as i64, 3_600, "1m");
    for (series, values) in result.series.iter_mut().zip([cpu, watts]) {
        series.scale = 1;
        for (agg, value) in series.aggs.iter_mut().zip(values) {
            agg.add_raw(*value);
        }
    }
    Columns::from_frame(&RFrame::from_result(&result))
}

#[test]
fn live_samples_grow_the_graphs_and_keep_the_newest() {
    let mut data = Data::default();
    let first = glance(2_000, 10.);
    assert!(data.observe(&first));
    assert!(!data.observe(&first), "the same glance changes nothing");
    assert!(data.observe(&later(&first, 2_001, 30.)));
    data.shape(Span::Live);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(cpu.title, Title::Cpu);
    assert_eq!(&*cpu.lines[0].values, &[Some(10.), Some(30.)]);
    assert_eq!(cpu.lines[0].latest, Some(30.));
    assert_eq!(cpu.lines[0].mean, Some(20.));
    // Memory is drawn as a share of the total.
    let memory = &data.charts.section(Kind::Memory).unwrap().charts[0];
    assert_eq!(memory.lines[0].latest, Some(50.));
    assert_eq!(memory.ceiling, 100.);
    // An older sample is not a newer point.
    assert!(data.observe(&later(&first, 1_999, 99.)));
    data.shape(Span::Live);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(cpu.lines[0].values.len(), 2);
}

#[test]
fn the_live_graphs_keep_five_minutes() {
    let (client, mut daemon) = FakeDaemon::pair().unwrap();
    daemon.directory(&[("cpu", 10)]).unwrap();
    let extra = 50;
    // From a thread of its own: the samples outgrow a socket's buffer.
    let sender = std::thread::spawn(move || {
        for second in 0..(LIVE_POINTS + extra) as i64 {
            daemon.sample(5_000 + second, &[Some(1.)]).unwrap();
        }
        daemon
    });
    let mut live = client.subscribe().unwrap();
    let series: Vec<Arc<str>> = vec!["cpu".into()];
    let mut columns = Columns::default();
    for _ in 0..LIVE_POINTS + extra {
        let sample = live.next().unwrap().to_owned();
        assert!(columns.push(&sample, &series));
        assert!(!columns.push(&sample, &series), "a sample is one point");
    }
    assert_eq!(columns.len(), LIVE_POINTS);
    assert_eq!(columns.oldest(), Some(5_000 + extra as i64));
    assert_eq!(columns.column("cpu").unwrap().len(), LIVE_POINTS);
    drop(sender.join().unwrap());
}

#[test]
fn a_stored_span_shapes_from_its_history_and_says_its_energy() {
    let mut data = Data::default();
    data.observe(&glance(2_000, 10.));
    assert!(!data.has(Span::Day));
    assert!(data.apply(Update::History(
        Span::Day,
        frame(&[10, 50, 30], &[100, 200, 300])
    )));
    assert!(data.has(Span::Day));
    data.shape(Span::Day);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(&*cpu.lines[0].values, &[Some(10.), Some(50.), Some(30.)]);
    // A series the answer lacks draws nothing, rather than failing.
    assert_eq!(cpu.lines[1].latest, None);
    // 200 W on average over the two hours from the first bucket to the last.
    let energy = data.charts.energy(data.catalog().unwrap()).unwrap();
    assert!((energy - 400.).abs() < 0.01, "{energy}");
    // Going live again shows the live points.
    data.shape(Span::Live);
    let cpu = &data.charts.section(Kind::Cpu).unwrap().charts[0];
    assert_eq!(&*cpu.lines[0].values, &[Some(10.)]);
}

#[test]
fn a_failed_answer_shows_until_the_next_one_comes() {
    let mut data = Data::default();
    let error = crate::system_load::Error::Bedside(bedside_client::ConnError::Closed).into();
    assert!(data.apply(Update::Failed(Part::Processes, error)));
    assert!(data.errors.contains_key(&Part::Processes));
    assert!(data.apply(Update::Listening(Default::default())));
    assert!(
        data.errors.contains_key(&Part::Processes),
        "only its own answer clears it"
    );
    assert!(data.apply(Update::Unlinked));
    assert!(
        !data.apply(Update::Unlinked),
        "still unlinked changes nothing"
    );
    assert!(data.unlinked);
    assert!(data.apply(Update::Sensors(Arc::from([]))));
    assert!(!data.unlinked);
}
