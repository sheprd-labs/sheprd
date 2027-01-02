//! A real core whose holder is stopped. Opt in as `live` says.

use super::live::Sandbox;
use crate::{Core, stall, wire::Run};
use std::{
    process::Command,
    time::{Duration, Instant},
};

fn signal(name: &str, pid: &str) {
    assert!(
        Command::new("kill")
            .args([name, pid])
            .status()
            .unwrap()
            .success()
    );
}

/// Lets the sandbox's holder go on however the test ends, so its
/// `server stop` can end the programs it holds.
struct Stopped(String);

impl Stopped {
    fn new(pid: String) -> Self {
        signal("-STOP", &pid);
        Self(pid)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        signal("-CONT", &self.0);
    }
}

fn named(core: &Core) -> Option<(String, i32)> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let terminals = core.list(false).unwrap().terminals;
        if let Some(terminal) = terminals.iter().find(|t| t.foreground.is_some()) {
            assert!(!stall::suspected(&terminals));
            return Some((terminal.address.clone(), terminal.pid?));
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs HERDR_CORE_TEST_BINARY"]
fn a_stuck_holder_is_confirmed_and_a_restart_keeps_its_programs() {
    let binary = std::env::var_os("HERDR_CORE_TEST_BINARY").expect("HERDR_CORE_TEST_BINARY");
    let sandbox = Sandbox::start(binary);
    let core = sandbox.connect();
    let argv = ["sleep", "300"].map(str::to_owned);
    core.run(&Run {
        argv: &argv,
        ..Run::default()
    })
    .unwrap();
    let before = named(&core).expect("the core names a healthy holder's program");
    assert!(!stall::confirm(&core).unwrap());

    let status = Sandbox::command(&sandbox.binary, &sandbox.vars)
        .args(["server", "status", "--json"])
        .output()
        .unwrap();
    let status: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    let stopped = Stopped::new(status["holder"]["pid"].to_string());
    assert!(stall::confirm(&core).unwrap());
    drop(stopped);

    crate::restart(
        std::path::Path::new(&sandbox.binary),
        |command| {
            command.env_clear().envs(sandbox.vars.iter().cloned());
        },
        Duration::from_secs(20),
    )
    .unwrap();
    let core = sandbox.connect();
    assert_eq!(named(&core), Some(before));
    assert!(!stall::confirm(&core).unwrap());
}
