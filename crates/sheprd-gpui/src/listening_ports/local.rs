//! This Unix machine's listening ports, read inside this process: the
//! socket tables through libproc (macOS) or `/proc` (Linux), as the Ports
//! section reads them, and each listener's environment and command line
//! through `sysinfo`. A scan starts no program. It used to run `lsof` on
//! macOS (or `ss` on Linux) and a dozen short programs per listener in a
//! shell, every five seconds: some hundreds of processes per scan.

use super::native::{self, Platform, Process, Socket};
use crate::listening_ports::Bind;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// One answer for this machine, in the lines every host's answer has.
/// Blocking: call it from a worker.
pub(super) fn sample() -> crate::Result<String> {
    let listed = crate::local_ports::listening_sockets()
        .map_err(|error| super::failed(crate::local_ports::Error::Scan(error)))?;
    let mut names: HashMap<u32, String> = HashMap::new();
    let sockets: Vec<Socket> = listed
        .into_iter()
        .map(|socket| {
            names.entry(socket.pid).or_insert(socket.process);
            Socket {
                pid: socket.pid,
                address: SocketAddr::new(address(socket.bind), socket.number),
            }
        })
        .collect();
    let mut processes = processes(&native::owners(&sockets), true);
    for (pid, name) in names {
        processes.entry(pid).or_default().name = name;
    }
    Ok(native::answer(&sockets, &processes, Platform::Posix))
}

/// An address listening as `bind` does, which [`super::parse`] reads back
/// as the same bind.
fn address(bind: Bind) -> IpAddr {
    match bind {
        Bind::Address(address) => address,
        Bind::Loopback => Ipv4Addr::LOCALHOST.into(),
        Bind::Any => Ipv4Addr::UNSPECIFIED.into(),
    }
}

/// The environment of each of `pids` and, with `args`, its command line,
/// as far as the OS shows them: another user's process shows neither.
/// Read afresh each time, so a pid reused since names its new process.
pub(super) fn processes(pids: &[u32], args: bool) -> HashMap<u32, Process> {
    // Linux `sysinfo` otherwise keeps every process's stat file open, which
    // this app's terminals need. Elsewhere a no-op.
    sysinfo::set_open_files_limit(0);
    let pids: Vec<Pid> = pids.iter().copied().map(Pid::from_u32).collect();
    let mut system = System::new();
    let mut wanted = ProcessRefreshKind::nothing().with_environ(UpdateKind::Always);
    if args {
        wanted = wanted.with_cmd(UpdateKind::Always);
    }
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, wanted);
    let text = |values: &[std::ffi::OsString]| -> Vec<String> {
        values
            .iter()
            .map(|value| value.to_string_lossy().into_owned())
            .collect()
    };
    system
        .processes()
        .iter()
        .map(|(pid, process)| {
            (
                pid.as_u32(),
                Process {
                    name: String::new(),
                    args: text(process.cmd()),
                    environment: text(process.environ())
                        .into_iter()
                        .filter(|entry| {
                            entry
                                .split_once('=')
                                .is_some_and(|(name, _)| super::owners::VARIABLES.contains(&name))
                        })
                        .collect(),
                },
            )
        })
        .collect()
}
