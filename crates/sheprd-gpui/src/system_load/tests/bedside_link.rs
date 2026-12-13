//! A host's bedside connection shared with other features: they find it by
//! host while the sampler holds it, their requests answer between its
//! samples, and it goes with the sampler.
use super::super::bedside::{self, Bedside};
use crate::usage::Host;
use bedside_client::{
    proto::{
        self,
        listening::{Listener, Listening, Proto},
    },
    testing::FakeDaemon,
};
use std::time::{Duration, Instant, SystemTime};

/// A sampler on a daemon that answers info, refuses history, sends a
/// sample on subscribing and another after each listening request, and
/// lists one listener.
fn serving() -> (
    std::thread::JoinHandle<std::io::Result<FakeDaemon>>,
    Bedside,
) {
    let (client, daemon) = FakeDaemon::pair().unwrap();
    let mut time = 1_000;
    let served = daemon.serve(move |kind, body, daemon| match kind {
        proto::req::INFO => daemon.info("proto=4\nos=linux\ninterval=1\n"),
        proto::req::SUBSCRIBE => {
            daemon.directory(&[("cpu", 10)])?;
            daemon.live(time, &[100])
        }
        proto::req::LISTENING => {
            // Protocol 4's fixed `t`: a u16 count of environment variable
            // names, none here.
            assert_eq!(body, [0, 0], "the listening request's payload");
            time += 1;
            // A sample arrives before the answer: it is held for the
            // sampler, not taken for the answer.
            daemon.live(time, &[200])?;
            daemon.listening(&Listening::default().with_time(5).with_listeners(vec![
                    Listener::new(Proto::Tcp, [0, 0, 0, 0].into(), 5173)
                        .with_pid(42)
                        .with_ppid(7)
                        .with_uid(501)
                        .with_name("node")
                        .with_args("node vite"),
                ]))
        }
        _ => daemon.error(proto::err::UNKNOWN_REQUEST),
    });
    let source = Bedside::start(client, None, None, false, SystemTime::now()).unwrap();
    (served, source)
}

#[test]
fn other_features_send_requests_on_the_samplers_connection() {
    let host = Host::Ssh("shared-link-test".into());
    let (served, mut source) = serving();
    assert!(bedside::link(&host).is_none(), "not registered yet");
    bedside::register(&host, source.link());
    assert_eq!(source.sample(false).unwrap().cpu, Some(10.));
    let link = bedside::link(&host).unwrap();
    let listening = link.listening(Duration::from_secs(5)).unwrap();
    let [listener] = listening.listeners.as_slice() else {
        panic!("{listening:?}");
    };
    assert_eq!(
        (listener.port, listener.pid, listener.ppid),
        (5173, Some(42), Some(7))
    );
    assert_eq!(listener.args.as_deref(), Some("node vite"));
    drop(link);
    // The sample that came with the answer is the sampler's.
    assert_eq!(source.sample(false).unwrap().cpu, Some(20.));
    assert_eq!(source.time(), Some(1_001_000));
    // The connection goes with the sampler, and with it the daemon's end.
    drop(source);
    assert!(bedside::link(&host).is_none());
    served.join().unwrap().unwrap();
}

/// With bedside off, or a host known to have none, nobody waits for a
/// link that will not come.
#[test]
fn waiting_for_a_link_ends_at_once_when_none_can_come() {
    let host = Host::Ssh("no-link-test".into());
    let started = Instant::now();
    bedside::set_enabled(false);
    assert!(bedside::await_link(&host, Duration::from_secs(30)).is_none());
    assert!(started.elapsed() < Duration::from_secs(5));
}
