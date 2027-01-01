//! The state a test puts into a `CoreTerminals` that no core answers, so a
//! tab or a checkout reads as one the hub had already filled.

use super::{CoreTerminals, Host, Panes, Scope, TabId, TabPanes, TerminalInfo};
use super::{Purpose, Spawn};

impl CoreTerminals {
    pub(crate) fn set_shown_for_test(&mut self, tab: TabId, terminal: sheprd_backend::TerminalId) {
        self.shown = Some((tab, terminal));
    }

    /// Shows `panes` as `tab`, a mirror when `observe`, with what herdr-core
    /// reports of `infos`, as a restored tab and a finished list would.
    pub(crate) fn show_for_test(
        &mut self,
        tab: TabId,
        panes: Panes,
        observe: bool,
        infos: Vec<TerminalInfo>,
    ) {
        self.show_on_for_test(tab, Host::Local, panes, observe, infos);
    }

    /// Shows `panes` as `tab` belonging to `host` (local or remote).
    pub(crate) fn show_on_for_test(
        &mut self,
        tab: TabId,
        host: Host,
        panes: Panes,
        observe: bool,
        infos: Vec<TerminalInfo>,
    ) {
        let mut shown = TabPanes::new(host, panes, observe);
        for info in infos {
            self.infos.insert(info);
        }
        shown.keep_root(&self.infos);
        self.tabs.insert(tab, shown);
    }

    /// Takes `identity` as what Git answered for the folder `cwd`.
    pub(crate) fn seed_checkout_for_test(
        &mut self,
        cwd: &str,
        identity: Option<sheprd_vcs::git::Identity>,
    ) {
        self.checkouts.seed(cwd, identity);
    }

    /// The latest terminal waiting to start, as no core answers in tests.
    pub(crate) fn last_wanted_for_test(&self) -> Option<(&Purpose, &Spawn)> {
        let wanted = self.wanted.back()?;
        Some((&wanted.purpose, &wanted.spawn))
    }

    /// Places `tab` in `workspace` of `scope`, as showing the workspace does.
    pub(crate) fn place_for_test(&mut self, tab: TabId, scope: Scope, workspace: &str) {
        if let Some(shown) = self.tabs.get_mut(&tab) {
            shown.workspace = Some((scope, workspace.to_owned()));
        }
    }

    /// Marks tmux as available or unavailable on `host` for tests.
    pub(crate) fn set_tmux_available_for_test(&mut self, host: &Host, available: bool) {
        if let Some(infos) = self.infos_of_mut(host) {
            infos.set_tmux_available_for_test(available);
        }
    }

    /// Asks `tmux` for what runs on `host`, in place of the real one there.
    #[cfg(all(unix, feature = "tmux"))]
    pub(crate) fn set_tmux_for_test(&mut self, host: &Host, tmux: sheprd_tmux::Tmux) {
        if let Some(infos) = self.infos_of_mut(host) {
            infos.set_tmux_for_test(tmux);
        }
    }

    /// Leaves queued spawns in `wanted` instead of launching real backend
    /// processes (such as local tmux) during unit tests.
    pub(crate) fn pause_spawns_for_test(&mut self) {
        self.pause_spawns = true;
    }

    /// Drives one inventory poll cycle for tests.
    pub(crate) fn poll_infos_for_test(
        &mut self,
        now: std::time::Instant,
        tmux_preferred: bool,
    ) -> bool {
        self.poll_infos(now, tmux_preferred)
    }
}

impl crate::SheprdWindow {
    /// Ensures `host`'s core entry exists so tests can seed per-host state.
    pub(crate) fn ensure_core_host_for_test(&mut self, host: &Host) {
        let _ = self.core_hub(host);
    }

    /// Connects a stand-in `herdr-core` on `host` for tests.
    #[cfg(unix)]
    #[allow(clippy::unwrap_used)]
    pub(crate) fn connect_idle_core_for_test(&mut self, host: &Host, dir: &std::path::Path) {
        let core = idle_core(dir);
        self.core_hub(host).unwrap().adopt(core);
    }

    /// [`Self::connect_idle_core_for_test`] with a core that refuses requests.
    #[cfg(all(unix, feature = "tmux"))]
    #[allow(clippy::unwrap_used)]
    pub(crate) fn connect_refusing_core_for_test(&mut self, host: &Host, dir: &std::path::Path) {
        let core = refusing_core(dir);
        self.core_hub(host).unwrap().adopt(core);
    }

    /// [`Self::connect_idle_core_for_test`] with a core that answers a request
    /// as `answers` says.
    #[cfg(unix)]
    #[allow(clippy::unwrap_used)]
    pub(crate) fn connect_answering_core_for_test(
        &mut self,
        host: &Host,
        dir: &std::path::Path,
        answers: impl FnMut(&serde_json::Value) -> Option<serde_json::Value> + Send + 'static,
    ) {
        let core = stand_in_core(dir, Some(Box::new(answers)));
        self.core_hub(host).unwrap().adopt(core);
    }
}

/// A link to a stand-in core on a Unix socket in `dir`: it answers the
/// handshake and then stays connected, answering nothing more, for tests
/// that need a `CoreBackend` but no terminals.
#[cfg(unix)]
pub(crate) fn idle_core(dir: &std::path::Path) -> sheprd_core_client::CoreBackend {
    stand_in_core(dir, None)
}

/// [`idle_core`] that refuses each request at once, so nothing waits for it.
#[cfg(all(unix, feature = "tmux"))]
fn refusing_core(dir: &std::path::Path) -> sheprd_core_client::CoreBackend {
    stand_in_core(dir, Some(Box::new(|_| None)))
}

/// What a stand-in core answers to a request, `None` to refuse it.
#[cfg(unix)]
type Answers = Box<dyn FnMut(&serde_json::Value) -> Option<serde_json::Value> + Send>;

/// Reads one request of the framed link, `[channel][kind][length][payload]`,
/// and answers it. An error is the client hanging up.
#[cfg(unix)]
fn answer_next(
    stream: &mut std::os::unix::net::UnixStream,
    answers: &mut Answers,
) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let mut header = [0; 9];
    stream.read_exact(&mut header)?;
    let [.., a, b, c, d] = header;
    let mut payload = vec![0; u32::from_le_bytes([a, b, c, d]) as usize];
    stream.read_exact(&mut payload)?;
    let request: serde_json::Value = serde_json::from_slice(&payload)?;
    let mut reply = serde_json::json!({"jsonrpc": "2.0", "id": request["id"]});
    match answers(&request) {
        Some(result) => reply["result"] = result,
        None => {
            reply["error"] = serde_json::json!({"code": -32000, "message": "refused by the test"});
        }
    }
    let reply = serde_json::to_vec(&reply)?;
    let mut frame = vec![0; 5];
    frame.extend(u32::try_from(reply.len()).unwrap_or(0).to_le_bytes());
    frame.extend(reply);
    stream.write_all(&frame)
}

#[cfg(unix)]
#[allow(clippy::unwrap_used)]
fn stand_in_core(
    dir: &std::path::Path,
    mut answers: Option<Answers>,
) -> sheprd_core_client::CoreBackend {
    use std::io::{Read, Write};
    let socket = dir.join("core.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut byte = [0];
        while stream.read(&mut byte).is_ok_and(|read| read == 1) && byte[0] != b'\n' {}
        let methods: Vec<_> = sheprd_core_client::Method::ALL
            .iter()
            .map(|method| method.as_str())
            .collect();
        let reply = serde_json::json!({"jsonrpc": "2.0", "id": 0, "result": {
            "generation": 1, "version": "0.1.22", "framed": true, "features": [],
            "core": {"id": "c0ffee", "name": "box"}, "methods": methods}});
        let mut line = serde_json::to_vec(&reply).unwrap();
        line.push(b'\n');
        stream.write_all(&line).unwrap();
        if let Some(answers) = &mut answers {
            while answer_next(&mut stream, answers).is_ok() {}
        }
        // Held open until the client hangs up.
        let mut rest = [0; 256];
        while stream.read(&mut rest).is_ok_and(|read| read > 0) {}
    });
    let endpoint = sheprd_core_client::Endpoint {
        socket,
        session: "test".into(),
    };
    let core = sheprd_core_client::Core::connect(&endpoint).unwrap();
    sheprd_core_client::CoreBackend::new(core, 100)
}
