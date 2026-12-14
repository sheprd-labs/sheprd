//! A daemon's events: the sampler subscribes to them when the daemon's
//! info says it sends them, counts each kind for the features that would
//! otherwise ask on a timer, and reads a daemon without them as before.
use super::super::bedside::{Bedside, Changed};
use bedside_client::{
    proto::{
        self,
        events::EventKind,
        listening::{Listener, Proto},
    },
    testing::FakeDaemon,
};
use std::time::SystemTime;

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

#[test]
fn each_event_moves_its_kinds_count() {
    let (served, mut source) = sending(
        "caps=changes,events\n",
        vec![
            vec![EventKind::Unknown("disk.full".into()), listener_opened()],
            vec![listener_opened()],
        ],
    );
    assert!(source.link().has_events());
    assert_eq!(source.link().changes(Changed::Listening), 0);
    // The newest sample is read, and the events of both frames before it.
    source.sample(false).unwrap();
    assert_eq!(source.link().changes(Changed::Listening), 2);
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
    assert_eq!(source.link().changes(Changed::Listening), 1);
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

/// Listener events pushed while the load sampler is sleeping are drained
/// independently via `Link::drain_events` without waiting for a live sample.
#[test]
fn drain_events_counts_listeners_without_load_sampling() {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let served = daemon.serve(|kind, body, daemon| match kind {
        proto::req::INFO => daemon.info("proto=4\nos=linux\ninterval=60\ncaps=events\n"),
        proto::req::SUBSCRIBE if body == [proto::SUBSCRIBE_EVENTS] => {
            daemon.directory(&[("cpu", 10)])?;
            daemon.events(1_000_000, &[listener_opened()])
        }
        _ => daemon.error(proto::err::UNKNOWN_REQUEST),
    });
    let source = Bedside::start(client, None, None, false, SystemTime::now()).unwrap();
    assert!(source.link().has_events());
    assert_eq!(source.link().changes(Changed::Listening), 0);
    // Allow the fake daemon thread to write the event frame before draining.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while source.link().changes(Changed::Listening) == 0 && std::time::Instant::now() < deadline {
        source.link().drain_events();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(source.link().changes(Changed::Listening), 1);
    drop(source);
    served.join().unwrap().unwrap();
}
