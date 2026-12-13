//! A daemon's events: the sampler subscribes to them when the daemon's
//! info says it sends them, counts each kind for the features that would
//! otherwise ask on a timer, and reads a daemon without them as before.
use super::super::bedside::{Bedside, Changed};
use bedside_client::{
    proto::{
        self,
        events::{EventKind, Job},
        listening::{Listener, Proto},
    },
    testing::FakeDaemon,
};
use std::time::SystemTime;

fn job_ended() -> EventKind {
    EventKind::JobEnded(
        Job::default()
            .with_lease("L1")
            .with_label("cargo test")
            .with_start(1)
            .with_end(2),
    )
}

fn listener_opened() -> EventKind {
    EventKind::ListenerOpened(
        Listener::new(Proto::Tcp, [127, 0, 0, 1].into(), 8080)
            .with_pid(5)
            .with_ppid(1)
            .with_uid(501)
            .with_name("node"),
    )
}

/// A daemon whose info says `caps`, that answers a subscribe with events
/// only when asked for them: each of `frames` as an `H` frame, and a sample
/// after it (so the events have come once the sample has).
fn sending(
    caps: &'static str,
    frames: Vec<Vec<EventKind>>,
) -> (
    std::thread::JoinHandle<std::io::Result<FakeDaemon>>,
    Bedside,
) {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let served = daemon.serve(move |kind, body, daemon| match kind {
        proto::req::INFO => daemon.info(&format!("proto=4\nos=linux\ninterval=1\n{caps}")),
        proto::req::SUBSCRIBE => {
            daemon.directory(&[("cpu", 10)])?;
            if body == [proto::SUBSCRIBE_EVENTS] {
                for (t, frame) in (1_000..).zip(&frames) {
                    daemon.events(t * 1_000, frame)?;
                    daemon.live(t, &[100])?;
                }
            } else {
                assert!(body.is_empty(), "{body:?}");
                daemon.live(1_000, &[100])?;
            }
            Ok(())
        }
        _ => daemon.error(proto::err::UNKNOWN_REQUEST),
    });
    let source = Bedside::start(client, None, None, false, SystemTime::now()).unwrap();
    (served, source)
}

fn counts(source: &Bedside) -> [u64; 4] {
    let link = source.link();
    [
        link.changes(Changed::Agents),
        link.changes(Changed::Jobs),
        link.changes(Changed::Listening),
        link.changes(Changed::Alerts),
    ]
}

#[test]
fn each_event_moves_its_kinds_count() {
    let (served, mut source) = sending(
        "caps=changes,events\n",
        vec![
            vec![job_ended(), listener_opened()],
            vec![listener_opened()],
        ],
    );
    assert!(source.link().has_events());
    assert_eq!(counts(&source), [0; 4]);
    // The newest sample is read, and the events of both frames before it.
    source.sample(false).unwrap();
    assert_eq!(counts(&source), [0, 1, 2, 0]);
    drop(source);
    served.join().unwrap().unwrap();
}

#[test]
fn a_lost_queue_makes_every_answer_stale() {
    let (served, mut source) = sending(
        "caps=events\n",
        vec![vec![EventKind::Resync { dropped: 1500 }]],
    );
    source.sample(false).unwrap();
    assert_eq!(counts(&source), [1; 4]);
    drop(source);
    served.join().unwrap().unwrap();
}

#[test]
fn a_daemon_that_does_not_say_it_sends_events_is_read_without_them() {
    let (served, mut source) = sending("", Vec::new());
    assert!(!source.link().has_events());
    assert_eq!(source.sample(false).unwrap().cpu, Some(10.));
    drop(source);
    served.join().unwrap().unwrap();
}

/// A daemon that names events but refuses them gives the connection
/// back, which is then read without them: no second connection.
#[test]
fn a_daemon_refusing_events_is_read_without_them_on_the_same_connection() {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let served = daemon.serve(|kind, body, daemon| match kind {
        proto::req::INFO => daemon.info("proto=4\nos=linux\ninterval=1\ncaps=events\n"),
        proto::req::SUBSCRIBE if body.is_empty() => {
            daemon.directory(&[("cpu", 10)])?;
            daemon.live(1_000, &[100])
        }
        _ => daemon.error(proto::err::CORRUPT),
    });
    let mut source = Bedside::start(client, None, None, false, SystemTime::now()).unwrap();
    assert!(!source.link().has_events());
    assert_eq!(source.sample(false).unwrap().cpu, Some(10.));
    drop(source);
    served.join().unwrap().unwrap();
}
