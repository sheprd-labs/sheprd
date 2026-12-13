//! A daemon's events: the sampler subscribes to them, counts each kind for
//! the features that would otherwise ask on a timer, and reads a daemon
//! from before events without them.
use super::super::{
    Error,
    bedside::{Bedside, Changed},
};
use bedside_client::{proto, testing::FakeDaemon};
use std::time::SystemTime;

const JOB_ENDED: &str = "ev=job.ended\tlease=L1\tlabel=cargo test\tunit=\tstart=1\tend=2";
const LISTENER_OPENED: &str =
    "ev=listener.opened\tproto=tcp\taddr=127.0.0.1\tport=8080\tpid=5\tppid=1\tuid=501\tname=node";

/// A daemon that sends events: each of `frames` as an `H` frame, and a
/// sample after it (so the events have come once the sample has).
fn sending(
    frames: Vec<String>,
) -> (
    std::thread::JoinHandle<std::io::Result<FakeDaemon>>,
    Bedside,
) {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let served = daemon.serve(move |kind, body, daemon| match kind {
        proto::req::INFO => daemon.info("proto=4\nos=linux\ninterval=1\n"),
        proto::req::SUBSCRIBE => {
            assert_eq!(
                body,
                [proto::SUBSCRIBE_EVENTS],
                "the subscribe asks for events"
            );
            daemon.directory(&[("cpu", 10)])?;
            for (t, frame) in (1_000..).zip(&frames) {
                daemon.frame(proto::resp::EVENTS, frame.as_bytes())?;
                daemon.live(t, &[100])?;
            }
            Ok(())
        }
        _ => daemon.error(proto::err::UNKNOWN_REQUEST),
    });
    let source = Bedside::start(client, None, None, false, SystemTime::now(), true).unwrap();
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
    let (served, mut source) = sending(vec![
        format!("t=1000000\n{JOB_ENDED}\n{LISTENER_OPENED}\n"),
        format!("t=1001000\n{LISTENER_OPENED}\nev=some.later\tx=1\n"),
    ]);
    assert!(source.link().has_events());
    assert_eq!(counts(&source), [0; 4]);
    // The newest sample is read, and the events of both frames before it.
    source.sample(false).unwrap();
    // An event name bedside-client does not know is skipped.
    assert_eq!(counts(&source), [0, 1, 2, 0]);
    drop(source);
    served.join().unwrap().unwrap();
}

#[test]
fn a_lost_queue_makes_every_answer_stale() {
    let (served, mut source) = sending(vec!["t=1000000\nev=resync\tdropped=1500\n".into()]);
    source.sample(false).unwrap();
    assert_eq!(counts(&source), [1; 4]);
    drop(source);
    served.join().unwrap().unwrap();
}

#[test]
fn a_daemon_from_before_events_is_read_without_them() {
    let start = |events| {
        let (client, daemon) = FakeDaemon::pair().unwrap();
        let served = daemon.serve(|kind, body, daemon| match kind {
            proto::req::INFO => daemon.info("proto=4\nos=linux\ninterval=1\n"),
            // As protocol 4 began: the flag is a payload it does not take.
            proto::req::SUBSCRIBE if body.is_empty() => daemon.directory(&[("cpu", 10)]),
            _ => daemon.error(proto::err::CORRUPT),
        });
        let source = Bedside::start(client, None, None, false, SystemTime::now(), events);
        (served, source)
    };
    let (served, refused) = start(true);
    assert!(matches!(
        refused,
        Err(crate::Error::SystemLoad(Error::BedsideNoEvents))
    ));
    served.join().unwrap().unwrap();
    let (served, source) = start(false);
    let source = source.unwrap();
    assert!(!source.link().has_events());
    drop(source);
    served.join().unwrap().unwrap();
}
