//! A host's listening ports from its bedside daemon (`[features] bedside`),
//! on the connection its system-load worker keeps (`system_load::bedside`):
//! the daemon lists every listening socket with the process holding it,
//! its parent and its command line, so the host runs no `ss` or `lsof`.
//!
//! The daemon does not read processes' environments, which name the pane
//! or terminal that started each listener; those are still read here, for
//! the listening processes only and all at once: in this process for this
//! machine (`local`), and with one step in the host's shell for an SSH
//! host (`owners`), whose command lines the daemon already gave.

use super::{
    STEP_TIMEOUT,
    native::{self, Platform, Socket},
};
use crate::usage::Host;
use bedside_client::{Proto, proto::info::Os};
use std::{collections::HashMap, net::SocketAddr};

/// Whether `link`'s daemon can list `host`'s ports: it serves `t`, and the
/// host's environments can be read after it (a POSIX host).
pub(super) fn serves(link: &crate::system_load::bedside::Link) -> bool {
    let info = link.info();
    info.serves_listening() && !matches!(info.os(), Some(Os::Windows))
}

/// One answer for `host` in the lines every host's answer has: its
/// listening TCP sockets from `link`, and for those started in a pane or
/// terminal, its environment through `environments`, which gets the
/// listening pids and whether their command lines are wanted too.
pub(super) fn sample(
    link: &crate::system_load::bedside::Link,
    environments: impl FnOnce(&[u32], bool) -> crate::Result<HashMap<u32, native::Process>>,
) -> crate::Result<String> {
    let listening = link.listening(STEP_TIMEOUT)?;
    let mut sockets = Vec::new();
    let mut listed: HashMap<u32, (String, Option<String>)> = HashMap::new();
    for listener in listening.listeners {
        let (Proto::Tcp, Some(pid)) = (listener.proto, listener.pid) else {
            continue;
        };
        sockets.push(Socket {
            pid,
            address: SocketAddr::new(listener.addr, listener.port),
        });
        listed.entry(pid).or_insert((listener.name, listener.args));
    }
    let owners = native::owners(&sockets);
    // A daemon withholds command lines from some clients (`[api]
    // proc_args`); they are read with the environments then.
    let args = owners
        .iter()
        .any(|pid| listed.get(pid).is_none_or(|(_, args)| args.is_none()));
    let mut processes = if owners.is_empty() {
        HashMap::new()
    } else {
        environments(&owners, args)?
    };
    for (pid, (name, line)) in listed {
        let process = processes.entry(pid).or_default();
        process.name = name;
        if let Some(line) = line {
            process.args = line.split(' ').map(str::to_owned).collect();
        }
    }
    Ok(native::answer(&sockets, &processes, Platform::Posix))
}

/// Whether `host` is read through bedside at all: this machine and SSH
/// hosts.
pub(super) fn candidate(host: &Host) -> bool {
    matches!(host, Host::Local | Host::Ssh(_))
}
