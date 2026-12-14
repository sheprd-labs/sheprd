//! The reader asks a host's daemon for what is due, on the sampler's
//! connection: every table a daemon serves, the span's history once per
//! span and series, and the processes again at once when their order
//! changes.
use super::*;
use crate::system_load::bedside::Link;
use crate::system_monitor::{
    feed::{Asker, Part, Update, Wants},
    span::Span,
};
use bedside_client::{
    SortKey, proto,
    proto::{
        QueryResult,
        events::{Event, EventKind},
        listening::{Listener, Listening, Proto},
    },
};
use std::{
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

/// `kind` as the daemon tells of it.
fn event(kind: EventKind) -> Event {
    Event::new(1_000, kind)
}

/// A link on a daemon that answers every request the reader sends, and
/// records which it was asked, with the payload of history queries.
fn serving() -> (Link, Arc<Mutex<Vec<u8>>>) {
    serving_events(false)
}

/// [`serving`], from a daemon that sends events when `events`.
fn serving_events(events: bool) -> (Link, Arc<Mutex<Vec<u8>>>) {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let _served = daemon.serve(move |kind, payload, daemon| {
        log.lock().unwrap().push(kind);
        match kind {
            proto::req::SUBSCRIBE => daemon.directory(&[("cpu", 10)]),
            proto::req::PROCS => {
                // The key asked for comes back as the sort.
                let sort = if payload.first() == Some(&1) { "mem" } else { "cpu" };
                let text = format!(
                    "sort={sort}\nkeys=cpu,mem\nprocs=2\nwindow=2\ninterval=2\n\n\
                     42\tme\t12.5\t1048576\t-\t-\t-\t-\t-\tnode\tnode vite\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\t-\n"
                );
                daemon.frame(proto::resp::PROCS, text.as_bytes())
            }
            proto::req::LISTENING => daemon.listening(
                &Listening::default().with_time(5).with_listeners(vec![
                    Listener::new(Proto::Tcp, [0, 0, 0, 0].into(), 5173)
                        .with_pid(42)
                        .with_ppid(7)
                        .with_uid(501)
                        .with_name("node")
                        .with_args("node vite"),
                ]),
            ),
            proto::req::QUERY => {
                let mut result = QueryResult::new(&["cpu"], 0, 120, 60, "raw");
                result.series[0].scale = 10;
                result.series[0].aggs[0].add_raw(125);
                daemon.history(&result)
            }
            _ => daemon.error(proto::err::UNKNOWN_REQUEST),
        }
    });
    let live = client.subscribe().unwrap();
    (
        Link::new(Info::parse(INFO.as_bytes()), live, events, None),
        asked,
    )
}

fn wants(span: Span, sort: SortKey, series: &Arc<[Arc<str>]>) -> Wants {
    Wants {
        active: true,
        span,
        sort,
        series: series.clone(),
    }
}

#[test]
fn the_reader_asks_for_every_table_and_the_spans_history_once() {
    let (link, asked) = serving();
    let series: Arc<[Arc<str>]> = vec![Arc::from("cpu")].into();
    let mut asker = Asker::default();
    let now = Instant::now();
    let updates = asker.ask(
        &link,
        &wants(Span::Hour, SortKey::Cpu, &series),
        now,
        SystemTime::now(),
    );
    let mut seen = Vec::new();
    for update in updates {
        match update {
            Update::History(span, columns) => {
                assert_eq!(span, Span::Hour);
                assert_eq!(columns.column("cpu").unwrap()[0], Some(12.5));
                seen.push(Part::History);
            }
            Update::Processes(processes) => {
                assert_eq!(processes.processes[0].pid, 42);
                seen.push(Part::Processes);
            }
            Update::Listening(listening) => {
                assert_eq!(listening.listeners[0].port, 5173);
                seen.push(Part::Listening);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(seen, [Part::History, Part::Processes, Part::Listening]);
    // A second later only what is due: nothing yet, the history read.
    let again = asker.ask(
        &link,
        &wants(Span::Hour, SortKey::Cpu, &series),
        now + Duration::from_secs(1),
        SystemTime::now(),
    );
    assert!(again.is_empty(), "{again:?}");
    // A new order asks for the processes at once.
    let sorted = asker.ask(
        &link,
        &wants(Span::Hour, SortKey::Mem, &series),
        now + Duration::from_secs(1),
        SystemTime::now(),
    );
    let [Update::Processes(processes)] = sorted.as_slice() else {
        panic!("{sorted:?}");
    };
    assert_eq!(processes.sort, SortKey::Mem);
    // Another span is read once, then kept.
    let day = asker.ask(
        &link,
        &wants(Span::Day, SortKey::Mem, &series),
        now + Duration::from_secs(1),
        SystemTime::now(),
    );
    assert!(
        matches!(day.as_slice(), [Update::History(Span::Day, _)]),
        "{day:?}"
    );
    let queries = asked
        .lock()
        .unwrap()
        .iter()
        .filter(|kind| **kind == proto::req::QUERY)
        .count();
    assert_eq!(queries, 2);
}

#[test]
fn without_series_no_history_is_asked_for() {
    let (link, asked) = serving();
    let mut asker = Asker::default();
    let none: Arc<[Arc<str>]> = Vec::new().into();
    asker.ask(
        &link,
        &wants(Span::Week, SortKey::Cpu, &none),
        Instant::now(),
        SystemTime::now(),
    );
    assert!(!asked.lock().unwrap().contains(&proto::req::QUERY));
}

/// The parts one call asked for.
fn parts(updates: &[Update]) -> Vec<Part> {
    updates
        .iter()
        .map(|update| match update {
            Update::History(..) => Part::History,
            Update::Processes(_) => Part::Processes,
            Update::Listening(_) => Part::Listening,
            Update::Sensors(_) => Part::Sensors,
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn an_event_asks_for_its_part_at_once_and_listeners_wait_for_one() {
    let (link, _asked) = serving_events(true);
    let none: Arc<[Arc<str>]> = Vec::new().into();
    let wants = wants(Span::Hour, SortKey::Cpu, &none);
    let mut asker = Asker::default();
    let now = Instant::now();
    assert_eq!(
        parts(&asker.ask(&link, &wants, now, SystemTime::now())),
        [Part::Processes, Part::Listening]
    );
    let at = |seconds| now + Duration::from_secs(seconds);
    // An unknown event does not re-ask listeners.
    link.note(&[event(EventKind::Unknown("disk.full".into()))]);
    let asked = asker.ask(&link, &wants, at(1), SystemTime::now());
    assert!(asked.is_empty(), "{asked:?}");
    // Without a listener event the sockets wait their minute; processes
    // keep their timer.
    let asked = asker.ask(&link, &wants, at(12), SystemTime::now());
    assert_eq!(parts(&asked), [Part::Processes]);
    link.note(&[event(EventKind::ListenerOpened(Listener::new(
        Proto::Tcp,
        [127, 0, 0, 1].into(),
        8080,
    )))]);
    let asked = asker.ask(&link, &wants, at(13), SystemTime::now());
    assert_eq!(parts(&asked), [Part::Listening]);
    // A minute after they were last asked for, the sockets are due.
    assert!(parts(&asker.ask(&link, &wants, at(74), SystemTime::now())).contains(&Part::Listening));
    // A lost queue asks for listeners at once.
    link.note(&[event(EventKind::Resync { dropped: 2000 })]);
    let asked = asker.ask(&link, &wants, at(75), SystemTime::now());
    assert_eq!(parts(&asked), [Part::Listening]);
}

#[test]
fn failed_history_is_not_cached_as_successful_and_retries_with_backoff() {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let fail_queries = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let fail = fail_queries.clone();
    let queries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = queries.clone();
    let _served = daemon.serve(move |kind, _, daemon| match kind {
        proto::req::SUBSCRIBE => daemon.directory(&[("cpu", 10)]),
        proto::req::QUERY => {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if fail.load(std::sync::atomic::Ordering::SeqCst) {
                daemon.error(proto::err::UNKNOWN_REQUEST)
            } else {
                let mut result = QueryResult::new(&["cpu"], 0, 120, 60, "raw");
                result.series[0].scale = 10;
                result.series[0].aggs[0].add_raw(250);
                daemon.history(&result)
            }
        }
        proto::req::PROCS => daemon.frame(proto::resp::PROCS, b"sort=cpu\nkeys=cpu\n\n"),
        proto::req::LISTENING => daemon.listening(&Listening::default()),
        _ => daemon.error(proto::err::UNKNOWN_REQUEST),
    });
    let live = client.subscribe().unwrap();
    let link = Link::new(Info::parse(INFO.as_bytes()), live, false, None);
    let series: Arc<[Arc<str>]> = vec![Arc::from("cpu")].into();
    let mut asker = Asker::default();
    let now = Instant::now();
    // First Live history query fails.
    let first = asker.ask(
        &link,
        &wants(Span::Live, SortKey::Cpu, &series),
        now,
        SystemTime::now(),
    );
    assert!(
        first
            .iter()
            .any(|u| matches!(u, Update::Failed(Part::History, _)))
    );
    // Within backoff (4s), Live is not retried yet.
    let too_soon = asker.ask(
        &link,
        &wants(Span::Live, SortKey::Cpu, &series),
        now + Duration::from_secs(4),
        SystemTime::now(),
    );
    assert!(
        !too_soon
            .iter()
            .any(|u| matches!(u, Update::History(..) | Update::Failed(Part::History, _)))
    );
    // After 5s backoff, Live retries and succeeds once the daemon answers.
    fail_queries.store(false, std::sync::atomic::Ordering::SeqCst);
    let retried = asker.ask(
        &link,
        &wants(Span::Live, SortKey::Cpu, &series),
        now + Duration::from_secs(5),
        SystemTime::now(),
    );
    assert!(
        retried
            .iter()
            .any(|u| matches!(u, Update::History(Span::Live, _)))
    );
    // Once succeeded, Live is cached and not queried again.
    let cached = asker.ask(
        &link,
        &wants(Span::Live, SortKey::Cpu, &series),
        now + Duration::from_secs(120),
        SystemTime::now(),
    );
    assert!(
        !cached
            .iter()
            .any(|u| matches!(u, Update::History(..) | Update::Failed(Part::History, _)))
    );
    assert_eq!(queries.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[test]
fn ask_while_stops_issuing_table_requests_when_page_becomes_inactive() {
    let (link, asked) = serving();
    let series: Arc<[Arc<str>]> = vec![Arc::from("cpu")].into();
    let mut asker = Asker::default();
    let checks = std::cell::Cell::new(0usize);
    // Active for the first request (history), inactive before any table request runs.
    let updates = asker.ask_while(
        &link,
        &wants(Span::Hour, SortKey::Cpu, &series),
        Instant::now(),
        SystemTime::now(),
        || {
            let n = checks.get();
            checks.set(n + 1);
            n == 0
        },
    );
    assert_eq!(parts(&updates), [Part::History]);
    let sent = asked.lock().unwrap();
    assert!(!sent.contains(&proto::req::PROCS));
    assert!(!sent.contains(&proto::req::LISTENING));
}
