//! Extra masters, which long-lived streams start when every live one is full.
use super::*;
use crate::ssh::mux::Wait;

/// Long enough for a fake master to start and be used, had one been wanted.
const SHORT: Duration = Duration::from_millis(300);

/// What a host that refuses the login prints.
const DENIED: &str = "Permission denied (publickey).\n";
/// What OpenSSH prints when it cannot run a foreground master, which fails
/// the start on this computer, before any login.
const UNSUPPORTED: &str =
    "command-line line 0: Bad configuration option: forkafterauthentication\n";

/// Lets masters up, but while `refuse` exists fails each with its text.
fn refusing_extras() -> String {
    format!(
        r#"root=${{pid%/*}}
if [ -f "$root/refuse" ]; then
    cat "$root/refuse" >&2; exit 255
fi
{READY}"#
    )
}

fn key() -> Key {
    Key::Literal {
        target: "devbox".to_owned(),
        host_keys: HostKeys::Verify,
    }
}

fn live(registry: &Registry) -> usize {
    registry.lock().get(&key()).map_or(0, Host::live)
}

fn hold(registry: &Arc<Registry>, lane: Lane, count: usize) -> Vec<Channel> {
    (0..count).map(|_| open_shared(registry, lane)).collect()
}

fn open_briefly(registry: &Arc<Registry>, lane: Lane) -> Open {
    registry.open("devbox", lane, Instant::now() + SHORT, || false)
}

#[test]
fn a_stream_past_the_limit_gets_a_channel_on_a_second_master() {
    let (registry, fixture) = fake("extra-stream", READY);
    let streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    assert_eq!(live(&registry), 1);
    let asked = Instant::now();
    let extra = open_shared(&registry, Lane::Stream);
    assert!(asked.elapsed() < WAIT / 2, "waited out the deadline");
    assert_ne!(extra.socket, streams[0].socket);
    assert_eq!(live(&registry), 2);
    assert_eq!(fixture.starts(), 2);
}

#[test]
fn a_stream_starts_a_second_master_when_short_commands_fill_the_first() {
    let (registry, fixture) = fake("extra-full", READY);
    let quick = hold(&registry, Lane::Quick, MAX_CHANNELS);
    // Short commands wait for one of their own to end.
    for lane in [Lane::Quick, Lane::Bulk] {
        assert!(matches!(open_briefly(&registry, lane), Open::Timeout));
    }
    assert_eq!(fixture.starts(), 1);
    let stream = open_shared(&registry, Lane::Stream);
    assert_ne!(stream.socket, quick[0].socket);
    // Once a second master is up, they may use its free channels.
    assert_eq!(
        open_shared(&registry, Lane::Quick).socket,
        stream.socket.clone()
    );
    assert_eq!(fixture.starts(), 2);
}

#[test]
fn streams_stop_starting_masters_at_the_limit() {
    let (registry, fixture) = fake("extra-limit", READY);
    let mut streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS * MAX_MASTERS);
    assert_eq!(live(&registry), MAX_MASTERS);
    assert!(matches!(
        open_briefly(&registry, Lane::Stream),
        Open::Timeout
    ));
    assert_eq!(fixture.starts(), MAX_MASTERS);
    // A freed channel is used again.
    let freed = streams.swap_remove(0).socket.clone();
    assert_eq!(open_shared(&registry, Lane::Stream).socket, freed);
    assert_eq!(fixture.starts(), MAX_MASTERS);
}

#[test]
fn streams_waiting_together_share_one_extra_master() {
    let (registry, fixture) = fake("extra-together", &format!("sleep 0.3; {READY}"));
    let first = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    let together = |count: usize| -> Vec<Channel> {
        thread::scope(|scope| {
            let handles: Vec<_> = (0..count)
                .map(|_| scope.spawn(|| open_shared(&registry, Lane::Stream)))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    };
    let second = together(MAX_STREAM_CHANNELS);
    assert_eq!(fixture.starts(), 2);
    assert_ne!(second[0].socket, first[0].socket);
    assert!(second.iter().all(|c| c.socket == second[0].socket));
    // Only once that one is full does the next start.
    let _third = together(2);
    assert_eq!(fixture.starts(), 3);
}

#[test]
fn a_failed_extra_master_leaves_the_first_one_working() {
    let (registry, fixture) = fake("extra-refused", &refusing_extras());
    let streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    fs::write(fixture.dir.join("refuse"), DENIED).unwrap();
    // The stream gets the refusal, and the next one waits out the backoff.
    for _ in 0..2 {
        assert!(matches!(
            open(&registry, Lane::Stream),
            Open::Refused(SshFailure::Auth)
        ));
        assert_eq!(fixture.starts(), 2);
    }
    let mut short = hold(&registry, Lane::Quick, MAX_CHANNELS - MAX_STREAM_CHANNELS);
    assert!(short.iter().all(|c| c.socket == streams[0].socket));
    // A full master still means waiting, not the extra one's refusal.
    assert!(matches!(
        open_briefly(&registry, Lane::Quick),
        Open::Timeout
    ));
    short.pop();
    assert_eq!(open_shared(&registry, Lane::Bulk).socket, streams[0].socket);
    let OpenForward::Shared(forward) =
        registry.open_forward("devbox", Instant::now() + WAIT, || false)
    else {
        panic!("expected shared forward lease");
    };
    assert_eq!(forward.socket, streams[0].socket);
    assert_eq!(fixture.starts(), 2);
}

#[test]
fn a_failed_extra_master_does_not_hold_back_the_hosts_next_first_one() {
    let (registry, fixture) = fake("extra-forgotten", &refusing_extras());
    let streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    fs::write(fixture.dir.join("refuse"), DENIED).unwrap();
    assert!(matches!(open(&registry, Lane::Stream), Open::Refused(_)));
    fs::remove_file(fixture.dir.join("refuse")).unwrap();
    // With no live master left, commands dial again instead of being refused
    // for the rest of the extra one's backoff.
    registry.retire("devbox");
    let next = open_shared(&registry, Lane::Quick);
    assert_ne!(next.socket, streams[0].socket);
    assert_eq!(fixture.starts(), 3);
}

#[test]
fn streams_never_connect_directly_when_an_extra_master_cannot_start_locally() {
    let (registry, fixture) = fake("extra-local", &format!("sleep 0.3; {}", refusing_extras()));
    let streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    fs::write(fixture.dir.join("refuse"), UNSUPPORTED).unwrap();
    let asked = Instant::now();
    let waiting: Vec<Open> = thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| open(&registry, Lane::Stream)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    // They share the one failure, which names its cause, without waiting for
    // their deadlines or connecting directly.
    assert!(
        waiting.iter().all(|open| matches!(
            open,
            Open::Refused(SshFailure::NotStarted(LocalStart::Unsupported))
        )),
        "{waiting:?}"
    );
    assert!(asked.elapsed() < WAIT / 2);
    assert_eq!(fixture.starts(), 2);
    assert_eq!(
        open_shared(&registry, Lane::Quick).socket,
        streams[0].socket
    );
    // With no live master left, the next start is a first one, which keeps
    // its direct fallback.
    registry.retire("devbox");
    assert!(matches!(open(&registry, Lane::Stream), Open::Direct));
    assert_eq!(fixture.starts(), 3);
}

#[test]
fn an_extra_master_that_fails_after_the_host_is_retired_is_ignored() {
    let (_, fixture) = fake("extra-late-failure", &refusing_extras());
    let registry = Registry::with_sign_ins(fixture.dir.join("ssh"), IDLE, 1);
    let streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    fs::write(fixture.dir.join("refuse"), DENIED).unwrap();
    let turn = registry.sign_ins.enter();
    // The stream gives up, so nothing but the login itself is left waiting.
    assert!(matches!(
        open_briefly(&registry, Lane::Stream),
        Open::Timeout
    ));
    wait_until(|| registry.lock()[&key()].queued);
    registry.retire("devbox");
    drop(turn);
    wait_until(|| !matches!(registry.lock()[&key()].phase, Phase::Starting));
    assert_eq!(fixture.starts(), 2);
    fs::remove_file(fixture.dir.join("refuse")).unwrap();
    let next = open_shared(&registry, Lane::Quick);
    assert_ne!(next.socket, streams[0].socket);
    assert_eq!(fixture.starts(), 3);
}

#[test]
fn a_first_master_after_a_retired_extra_retry_starts_with_a_fresh_failure_count() {
    let (_, fixture) = fake("extra-fresh-count", &refusing_extras());
    let registry = Registry::with_sign_ins(fixture.dir.join("ssh"), IDLE, 1);
    let _streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    fs::write(fixture.dir.join("refuse"), DENIED).unwrap();
    assert!(matches!(open(&registry, Lane::Stream), Open::Refused(_)));
    {
        let mut hosts = registry.lock();
        let host = hosts.get_mut(&key()).unwrap();
        assert_eq!(host.failures, 1);
        // Let the extra master be tried again at once.
        host.phase = Phase::Failed {
            until: Instant::now(),
            failure: None,
        };
    }
    let turn = registry.sign_ins.enter();
    assert!(matches!(
        open_briefly(&registry, Lane::Stream),
        Open::Timeout
    ));
    wait_until(|| registry.lock()[&key()].queued);
    registry.retire("devbox");
    drop(turn);
    wait_until(|| !matches!(registry.lock()[&key()].phase, Phase::Starting));
    assert_eq!(fixture.starts(), 3);
    // The next first master fails once, so it waits the first step only.
    assert!(matches!(open(&registry, Lane::Quick), Open::Refused(_)));
    assert_eq!(fixture.starts(), 4);
    let Phase::Failed { until, .. } = registry.lock()[&key()].phase else {
        panic!("not backing off");
    };
    let left = until.saturating_duration_since(Instant::now());
    assert!(left <= backoff(1), "waits {left:?}");
    assert!(left > backoff(1) - WAIT, "waits {left:?}");
}

#[test]
fn an_extra_masters_turn_to_sign_in_does_not_extend_a_short_commands_wait() {
    let (_, fixture) = fake("extra-turn", READY);
    let registry = Registry::with_sign_ins(fixture.dir.join("ssh"), IDLE, 1);
    let held = hold(&registry, Lane::Quick, MAX_CHANNELS);
    let turn = registry.sign_ins.enter();
    thread::scope(|scope| {
        let stream = scope.spawn(|| open_shared(&registry, Lane::Stream));
        wait_until(|| registry.lock().values().any(|host| host.queued));
        let asked = Instant::now();
        let quick = registry.open_with_keys(
            Origin::here(),
            "devbox",
            HostKeys::Verify,
            Lane::Quick,
            Wait {
                until: asked + SHORT,
                turns_excused: true,
            },
            // Ends the test, not the wait, when the wait is extended.
            || asked.elapsed() > WAIT / 4,
        );
        drop(turn);
        assert!(matches!(quick, Open::Timeout), "{quick:?}");
        assert_ne!(stream.join().unwrap().socket, held[0].socket);
    });
}

#[test]
fn an_idle_extra_master_is_stopped_and_the_first_stays() {
    let idle = Duration::from_millis(500);
    let (registry, fixture) = fake_with("extra-idle", "exit 255", "exit 255", READY, idle);
    let streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS);
    let extra = open_shared(&registry, Lane::Stream);
    let (first_pid, extra_pid) = (fixture.pid(&streams[0].socket), fixture.pid(&extra.socket));
    assert_ne!(first_pid, extra_pid);
    drop(extra);
    let dropped = Instant::now();
    wait_until(|| !alive(&extra_pid));
    assert!(dropped.elapsed() >= idle);
    assert!(alive(&first_pid));
    assert_eq!(live(&registry), 1);
}

#[test]
fn a_reconnecting_bridge_retires_every_master() {
    let (registry, fixture) = fake("extra-retired", READY);
    assert!(!registry.bridge_connecting("devbox", "default"));
    let streams = hold(&registry, Lane::Stream, MAX_STREAM_CHANNELS + 1);
    assert_eq!(live(&registry), 2);
    assert!(registry.bridge_connecting("devbox", "default"));
    assert_eq!(live(&registry), 0);
    let next = open_shared(&registry, Lane::Stream);
    assert!(streams.iter().all(|c| c.socket != next.socket));
    assert_eq!(fixture.starts(), 3);
}
