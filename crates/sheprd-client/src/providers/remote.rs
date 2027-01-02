//! One explicit provider-management grant for an authenticated SSH peer.
//! A saved chat route, a relay pairing, and terminal access grant no rights
//! here. The UI supplies a named target only after the user approves it.

mod peer;
#[cfg(test)]
mod tests;

use std::{
    io::{BufRead, BufReader, Read},
    process::{ChildStdout, Command},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;
use tempfile::NamedTempFile;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{Error, Event, Host, Operation, Request, Snapshot, VERSION, run_inner};
use peer::Peer;

/// Session-only permission to manage a single remote provider profile.
/// Keep it with the approved settings page. All clones share revocation.
#[derive(Clone)]
pub struct ManageProviders(Arc<Grant>);

struct Grant {
    target: String,
    profile: &'static str,
    peer: Peer,
    revoked: AtomicBool,
}

impl ManageProviders {
    /// Call off the UI thread after explicit approval for this exact saved
    /// SSH target. Never pass an arbitrary command or a target from a chat.
    /// Captures the local destination and checked host keys without a login.
    pub fn authorize_ssh(target: &str, profile: &str) -> Result<Self, Error> {
        let profile = match profile {
            "sheprd" => "sheprd",
            "simple" => "simple",
            _ => return Err(Error::RemoteDenied),
        };
        let peer = Peer::inspect(target, || false)?;
        Ok(Self(Arc::new(Grant {
            target: target.to_owned(),
            profile,
            peer,
            revoked: AtomicBool::new(false),
        })))
    }

    pub fn profile(&self) -> &str {
        self.0.profile
    }

    pub fn target(&self) -> &str {
        &self.0.target
    }

    /// Revoke on a host or profile change, disconnect, or page dismissal.
    /// Outstanding operations close their SSH channels and never replay.
    pub fn revoke(&self) {
        self.0.revoked.store(true, Ordering::Release);
    }

    pub(super) fn revoked(&self) -> bool {
        if crate::HostKeys::of(self.target()) != crate::HostKeys::Verify {
            self.revoke();
        }
        self.0.revoked.load(Ordering::Acquire)
    }

    /// Blocking. Only send keys entered explicitly for this host and profile.
    pub fn run(
        &self,
        request: &Request,
        cancelled: &AtomicBool,
        on_event: impl FnMut(Event),
    ) -> Result<Snapshot, Error> {
        self.exchange(request, cancelled, on_event, None)
    }

    /// Use a fresh private callback channel for this manual login only.
    /// Deliver the pasted URL after the login event on this same request.
    pub fn run_with_callback(
        &self,
        request: &Request,
        cancelled: &AtomicBool,
        on_event: impl FnMut(Event),
        callback: &mpsc::Receiver<String>,
    ) -> Result<Snapshot, Error> {
        self.exchange(request, cancelled, on_event, Some(callback))
    }

    fn exchange(
        &self,
        request: &Request,
        cancelled: &AtomicBool,
        on_event: impl FnMut(Event),
        callback: Option<&mpsc::Receiver<String>>,
    ) -> Result<Snapshot, Error> {
        if matches!(request.op, Operation::OauthManual { .. }) && callback.is_none() {
            return Err(Error::Incompatible);
        }
        let result = run_inner(Host::Ssh(self), request, cancelled, on_event, callback);
        // A lost or unauthenticated control channel ends this grant for
        // every clone. A valid remote operation error is still a reply.
        if matches!(
            result,
            Err(Error::Io(_) | Error::Incompatible | Error::RemoteHandshake | Error::Timeout)
        ) {
            self.revoke();
        }
        result
    }

    pub(super) fn prepare(
        &self,
        request: &Request,
        stopped: impl Fn() -> bool,
    ) -> Result<Launch, Error> {
        if request.version != VERSION
            || self.profile() != request.profile
            || !permitted(&request.op)
        {
            return Err(Error::RemoteDenied);
        }
        let peer = Peer::inspect(self.target(), &stopped);
        if stopped() {
            return Err(Error::Cancelled);
        }
        let peer = peer.inspect_err(|_| self.revoke())?;
        if peer != self.0.peer {
            self.revoke();
            return Err(Error::UntrustedHost);
        }
        let expected = Challenge {
            version: VERSION,
            capability: "manage-providers".into(),
            profile: self.profile().into(),
            nonce: Uuid::new_v4().to_string(),
        };
        let (command, pin) = self.0.peer.command(self.0.profile, &expected.nonce)?;
        Ok(Launch {
            command,
            expected: Some(expected),
            _pin: Some(pin),
        })
    }
}

// Enumerate the wire operations. New local capabilities must be reviewed
// before they can be invoked through an execution-host connection.
fn permitted(op: &Operation) -> bool {
    match op {
        Operation::Import { .. } => false,
        Operation::Oauth { draft, .. } => {
            draft.key.is_none() && matches!(draft.kind.as_str(), "github-copilot" | "kimi-code")
        }
        Operation::OauthManual { draft, .. } => draft.key.is_none() && draft.kind == "openai-codex",
        Operation::Snapshot
        | Operation::Local { .. }
        | Operation::Test { .. }
        | Operation::Save { .. }
        | Operation::Refresh { .. }
        | Operation::Enable { .. }
        | Operation::SignOut { .. }
        | Operation::Remove { .. }
        | Operation::Detect { .. }
        | Operation::Select { .. }
        | Operation::Tune { .. }
        | Operation::Model { .. }
        | Operation::Auxiliary { .. } => true,
    }
}

pub(super) fn check_login(op: &Operation, event: &Event) -> Result<(), Error> {
    let Event::Login {
        url,
        code,
        expires_in,
    } = event
    else {
        return Err(Error::Incompatible);
    };
    let valid = match op {
        Operation::OauthManual { .. } => {
            url.starts_with("https://auth.openai.com/oauth/authorize?") && code.is_empty()
        }
        Operation::Oauth { draft, .. } if draft.kind == "github-copilot" => {
            url == "https://github.com/login/device"
                || url.starts_with("https://github.com/login/device?")
        }
        Operation::Oauth { draft, .. } if draft.kind == "kimi-code" => [
            "https://auth.kimi.com/",
            "https://www.kimi.com/",
            "https://kimi.com/",
        ]
        .iter()
        .any(|allowed| url.starts_with(allowed)),
        _ => false,
    };
    if !valid
        || url.len() > 8192
        || url.contains(char::is_whitespace)
        || url.contains(char::is_control)
        || code.len() > 1024
        || code.contains(char::is_control)
        || *expires_in == 0
    {
        return Err(Error::Incompatible);
    }
    Ok(())
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Challenge {
    version: u8,
    capability: String,
    profile: String,
    nonce: String,
}

impl Challenge {
    fn verify(&self, reader: &mut impl BufRead) -> Result<(), Error> {
        const MAX: usize = 512;
        let mut line = Zeroizing::new(Vec::new());
        reader.take(MAX as u64 + 1).read_until(b'\n', &mut line)?;
        if line.len() > MAX || !line.ends_with(b"\n") {
            return Err(Error::RemoteHandshake);
        }
        let reply: Self = serde_json::from_slice(&line).map_err(|_| Error::RemoteHandshake)?;
        if self != &reply {
            return Err(Error::RemoteHandshake);
        }
        Ok(())
    }
}

pub(super) struct Launch {
    pub command: Command,
    expected: Option<Challenge>,
    // The private known_hosts file must outlive the connection.
    _pin: Option<NamedTempFile>,
}

impl Launch {
    pub(super) fn local(command: Command) -> Self {
        Self {
            command,
            expected: None,
            _pin: None,
        }
    }

    /// Keep stdin entirely private until SSH has authenticated the pinned
    /// host and that helper has acknowledged this operation's fresh nonce.
    pub(super) fn ready(
        &mut self,
        stdout: ChildStdout,
        stopped: impl Fn() -> bool,
    ) -> Result<BufReader<ChildStdout>, Error> {
        let mut reader = BufReader::new(stdout);
        let Some(expected) = self.expected.take() else {
            return Ok(reader);
        };
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("provider-peer".into())
            .spawn(move || {
                let result = expected.verify(&mut reader).map(|()| reader);
                let _ = tx.send(result);
            })?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if stopped() {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Error::RemoteHandshake);
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => return Err(Error::RemoteHandshake),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}
