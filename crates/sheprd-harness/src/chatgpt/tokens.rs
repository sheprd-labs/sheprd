//! The tokens of a ChatGPT sign-in: how they are kept, refreshed and revoked.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sheprd_credentials::Entry;

use super::{PLAN_SCOPE, RESOURCE, now};
use crate::{Error, Result, http};

/// Where the tokens are kept.
pub(super) const ENTRY: Entry<Error> = Entry {
    service: "Sheprd ChatGPT",
    account: "chatgpt",
    label: "Sheprd: ChatGPT sign-in",
    file: c"chatgpt-tokens",
    validate: |secret| {
        if secret.expose_secret().len() <= sheprd_credentials::LIMIT {
            Ok(())
        } else {
            Err(Error::TooLarge)
        }
    },
};

/// Refresh errors after which the refresh token never works again.
const TERMINAL: &[&str] = &[
    "invalid_grant",
    "invalid_refresh_token",
    "token_expired",
    "refresh_token_expired",
    "refresh_token_invalidated",
    "refresh_token_reused",
];

pub(super) struct Tokens {
    pub access: SecretString,
    pub refresh: SecretString,
    pub id_token: Option<String>,
    /// Seconds since the epoch.
    pub expires_at: u64,
    pub scope: String,
}

/// How the tokens are written, only ever inside a [`SecretString`].
#[derive(Deserialize, Serialize)]
struct Saved {
    access_token: String,
    refresh_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token: Option<String>,
    expires_at: u64,
    #[serde(default)]
    scope: String,
}

/// A token endpoint's answer.
#[derive(Deserialize)]
pub(super) struct Granted {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    expires_in: u64,
    #[serde(default)]
    scope: Option<String>,
}

impl Tokens {
    pub(super) fn decode(secret: &SecretString) -> Result<Self> {
        let saved: Saved = serde_json::from_str(secret.expose_secret())?;
        Ok(Self {
            access: saved.access_token.into(),
            refresh: saved.refresh_token.into(),
            id_token: saved.id_token,
            expires_at: saved.expires_at,
            scope: saved.scope,
        })
    }

    pub(super) fn encode(&self) -> Result<SecretString> {
        let saved = Saved {
            access_token: self.access.expose_secret().to_owned(),
            refresh_token: self.refresh.expose_secret().to_owned(),
            id_token: self.id_token.clone(),
            expires_at: self.expires_at,
            scope: self.scope.clone(),
        };
        Ok(serde_json::to_string(&saved)?.into())
    }

    /// New tokens from a grant. A refresh that leaves out a field keeps the
    /// one it replaces.
    pub(super) fn granted(granted: Granted, previous: Option<&Self>) -> Result<Self> {
        let refresh = granted
            .refresh_token
            .map(SecretString::from)
            .or_else(|| previous.map(|tokens| tokens.refresh.clone()))
            .ok_or(Error::SignedOut)?;
        Ok(Self {
            access: granted.access_token.into(),
            refresh,
            id_token: granted
                .id_token
                .or_else(|| previous.and_then(|tokens| tokens.id_token.clone())),
            expires_at: now().saturating_add(granted.expires_in),
            scope: granted
                .scope
                .or_else(|| previous.map(|tokens| tokens.scope.clone()))
                .unwrap_or_default(),
        })
    }

    pub(super) fn allows_plan(&self) -> bool {
        self.scope
            .split_whitespace()
            .any(|scope| scope == PLAN_SCOPE)
    }

    pub(super) fn expires_within(&self, now: u64, margin: Duration) -> bool {
        self.expires_at <= now.saturating_add(margin.as_secs())
    }

    /// The email in the ID token, read for display only.
    pub(super) fn email(&self) -> Option<String> {
        let payload = self.id_token.as_deref()?.split('.').nth(1)?;
        let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
        claims.get("email")?.as_str().map(str::to_owned)
    }
}

/// Exchanges a refresh token. The answer carries a new refresh token, which
/// replaces the old one.
pub(super) fn refresh(
    agent: &ureq::Agent,
    auth: &str,
    client_id: &str,
    tokens: &Tokens,
) -> Result<Tokens> {
    let granted = grant(
        agent,
        auth,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", tokens.refresh.expose_secret()),
            ("resource", RESOURCE),
        ],
    )?;
    Tokens::granted(granted, Some(tokens))
}

/// Posts a grant to the token endpoint.
pub(super) fn grant(agent: &ureq::Agent, auth: &str, form: &[(&str, &str)]) -> Result<Granted> {
    let mut response = agent
        .post(format!("{auth}/api/accounts/oauth/token"))
        .send_form(form.iter().copied())?;
    let status = response.status().as_u16();
    let body = http::body(&mut response)?;
    if status != 200 {
        return Err(http::failure(status, &body));
    }
    Ok(serde_json::from_slice(&body)?)
}

/// Whether a refresh failed for good, so the person must sign in again.
pub(super) fn is_terminal(error: &Error) -> bool {
    matches!(error, Error::Status { code: Some(code), .. } if TERMINAL.contains(&code.as_str()))
}

/// Asks OpenAI to end the sign-in. `true` once it confirmed.
pub(super) fn revoke(
    agent: &ureq::Agent,
    auth: &str,
    client_id: &str,
    tokens: &Tokens,
) -> Result<bool> {
    let mut response = agent
        .get(format!("{auth}/.well-known/openid-configuration"))
        .call()?;
    let body = http::body(&mut response)?;
    let configuration: Value = serde_json::from_slice(&body)?;
    let Some(endpoint) = configuration
        .get("revocation_endpoint")
        .and_then(Value::as_str)
        .filter(|endpoint| endpoint.starts_with(auth))
    else {
        return Ok(false);
    };
    let response = agent.post(endpoint).send_form([
        ("token", tokens.refresh.expose_secret()),
        ("token_type_hint", "refresh_token"),
        ("client_id", client_id),
    ])?;
    Ok(response.status().as_u16() == 200)
}
