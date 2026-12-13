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
use bedside_client::{SortKey, proto, proto::QueryResult};
use std::{
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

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
            proto::req::LISTENING => daemon.frame(
                proto::resp::LISTENING,
                b"t=5\ncomplete=1\nunreadable=0\n\ntcp\t0.0.0.0\t5173\t42\t7\t501\tnode\tnode vite\n",
            ),
            proto::req::AGENTS => daemon.frame(
                proto::resp::AGENTS,
                br#"{"t":5,"live":[{"kind":"claude","state":"working","cpu":12.0,"title":"Fix the build","novel":1},{"kind":"codex","state":"idle","model":null}]}"#,
            ),
            proto::req::JOBS => daemon.frame(
                proto::resp::JOBS,
                br#"{"live":[{"lease":"L1","label":"cargo test","now":{"cpu":2.5,"mem":512}}],"done":[]}"#,
            ),
            proto::req::ALERTS => daemon.frame(
                proto::resp::ALERTS,
                b"t=5\nstate=active\trule=disk_full\tsubject=fs.root.free%\tsince=1\tmsg=disk low\n",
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
    link.note(
        &proto::events::parse(b"t=1\nev=job.ended\tlease=L1\tlabel=cargo test\tstart=1\tend=2\n")
            .unwrap()
            .events,
    );
    let asked = asker.ask(&link, &wants, at(1), SystemTime::now());
    assert_eq!(parts(&asked), [Part::Jobs]);
    // Without a listener event the sockets wait their minute; the parts
    // whose rows carry usage keep their time.
    let asked = asker.ask(&link, &wants, at(12), SystemTime::now());
    assert_eq!(
        parts(&asked),
        [Part::Processes, Part::Agents, Part::Jobs, Part::Alerts]
    );
    link.note(
        &proto::events::parse(b"t=1\nev=listener.opened\tproto=tcp\taddr=127.0.0.1\tport=8080\n")
            .unwrap()
            .events,
    );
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
    with.note(
        &proto::events::parse(b"t=1\nev=agent.waiting\tid=3\tkind=claude\tstate=idle\n")
            .unwrap()
            .events,
    );
    counter.refresh(&with, now + Duration::from_secs(21));
    assert_eq!((count(proto::req::AGENTS), count(proto::req::JOBS)), (2, 1));
    // A lost queue asks for every count.
    with.note(
        &proto::events::parse(b"t=1\nev=resync\tdropped=2000\n")
            .unwrap()
            .events,
    );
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
