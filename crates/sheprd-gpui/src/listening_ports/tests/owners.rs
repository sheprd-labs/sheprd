//! Listeners' environments read for all of them at once: the step a POSIX
//! host's shell runs and what it prints, this machine read in process, and
//! a bedside daemon's listeners given their panes.
#[cfg(any(unix, feature = "bedside"))]
use super::*;
use crate::listening_ports::{native::Process, owners, scan::listed};

#[test]
fn one_step_reads_every_listener() {
    assert_eq!(owners::command(&[], true), None);
    let step = owners::command(&[12, 345], true).unwrap();
    assert!(
        step.contains("/proc/12/environ /proc/345/environ"),
        "{step}"
    );
    assert!(
        step.contains("/proc/12/cmdline /proc/345/cmdline"),
        "{step}"
    );
    assert!(
        step.contains("ps -E -ww -o pid=,command= -p 12,345"),
        "{step}"
    );
    assert!(step.contains("ps -ww -o pid=,args= -p 12,345"), "{step}");
    // Command lines a bedside daemon gave are not read again.
    let step = owners::command(&[12], false).unwrap();
    assert!(
        !step.contains("cmdline") && !step.contains("args="),
        "{step}"
    );
}

/// Linux prints a `/proc` record per wanted variable and per argument;
/// any other variable, or another file, is ignored.
#[test]
fn linux_records_name_their_process() {
    let processes = owners::parse(
        "/proc/12/environ:HERDR_WORKSPACE_ID=w7V\n\
         /proc/12/environ:HERDR_SOCKET_PATH=/home/me/.config/herdr/herdr.sock\n\
         /proc/12/environ:SECRET=hunter2\n\
         /proc/12/cmdline:node\n\
         /proc/12/cmdline:vite dev\n\
         /proc/345/environ:HC_TERMINAL_ID=t7\n\
         /proc/x/environ:HERDR_WORKSPACE_ID=w1\n\
         /proc/9/status:Name: x\n",
    );
    assert_eq!(
        processes[&12],
        Process {
            name: String::new(),
            args: vec!["node".into(), "vite dev".into()],
            environment: vec![
                "HERDR_WORKSPACE_ID=w7V".into(),
                "HERDR_SOCKET_PATH=/home/me/.config/herdr/herdr.sock".into(),
            ],
        }
    );
    assert_eq!(processes[&345].environment, ["HC_TERMINAL_ID=t7"]);
    assert_eq!(processes.len(), 3, "{processes:?}");
    assert!(processes[&9].environment.is_empty());
}

/// macOS prints `ps -E`'s command and environment, then the command lines
/// alone after a mark.
#[test]
fn macos_lines_name_their_process() {
    let processes = owners::parse(
        "  12 node vite.js TERM=xterm HERDR_WORKSPACE_ID=w7V HERDR_SOCKET_PATH=/s.sock\n\
         345 python3 -m http.server SHEPRD_TERMINAL_ID=sheprd-tmux-1\n\
         -- args\n\
         \x20 12 node vite.js\n\
         345 python3 -m http.server\n",
    );
    assert_eq!(
        processes[&12].environment,
        ["HERDR_WORKSPACE_ID=w7V", "HERDR_SOCKET_PATH=/s.sock"]
    );
    assert_eq!(processes[&12].args, ["node", "vite.js"]);
    assert_eq!(
        processes[&345].environment,
        ["SHEPRD_TERMINAL_ID=sheprd-tmux-1"]
    );
}

#[test]
fn the_listed_processes_are_read_once_each() {
    let text = "L 12 *:3000 node\nL 12 [::]:3000 node\nL 7 127.0.0.1:80 nginx\nN\nE 9 w1\n";
    assert_eq!(listed(text), [7, 12]);
}

/// The real step on this machine gives a child's command line, and on
/// Linux the workspace in its environment. Recent macOS no longer shows
/// environments through `ps -E`, even a process's own user's, so a remote
/// Mac's listeners find no workspace there, as with the earlier script.
#[cfg(unix)]
#[test]
fn the_step_reads_a_real_processs_environment() {
    let mut child = sheprd_client::new_command("/bin/sh")
        .args(["-c", "sleep 30"])
        .env("HERDR_WORKSPACE_ID", "wTest")
        .env("HERDR_SOCKET_PATH", "/tmp/herdr.sock")
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut shell = super::super::local_shell().unwrap();
    let step = owners::command(&[pid], true).unwrap();
    let output = shell.run(&step, super::super::STEP_TIMEOUT).unwrap();
    let _ = child.kill();
    let _ = child.wait();
    let processes = owners::parse(&output.stdout);
    let process = &processes[&pid];
    #[cfg(target_os = "linux")]
    assert!(
        process
            .environment
            .contains(&"HERDR_WORKSPACE_ID=wTest".to_owned()),
        "{:?}",
        output.stdout
    );
    assert!(
        process.args.iter().any(|arg| arg.contains("sleep")),
        "{process:?}"
    );
}

/// This machine read in process lists a socket this test holds, under
/// this process.
#[cfg(unix)]
#[test]
fn this_machine_is_read_without_starting_a_program() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let number = listener.local_addr().unwrap().port();
    let text = super::super::local::sample().unwrap();
    let expected = format!("L {} 127.0.0.1:{number} ", std::process::id());
    assert!(
        text.lines().any(|line| line.starts_with(&expected)),
        "{expected:?} missing from {text:?}"
    );
    parse(&text).unwrap();
}

/// A bedside daemon's TCP listeners with a process are listed; their
/// environments are asked for once, without the command lines it gave.
#[cfg(feature = "bedside")]
#[test]
fn a_bedside_daemons_listeners_are_given_their_panes() {
    use bedside_client::{
        proto::{
            self,
            listening::{Listener, Listening, Proto},
        },
        testing::FakeDaemon,
    };
    let node = |proto, addr: &str, port, pid, args: &str| {
        Listener::new(proto, addr.parse().unwrap(), port)
            .with_pid(pid)
            .with_ppid(7)
            .with_uid(501)
            .with_name("node")
            .with_args(args)
    };
    let listening = Listening::default()
        .with_time(5)
        .with_complete(false)
        .with_unreadable(1)
        .with_listeners(vec![
            node(Proto::Tcp, "0.0.0.0", 5173, 42, "node vite"),
            node(Proto::Tcp, "::1", 5173, 42, "node vite"),
            node(Proto::Udp, "0.0.0.0", 5353, 42, "node vite"),
            Listener::new(Proto::Tcp, "127.0.0.1".parse().unwrap(), 8080).with_uid(0),
            node(Proto::Tcp, "0.0.0.0", 9229, 43, "node --inspect"),
        ]);
    let (mut client, daemon) = FakeDaemon::pair().unwrap();
    let served = daemon.serve(move |kind, _, daemon| match kind {
        proto::req::INFO => daemon.info("proto=4\nos=linux\n"),
        proto::req::SUBSCRIBE => daemon.directory(&[("cpu", 10)]),
        proto::req::LISTENING => daemon.listening(&listening),
        _ => daemon.error(proto::err::UNKNOWN_REQUEST),
    });
    let info = client.info().unwrap();
    let link =
        crate::system_load::bedside::Link::new(info, client.subscribe().unwrap(), false, None);
    assert!(super::super::bedside::serves(&link));
    let mut asked = Vec::new();
    let text = super::super::bedside::sample(&link, |pids, args| {
        asked.push((pids.to_vec(), args));
        Ok(std::collections::HashMap::from([(
            42,
            Process {
                environment: vec!["HERDR_WORKSPACE_ID=w1".into()],
                ..Process::default()
            },
        )]))
    })
    .unwrap();
    assert_eq!(asked, [(vec![42, 43], false)]);
    let scan = parse(&text).unwrap();
    assert_eq!(of(&scan, "w1"), [port(5173, Bind::Any, "node")]);
    assert_eq!(scan.ports.len(), 1, "{scan:?}");
    drop(link);
    served.join().unwrap().unwrap();
}

/// A daemon that tells of listeners is asked again when it tells of one,
/// or after a quiet minute; one without events at every scan.
#[cfg(feature = "bedside")]
#[test]
fn a_bedside_daemon_with_events_is_asked_again_on_a_listener_event() {
    use super::super::{QUIET_RESCAN, Seen};
    use bedside_client::{
        proto::{
            self,
            events::{Event, EventKind},
            listening::{Listener, Proto},
        },
        testing::FakeDaemon,
    };
    use std::time::{Duration, Instant};
    let link = |events| {
        let (mut client, daemon) = FakeDaemon::pair().unwrap();
        let served = daemon.serve(move |kind, _, daemon| match kind {
            proto::req::INFO => daemon.info("proto=4\nos=linux\n"),
            proto::req::SUBSCRIBE => daemon.directory(&[("cpu", 10)]),
            _ => daemon.error(proto::err::UNKNOWN_REQUEST),
        });
        let info = client.info().unwrap();
        let link =
            crate::system_load::bedside::Link::new(info, client.subscribe().unwrap(), events, None);
        (served, link)
    };
    let (served, with) = link(true);
    let now = Instant::now();
    let mut seen = Seen::default();
    assert!(!seen.current(&with, now), "never scanned");
    seen.at = Some(Seen::before(&with, now));
    assert!(seen.current(&with, now + Duration::from_secs(5)));
    assert!(!seen.current(&with, now + QUIET_RESCAN));
    with.note(&[Event::new(1_000, EventKind::Unknown("disk.full".into()))]);
    assert!(
        seen.current(&with, now),
        "an unknown event is not a listener"
    );
    with.note(&[Event::new(
        1_000,
        EventKind::ListenerClosed(Listener::new(Proto::Tcp, [127, 0, 0, 1].into(), 80)),
    )]);
    assert!(!seen.current(&with, now));
    // A replacement link starting at the same change count forces a rescan.
    let (served_replacement, replacement) = link(true);
    seen.at = Some(Seen::before(&replacement, now));
    assert!(seen.current(&replacement, now));
    let (served_fresh, fresh) = link(true);
    assert!(
        !seen.current(&fresh, now),
        "a new link with the same count must rescan"
    );
    let (served_without, without) = link(false);
    seen.at = Some(Seen::before(&without, now));
    assert!(!seen.current(&without, now));
    drop((with, replacement, fresh, without));
    served.join().unwrap().unwrap();
    served_replacement.join().unwrap().unwrap();
    served_fresh.join().unwrap().unwrap();
    served_without.join().unwrap().unwrap();
}
