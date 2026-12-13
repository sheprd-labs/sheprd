//! The reader asks a host's daemon for what is due, on the sampler's
//! connection: every table a daemon serves, the span's history once per
//! span and series, and the processes again at once when their order
//! changes.
use super::*;
use crate::system_load::bedside::{Counter, Link, records::AgentState};
use crate::system_monitor::{
    feed::{Asker, Part, Update, Wants},
    span::Span,
};
use bedside_client::{
    SortKey, proto,
    proto::{
        QueryResult,
        alerts::{Alert, Alerts, State},
        events::{AgentSession, AgentState as Live, Event, EventKind, Job},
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
            proto::req::AGENTS => daemon.frame(
                proto::resp::AGENTS,
                br#"{"t":5,"live":[{"kind":"claude","state":"working","cpu":12.0,"title":"Fix the build","novel":1},{"kind":"codex","state":"idle","model":null}]}"#,
            ),
            proto::req::JOBS => daemon.frame(
                proto::resp::JOBS,
                br#"{"live":[{"lease":"L1","label":"cargo test","now":{"cpu":2.5,"mem":512}}],"done":[]}"#,
            ),
            proto::req::ALERTS => daemon.alerts(&Alerts::default().with_t(5).with_list(vec![
                Alert::default()
                    .with_state(State::Active)
                    .with_rule("disk_full")
                    .with_subject("fs.root.free%")
                    .with_since(1)
                    .with_msg("disk low"),
            ])),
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
            Update::Agents(agents) => {
                assert_eq!(agents.len(), 2);
                assert_eq!(agents[0].state, AgentState::Working);
                assert_eq!(agents[0].title.as_deref(), Some("Fix the build"));
                assert_eq!(agents[1].state, AgentState::Idle);
                seen.push(Part::Agents);
            }
            Update::Jobs(jobs) => {
                assert_eq!(jobs[0].name(), "cargo test");
                assert_eq!(jobs[0].now.cpu, Some(2.5));
                seen.push(Part::Jobs);
            }
            Update::Alerts(alerts) => {
                assert_eq!(alerts.active().count(), 1);
                seen.push(Part::Alerts);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        seen,
        [
            Part::History,
            Part::Processes,
            Part::Listening,
            Part::Agents,
            Part::Jobs,
            Part::Alerts
        ]
    );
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

#[test]
fn the_tooltip_counts_working_and_waiting_agents_jobs_and_alerts() {
    let (link, _asked) = serving();
    let counts = Counts::ask(&link);
    assert_eq!(
        counts,
        Counts {
            agents_working: Some(1),
            agents_waiting: Some(1),
            jobs: Some(1),
            alerts: Some(1),
        }
    );
}

#[test]
fn a_daemon_serving_nothing_more_is_not_asked() {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let _served = daemon.serve(move |kind, _, daemon| {
        log.lock().unwrap().push(kind);
        daemon.directory(&[("cpu", 10)])
    });
    let live = client.subscribe().unwrap();
    let link = Link::new(Info::parse(b"proto=3\n"), live, false, None);
    assert_eq!(Counts::ask(&link), Counts::default());
    assert_eq!(*asked.lock().unwrap(), [proto::req::SUBSCRIBE]);
}

/// The parts one call asked for.
fn parts(updates: &[Update]) -> Vec<Part> {
    updates
        .iter()
        .map(|update| match update {
            Update::History(..) => Part::History,
            Update::Processes(_) => Part::Processes,
            Update::Listening(_) => Part::Listening,
            Update::Agents(_) => Part::Agents,
            Update::Jobs(_) => Part::Jobs,
            Update::Alerts(_) => Part::Alerts,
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
        parts(&asker.ask(&link, &wants, now, SystemTime::now())).len(),
        5
    );
    let at = |seconds| now + Duration::from_secs(seconds);
    // A job ending asks for the jobs a second later, not at their time.
    link.note(&[event(EventKind::JobEnded(
        Job::default()
            .with_lease("L1")
            .with_label("cargo test")
            .with_start(1)
            .with_end(2),
    ))]);
    let asked = asker.ask(&link, &wants, at(1), SystemTime::now());
    assert_eq!(parts(&asked), [Part::Jobs]);
    // Without a listener event the sockets wait their minute; the parts
    // whose rows carry usage keep their time.
    let asked = asker.ask(&link, &wants, at(12), SystemTime::now());
    assert_eq!(
        parts(&asked),
        [Part::Processes, Part::Agents, Part::Jobs, Part::Alerts]
    );
    link.note(&[event(EventKind::ListenerOpened(Listener::new(
        Proto::Tcp,
        [127, 0, 0, 1].into(),
        8080,
    )))]);
    let asked = asker.ask(&link, &wants, at(13), SystemTime::now());
    assert_eq!(parts(&asked), [Part::Listening]);
    // A minute after they were last asked for, the sockets are due.
    assert!(parts(&asker.ask(&link, &wants, at(74), SystemTime::now())).contains(&Part::Listening));
}

#[test]
fn the_tooltip_counts_again_on_their_kinds_events() {
    let (with, asked) = serving_events(true);
    let count = |kind| {
        asked
            .lock()
            .unwrap()
            .iter()
            .filter(|asked| **asked == kind)
            .count()
    };
    let mut counter = Counter::default();
    let now = Instant::now();
    counter.refresh(&with, now);
    assert_eq!(counter.counts.jobs, Some(1));
    assert_eq!((count(proto::req::AGENTS), count(proto::req::JOBS)), (1, 1));
    // Past the timer of a daemon without events: nothing changed.
    counter.refresh(&with, now + Duration::from_secs(20));
    assert_eq!((count(proto::req::AGENTS), count(proto::req::JOBS)), (1, 1));
    with.note(&[event(EventKind::AgentWaiting(
        AgentSession::default()
            .with_id(3)
            .with_kind("claude")
            .with_state(Live::Idle),
    ))]);
    counter.refresh(&with, now + Duration::from_secs(21));
    assert_eq!((count(proto::req::AGENTS), count(proto::req::JOBS)), (2, 1));
    // A lost queue asks for every count.
    with.note(&[event(EventKind::Resync { dropped: 2000 })]);
    counter.refresh(&with, now + Duration::from_secs(22));
    assert_eq!(
        (
            count(proto::req::AGENTS),
            count(proto::req::JOBS),
            count(proto::req::ALERTS)
        ),
        (3, 2, 2)
    );
    // Without events, on the timer.
    let (without, asked) = serving();
    let mut counter = Counter::default();
    counter.refresh(&without, now);
    counter.refresh(&without, now + Duration::from_secs(20));
    let jobs = asked
        .lock()
        .unwrap()
        .iter()
        .filter(|asked| **asked == proto::req::JOBS)
        .count();
    assert_eq!(jobs, 2);
}
