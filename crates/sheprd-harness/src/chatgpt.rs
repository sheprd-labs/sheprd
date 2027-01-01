//! "Sign in with ChatGPT": OpenAI's sign-in that lets an open-source app use
//! a person's ChatGPT plan through the public API. Sheprd signs in itself, in
//! the browser, and never reads another program's saved sign-in.
//!
//! Two things are kept. The registration (this computer's host ID and the app
//! ID OpenAI issued) is not secret and outlives signing out. The tokens are
//! secret and go to the system keyring, or a private file where there is none.

mod signin;
mod tokens;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sheprd_credentials::Store;

pub use signin::SignIn;
use tokens::Tokens;

use crate::{Error, Result, http};

/// OpenAI's sign-in service.
pub const AUTH: &str = "https://auth.openai.com";
/// The audience every token is for.
pub(crate) const RESOURCE: &str = "https://api.openai.com/v1";
/// The scope without which a sign-in cannot use the plan.
pub(crate) const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
/// Refresh this long before the access token expires.
const MARGIN: Duration = Duration::from_secs(5 * 60);

const REGISTRATION: &str = "chatgpt.json";
const LOCK: &str = "chatgpt.lock";

/// What `sheprd-acp chatgpt status` shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The account's email, from its ID token.
    pub email: Option<String>,
    /// Whether the sign-in may use the plan.
    pub plan_usage: bool,
    /// When the access token expires, in seconds since the epoch.
    pub expires_at: u64,
}

/// This computer's registration with OpenAI.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
struct Registration {
    /// A stable, opaque ID for this computer.
    host_id: String,
    /// The app ID OpenAI issued on the first sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_id: Option<String>,
}

/// The ChatGPT sign-in kept in a directory and a credential store.
#[derive(Clone, Debug)]
pub struct Account {
    dir: PathBuf,
    store: Store,
    auth: String,
    agent: ureq::Agent,
}

impl Account {
    /// The sign-in in Sheprd's configuration directory, in the store a
    /// release build keeps secrets in.
    pub fn open() -> Result<Self> {
        Ok(Self::at(
            sheprd_client::local_path::config_dir()?,
            Store::for_policy(false),
            AUTH,
        ))
    }

    /// The sign-in in `dir` and `store`, signing in at `auth`.
    pub fn at(dir: PathBuf, store: Store, auth: &str) -> Self {
        Self {
            dir,
            store,
            auth: auth.trim_end_matches('/').to_owned(),
            agent: http::agent(Some(Duration::from_secs(30))),
        }
    }

    /// What is known about the sign-in, or `None` when signed out.
    pub fn status(&self) -> Result<Option<Status>> {
        Ok(self.tokens()?.map(|tokens| Status {
            email: tokens.email(),
            plan_usage: tokens.allows_plan(),
            expires_at: tokens.expires_at,
        }))
    }

    /// A current access token, refreshed first when it is about to expire.
    pub fn bearer(&self) -> Result<SecretString> {
        let tokens = self.tokens()?.ok_or(Error::SignedOut)?;
        if !tokens.allows_plan() {
            return Err(Error::NoPlanUsage);
        }
        if !tokens.expires_within(now(), MARGIN) {
            return Ok(tokens.access);
        }
        self.refresh_if(|tokens| tokens.expires_within(now(), MARGIN))
    }

    /// A fresh access token, as after the service refused the last one.
    pub fn refresh(&self) -> Result<SecretString> {
        let before = self.tokens()?.ok_or(Error::SignedOut)?.access;
        self.refresh_if(|tokens| tokens.access.expose_secret() == before.expose_secret())
    }

    /// Refreshes under a lock shared with every other Sheprd process, since
    /// a refresh token works once: after the lock, the tokens are read again
    /// and kept when another process already refreshed them.
    fn refresh_if(&self, stale: impl Fn(&Tokens) -> bool) -> Result<SecretString> {
        let _lock = self.lock()?;
        let tokens = self.tokens()?.ok_or(Error::SignedOut)?;
        if !stale(&tokens) {
            return Ok(tokens.access);
        }
        let client_id = self.registration()?.client_id.ok_or(Error::SignedOut)?;
        match tokens::refresh(&self.agent, &self.auth, &client_id, &tokens) {
            Ok(fresh) => {
                self.save_tokens(Some(&fresh))?;
                Ok(fresh.access)
            }
            Err(error) if tokens::is_terminal(&error) => {
                self.save_tokens(None)?;
                Err(Error::Expired)
            }
            Err(error) => Err(error),
        }
    }

    /// Signs out: asks OpenAI to end the sign-in, then forgets the tokens
    /// whatever it answered. The registration stays for the next sign-in.
    /// `false` when there was nothing to sign out of.
    pub fn sign_out(&self) -> Result<bool> {
        let _lock = self.lock()?;
        let Some(tokens) = self.tokens()? else {
            return Ok(false);
        };
        if let Some(client_id) = self.registration()?.client_id {
            // A sign-out that cannot reach OpenAI still forgets the tokens.
            let _ = tokens::revoke(&self.agent, &self.auth, &client_id, &tokens);
        }
        self.save_tokens(None)?;
        Ok(true)
    }

    fn tokens(&self) -> Result<Option<Tokens>> {
        sheprd_credentials::read_entry(self.store, &tokens::ENTRY, &self.dir)?
            .map(|secret| Tokens::decode(&secret))
            .transpose()
    }

    fn save_tokens(&self, tokens: Option<&Tokens>) -> Result<()> {
        let secret = tokens.map(Tokens::encode).transpose()?;
        sheprd_credentials::save_entry(self.store, &tokens::ENTRY, &self.dir, secret.as_ref())
    }

    fn registration(&self) -> Result<Registration> {
        match fs::read(self.dir.join(REGISTRATION)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Registration::default())
            }
            Err(source) => Err(Error::File {
                path: self.dir.join(REGISTRATION),
                source,
            }),
        }
    }

    /// The registration, with a host ID made and saved the first time.
    fn registered(&self) -> Result<Registration> {
        let mut registration = self.registration()?;
        if registration.host_id.is_empty() {
            registration.host_id = format!("urn:uuid:{}", uuid::Uuid::new_v4());
            self.save_registration(&registration)?;
        }
        Ok(registration)
    }

    fn save_registration(&self, registration: &Registration) -> Result<()> {
        write_private(
            &self.dir.join(REGISTRATION),
            &serde_json::to_vec_pretty(registration)?,
        )
    }

    fn lock(&self) -> Result<fs::File> {
        fs::create_dir_all(&self.dir)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(LOCK))?;
        file.lock()?;
        Ok(file)
    }
}

/// Writes `bytes` to `path` through a temporary file, readable only by
/// this user.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or_else(|| Error::File {
        path: path.to_owned(),
        source: std::io::ErrorKind::InvalidInput.into(),
    })?;
    fs::create_dir_all(dir)?;
    let temporary = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(&temporary)?, bytes)?;
    fs::rename(&temporary, path)?;
    Ok(())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// A signed-in account for tests elsewhere in the crate.
#[cfg(test)]
impl Account {
    pub(crate) fn seed(&self, access: &str, expires_at: u64, scope: &str) -> Result<()> {
        let tokens = Tokens {
            access: access.to_owned().into(),
            refresh: "refresh-1".to_owned().into(),
            id_token: None,
            expires_at,
            scope: scope.to_owned(),
        };
        self.save_tokens(Some(&tokens))?;
        let mut registration = self.registered()?;
        registration.client_id = Some("oaiapp_1".into());
        self.save_registration(&registration)
    }

    pub(crate) fn now() -> u64 {
        now()
    }
}

#[cfg(test)]
mod tests;
