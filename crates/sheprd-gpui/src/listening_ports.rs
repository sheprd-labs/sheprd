//! TCP ports each workspace's processes listen on, for the sidebar and the
//! status bar, where clicking one opens it in a browser tab.
//!
//! Every host has its own worker thread scanning it every few seconds. This
//! machine is read in this process, starting no program (`local` on macOS
//! and Linux, `native` on Windows); a remote host through one long-lived
//! `sh`, the host's own over SSH, and a distribution's own through
//! `wsl.exe` for WSL, with `ss` or `lsof` and one more step for every
//! listener's environment (`owners`). A Windows SSH host is scanned through
//! PowerShell instead (`windows`). With `[features] bedside` on, this
//! machine and SSH hosts whose bedside daemon lists listening sockets are
//! read from it, on the connection their system-load worker keeps
//! (`bedside`), so no `ss` or `lsof` runs. The UI thread only starts and
//! stops workers and takes their answers on later ticks, so a slow scan or
//! an unreachable host never blocks rendering or delays another host.
// i18n: migrated

#[cfg(feature = "bedside")]
mod bedside;
mod command_line;
mod core;
pub(crate) use core::Place;
mod error;
#[cfg(unix)]
mod local;
mod native;
mod owners;
mod render;
mod scan;
pub(crate) mod tunnel;
mod windows;

pub(crate) use error::Error;

#[cfg(test)]
mod tests;

use crate::{
    Result,
    host_feed::{self, Feed, Reader},
    usage::{Host, Shell},
    windows_host::Session as WindowsSession,
};
pub(crate) use render::{chips, close_button};
#[cfg(test)]
pub(crate) use scan::Owner;
pub(crate) use scan::{Bind, Link, Origin, Port, Scan, parse};
use sheprd_client::ConnectTarget;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
#[cfg(all(test, unix))]
pub(crate) use tunnel::Tunnel;
pub(crate) use tunnel::{Key, Tunnels};

/// Ports open and close at human pace; `lsof` is not free on a busy machine.
const INTERVAL: Duration = Duration::from_secs(5);
/// A host that could not be scanned is tried again after this long.
const RETRY: Duration = Duration::from_secs(30);
/// How long a bedside daemon that tells of listeners opening and closing
/// is not asked again while it tells of none: a safety net for an event
/// lost on the way, not the usual path.
#[cfg(feature = "bedside")]
const QUIET_RESCAN: Duration = Duration::from_secs(60);
const STEP_TIMEOUT: Duration = Duration::from_secs(15);
/// Each host takes a thread and a shell kept open. A fleet of dozens of
/// hosts all get one; an unbounded endpoint list still cannot start more.
const HOST_LIMIT: usize = 64;

/// The daemon an endpoint shows. A port is listed under one of its
/// workspaces only when the port's pane belongs to this daemon, so two
/// sessions on one machine never claim each other's servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Daemon {
    host: Host,
    identity: Option<Identity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Identity {
    /// This machine's daemon, by the client socket the endpoint dials.
    Client(PathBuf),
    /// A remote daemon, by its session name; its paths are the remote's own.
    Session(String),
}

impl Daemon {
    /// The daemon behind `target`, or `None` for a cloud machine, whose ports
    /// cannot be scanned without its provider's command.
    pub(crate) fn of(target: &ConnectTarget) -> Option<Self> {
        let host = Host::of(target)?;
        let identity = match target.remote_session() {
            Some(session) => Some(Identity::Session(session.to_owned())),
            None => target.socket_path().ok().map(Identity::Client),
        };
        Some(Self { host, identity })
    }

    /// How browser tabs name this daemon, for one on this computer whose
    /// client socket is known: its herdr-core tabs' workspaces are its own.
    pub(crate) fn scope(&self) -> Option<crate::browser::Scope> {
        match (&self.host, &self.identity) {
            (Host::Local, Some(Identity::Client(socket))) => {
                Some(crate::browser::Scope::local(socket))
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn host(&self) -> &Host {
        &self.host
    }

    /// Whether the daemon's socket or session is known, so [`Self::owns`]
    /// tells its panes from another daemon's rather than accepting all.
    pub(crate) fn identified(&self) -> bool {
        self.identity.is_some()
    }

    /// Whether a pane whose `HERDR_SOCKET_PATH` was `socket` is this daemon's.
    /// A pane that did not say, from an older Herdr, is given the benefit of
    /// the doubt, as is a daemon whose socket cannot be named.
    pub(crate) fn owns(&self, socket: &str) -> bool {
        let (false, Some(identity)) = (socket.is_empty(), &self.identity) else {
            return true;
        };
        let api = Path::new(socket);
        match identity {
            Identity::Client(client) => client_socket(api).as_deref() == Some(client.as_path()),
            Identity::Session(name) => session_name(socket) == Some(name.as_str()),
        }
    }
}

/// The client socket a daemon serves beside its API socket, `herdr.sock`
/// beside `herdr-client.sock`, as herdr-client's discovery derives it.
fn client_socket(api: &Path) -> Option<PathBuf> {
    let stem = api.file_stem()?.to_str()?;
    Some(api.parent()?.join(format!("{stem}-client.sock")))
}

/// `…/sessions/<name>/herdr.sock` belongs to session `name`; the socket in
/// the configuration root belongs to `default`. The path is the remote
/// host's own, so a Windows host's `\` separates it as `/` does, whatever
/// this machine runs.
fn session_name(api: &str) -> Option<&str> {
    let mut parts = api.rsplit(['/', '\\']);
    let _file = parts.next()?;
    let directory = parts.next()?;
    if parts.next()? == "sessions" {
        Some(directory)
    } else {
        Some("default")
    }
}

/// How long a scanner starting beside the host's system-load worker waits
/// for its bedside connection before scanning with tools.
#[cfg(feature = "bedside")]
const LINK_WAIT: Duration = Duration::from_secs(5);

/// What a host is scanned through.
enum Scanner {
    /// A POSIX shell, running [`scan::COMMAND`] and then the [`owners`]
    /// step each scan.
    Shell(Shell),
    /// This Unix machine, read in this process (`local`).
    #[cfg(unix)]
    Local,
    /// A Windows host's PowerShell, printing the same lines on its own.
    Windows(WindowsSession),
    /// This Windows machine, read in this process (`native`).
    #[cfg(windows)]
    Native,
    /// The demo's computer, whose terminals run nothing and listen on no
    /// port; nothing on this machine is read.
    Demo,
}

/// The scanner for `host`. `windows` is whether it answered as a Windows
/// host before, so a reconnect goes straight to PowerShell.
fn open(host: &Host, windows: bool) -> Result<Scanner> {
    match host {
        Host::Local if crate::demo::active() => Ok(Scanner::Demo),
        Host::Demo => Ok(Scanner::Demo),
        Host::Local => local(),
        Host::Ssh(target) if windows => windows_scanner(target),
        // A Windows host's `cmd.exe` or PowerShell cannot start `/bin/sh`;
        // Git Bash there can, but finds neither `ss` nor `lsof`. Either is
        // scanned through PowerShell. When that fails too, the POSIX failure
        // is the one reported.
        Host::Ssh(target) => match Shell::connect(target) {
            Ok(mut shell) => {
                if git_bash(&mut shell) {
                    windows_scanner(target)
                } else {
                    Ok(Scanner::Shell(shell))
                }
            }
            Err(posix) => windows_scanner(target).map_err(|_| failed(posix)),
        },
        // A distribution is scanned as a Linux host, with its own `ss`.
        Host::Wsl(distro) => Shell::connect_wsl(distro)
            .map(Scanner::Shell)
            .map_err(failed),
        #[cfg(feature = "azure")]
        Host::Azure { .. } => Err(failed(crate::Error::CloudHostUnsupported)),
    }
}

/// A Windows host's PowerShell, which must give one answer before it counts
/// as one: an SSH failure, or a host with no PowerShell, gives none.
fn windows_scanner(target: &str) -> Result<Scanner> {
    let mut session = WindowsSession::connect(target, &windows::script()).map_err(failed)?;
    session.sample(STEP_TIMEOUT).map_err(failed)?;
    Ok(Scanner::Windows(session))
}

/// Whether the shell is Git Bash, MSYS2 or Cygwin on Windows, whose
/// `uname -s` reads like `MINGW64_NT-10.0-26200`.
fn git_bash(shell: &mut Shell) -> bool {
    shell.run("uname -s", STEP_TIMEOUT).is_ok_and(|output| {
        // i18n: data
        ["MINGW", "MSYS", "CYGWIN"]
            .iter()
            .any(|prefix| output.stdout.trim().starts_with(prefix))
    })
}

#[cfg(unix)]
fn local() -> Result<Scanner> {
    Ok(Scanner::Local)
}

/// A shell on this machine, as a remote host's scan runs in.
#[cfg(all(unix, test))]
fn local_shell() -> Result<Shell> {
    let mut command = sheprd_client::new_command("/bin/sh");
    command
        .arg("-s")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    Ok(Shell::start(command)?)
}

/// Windows has neither `ss` nor `lsof`. This machine is read in this
/// process rather than through a Windows host's PowerShell script, which
/// endpoint protection blocks when an app starts it every few seconds.
#[cfg(windows)]
fn local() -> Result<Scanner> {
    Ok(Scanner::Native)
}

fn scan(scanner: &mut Scanner) -> Result<Scan> {
    match scanner {
        Scanner::Shell(shell) => {
            let mut text = shell
                .run(scan::COMMAND, STEP_TIMEOUT)
                .map_err(failed)?
                .stdout;
            let pids = scan::listed(&text);
            let processes = environments(shell, &pids, true)?;
            text.push_str(&native::owner_lines(
                pids,
                &processes,
                native::Platform::Posix,
            ));
            parse(&text)
        }
        #[cfg(unix)]
        Scanner::Local => parse(&local::sample()?),
        Scanner::Windows(session) => parse(&session.sample(STEP_TIMEOUT).map_err(failed)?),
        #[cfg(windows)]
        Scanner::Native => parse(&native::sample().map_err(failed)?),
        Scanner::Demo => Ok(Scan::default()),
    }
}

/// The environment of `pids` and, with `args`, their command lines, read
/// in `shell` with one step for all of them ([`owners`]).
fn environments(
    shell: &mut Shell,
    pids: &[u32],
    args: bool,
) -> Result<HashMap<u32, native::Process>> {
    let Some(step) = owners::command(pids, args) else {
        return Ok(HashMap::new());
    };
    let output = shell.run(&step, STEP_TIMEOUT).map_err(failed)?;
    Ok(owners::parse(&output.stdout))
}

fn failed(error: impl Into<crate::Error>) -> crate::Error {
    Error::Scan(Box::new(error.into())).into()
}

/// Every scanned host's scanner, shared by the windows that list it.
static FEEDS: std::sync::LazyLock<host_feed::Pool<Host, Scan>> =
    std::sync::LazyLock::new(host_feed::Pool::default);

fn spawn(host: Host) -> Option<Reader<Scan>> {
    FEEDS.read(&host.clone(), 2, move |feed| {
        let spawned = thread::Builder::new()
            .name("herdr-listening-ports".into())
            .spawn(move || run(&host, &feed));
        if let Err(error) = &spawned {
            tracing::warn!(category = "listening-ports", %error, "could not start a port scanner");
        }
        spawned.is_ok()
    })
}

fn run(host: &Host, feed: &Feed<Scan>) {
    let mut scanner: Option<Scanner> = None;
    // Once a host answers through PowerShell it stays a Windows host.
    let mut windows = false;
    // The first scan waits a moment for the host's bedside connection.
    #[cfg(feature = "bedside")]
    let mut first = true;
    #[cfg(feature = "bedside")]
    let mut seen = Seen::default();
    loop {
        #[cfg(feature = "bedside")]
        let result = match bedside_link(host, windows, std::mem::take(&mut first)) {
            Some(link) if seen.current(&link, Instant::now()) => {
                if !feed.wait(Instant::now() + INTERVAL) {
                    return;
                }
                continue;
            }
            Some(link) => {
                let before = Seen::before(&link, Instant::now());
                let result = scan_bedside(host, &link, &mut scanner);
                seen.at = result.is_ok().then_some(before);
                result
            }
            None => {
                seen = Seen::default();
                scan_directly(host, &mut scanner, &mut windows)
            }
        };
        #[cfg(not(feature = "bedside"))]
        let result = scan_directly(host, &mut scanner, &mut windows);
        let due = Instant::now() + if result.is_ok() { INTERVAL } else { RETRY };
        if !feed.publish(result) || !feed.wait(due) {
            return;
        }
    }
}

/// One scan of `host` with its tools, through `scanner`, opened when
/// there is none.
fn scan_directly(host: &Host, scanner: &mut Option<Scanner>, windows: &mut bool) -> Result<Scan> {
    let opened = match scanner.take() {
        Some(scanner) => Ok(scanner),
        None => open(host, *windows),
    };
    opened.and_then(|mut opened| {
        let ports = scan(&mut opened);
        *windows |= matches!(opened, Scanner::Windows(_));
        // A failed step leaves the shell unusable; a missing tool does not.
        if !matches!(ports, Err(crate::Error::ListeningPorts(Error::Scan(_)))) {
            *scanner = Some(opened);
        }
        ports
    })
}

/// What the last scan from a bedside daemon that sends events saw, so the
/// next waits for one of its listener events.
#[cfg(feature = "bedside")]
#[derive(Default)]
struct Seen {
    /// The link's identity, its listener changes at the last good scan,
    /// and when it was.
    at: Option<(u64, u64, Instant)>,
}

#[cfg(feature = "bedside")]
impl Seen {
    /// Whether the last scan still holds: the same subscription still sends
    /// events, told of no listener since, and the scan is not older than
    /// [`QUIET_RESCAN`]. Drains pending push events first so slow load
    /// sampling intervals do not delay port updates.
    fn current(&self, link: &crate::system_load::bedside::Link, now: Instant) -> bool {
        use crate::system_load::bedside::Changed;
        if !link.has_events() {
            return false;
        }
        link.drain_events();
        self.at.is_some_and(|(id, changes, at)| {
            id == link.id()
                && changes == link.changes(Changed::Listening)
                && now.saturating_duration_since(at) < QUIET_RESCAN
        })
    }

    /// What a scan starting `now` will have seen: the link identity and
    /// count are read before it, so an event or reconnect during the scan
    /// asks again.
    fn before(link: &crate::system_load::bedside::Link, now: Instant) -> (u64, u64, Instant) {
        link.drain_events();
        (
            link.id(),
            link.changes(crate::system_load::bedside::Changed::Listening),
            now,
        )
    }
}

/// `host`'s bedside connection, when its daemon lists listening sockets;
/// on the `first` scan, waiting a moment for the system-load worker to
/// open it. Never for a Windows host.
#[cfg(feature = "bedside")]
fn bedside_link(
    host: &Host,
    windows: bool,
    first: bool,
) -> Option<std::sync::Arc<crate::system_load::bedside::Link>> {
    use crate::system_load::bedside::{await_link, link};
    if windows || !bedside::candidate(host) || crate::demo::active() {
        return None;
    }
    let link = if first {
        await_link(host, LINK_WAIT)
    } else {
        link(host)
    };
    link.filter(|link| bedside::serves(link))
}

/// One scan of `host` from its bedside daemon. The environments that name
/// listeners' panes are read in this process for this machine, and in the
/// host's shell, opened when there is none, for an SSH host.
#[cfg(feature = "bedside")]
fn scan_bedside(
    host: &Host,
    link: &crate::system_load::bedside::Link,
    scanner: &mut Option<Scanner>,
) -> Result<Scan> {
    let text = bedside::sample(link, |pids, args| {
        #[cfg(unix)]
        if *host == Host::Local {
            return Ok(local::processes(pids, args));
        }
        if !matches!(scanner, Some(Scanner::Shell(_))) {
            *scanner = Some(open(host, false)?);
        }
        match scanner {
            Some(Scanner::Shell(shell)) => {
                let read = environments(shell, pids, args);
                if read.is_err() {
                    // A failed step leaves the shell unusable.
                    *scanner = None;
                }
                read
            }
            // A host whose environments no shell here can read (a Windows
            // one, which bedside_link turns away) names no workspaces.
            _ => Ok(HashMap::new()),
        }
    })?;
    parse(&text)
}

/// One host's latest scan.
#[derive(Default)]
struct Reading {
    scan: Scan,
    /// Where the host's ports open, which follows from the host alone.
    origin: Origin,
    /// Why the latest scan failed, as last logged; the last good ports stay
    /// shown.
    error: Option<String>,
}

impl Reading {
    /// Whether anything shown changed.
    fn apply(&mut self, result: &Result<Scan>) -> bool {
        match result {
            Ok(scan) => {
                self.error = None;
                if *scan == self.scan {
                    return false;
                }
                self.scan = scan.clone();
                true
            }
            Err(error) => {
                // The display boundary: the cause says what went wrong.
                let text = crate::i18n::errors::with_causes(error);
                // Nothing shown changes; the reason is logged once, not every retry.
                if self.error.as_deref() != Some(text.as_str()) {
                    tracing::warn!(category = "listening-ports", error = ?error, "could not scan listening ports");
                    self.error = Some(text);
                }
                false
            }
        }
    }
}

#[derive(Default)]
struct Monitor {
    /// None once its thread could not start.
    worker: Option<Reader<Scan>>,
    reading: Reading,
}

/// One workspace's ports and where a browser finds them.
#[derive(Clone, Copy)]
pub(crate) struct Listed<'a> {
    pub ports: &'a [Port],
    pub origin: &'a Origin,
}

/// Every scanned host's listening ports, keyed by host.
#[derive(Default)]
pub(crate) struct ListeningPorts {
    /// This computer's herdr-core terminals' ports, by workspace.
    core: core::Placed,
    monitors: HashMap<Host, Monitor>,
}

impl ListeningPorts {
    /// The ports `workspace` of `daemon` listens on, lowest first, and where
    /// they open; None while it listens on none.
    ///
    /// A workspace whose Herdr panes listen on none lists what its
    /// herdr-core terminals on this computer listen on instead.
    pub fn get(&self, daemon: &Daemon, workspace: &str) -> Option<Listed<'_>> {
        let reading = &self.monitors.get(&daemon.host)?.reading;
        let herdr = reading.scan.ports.iter().find_map(|(owner, ports)| {
            (owner.workspace == workspace && daemon.owns(&owner.socket) && !ports.is_empty())
                .then_some(Listed {
                    ports,
                    origin: &reading.origin,
                })
        });
        herdr.or_else(|| self.core_ports(&daemon.scope()?, workspace))
    }

    /// The workspace of `daemon` whose pane started the listening process
    /// `pid`, as the latest scan of its host found it.
    pub fn workspace_of(&self, daemon: &Daemon, pid: u32) -> Option<&str> {
        let owner = self.monitors.get(&daemon.host)?.reading.scan.pids.get(&pid);
        match owner {
            Some(owner) => daemon
                .owns(&owner.socket)
                .then_some(owner.workspace.as_str()),
            // Started in a herdr-core terminal of this computer: the
            // workspace whose tab shows it.
            None if daemon.host == Host::Local => self.core_workspace_of(daemon, pid),
            None => None,
        }
    }

    /// Whether a port listed on `key`'s host still tunnels to exactly `key`.
    /// A server that moved to another address on the same number no longer
    /// does, so its old tunnel goes rather than lingering without a close
    /// button beside the new one.
    pub fn tunnels_to(&self, key: &Key) -> bool {
        let Some(monitor) = self.monitors.get(&Host::Ssh(key.target.clone())) else {
            return false;
        };
        let reading = &monitor.reading;
        reading
            .scan
            .ports
            .values()
            .flatten()
            .any(|port| matches!(port.link(&reading.origin), Some(Link::Tunnel(listed)) if listed == *key))
    }

    /// Shows `scan` for `host` as if a scan had found it, with no worker.
    #[cfg(test)]
    pub(crate) fn seed(&mut self, host: Host, scan: Scan) {
        let reading = Reading {
            origin: Origin::new(&host),
            scan,
            error: None,
        };
        self.monitors.insert(
            host,
            Monitor {
                worker: None,
                reading,
            },
        );
    }

    /// Scans exactly `hosts` (at most [`HOST_LIMIT`]): starts workers for new
    /// ones, stops and forgets the rest, and takes finished scans. Returns
    /// whether anything shown changed.
    pub fn poll(&mut self, hosts: impl IntoIterator<Item = Host>) -> bool {
        let mut wanted: Vec<Host> = Vec::new();
        for host in hosts {
            if wanted.len() == HOST_LIMIT {
                break;
            }
            // Several sessions on one machine share its scan.
            if !wanted.contains(&host) {
                wanted.push(host);
            }
        }
        let mut changed = false;
        self.monitors.retain(|host, monitor| {
            let keep = wanted.contains(host);
            changed |= !keep && !monitor.reading.scan.ports.is_empty();
            keep
        });
        for host in wanted {
            self.monitors
                .entry(host)
                .or_insert_with_key(|host| Monitor {
                    worker: spawn(host.clone()),
                    reading: Reading {
                        origin: Origin::new(host),
                        ..Reading::default()
                    },
                });
        }
        for monitor in self.monitors.values_mut() {
            while let Some(worker) = &monitor.worker {
                match worker.try_recv() {
                    Ok(result) => changed |= monitor.reading.apply(&result),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => monitor.worker = None,
                }
            }
        }
        changed
    }
}
