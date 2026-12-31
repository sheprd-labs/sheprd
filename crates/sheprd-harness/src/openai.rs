//! OpenAI's public Responses API, billed to a ChatGPT plan through "Sign in
//! with ChatGPT". Requests are never stored (`store: false`) and always
//! streamed, as plan usage requires.

mod body;
mod stream;

use std::{
    collections::BTreeSet,
    io::BufReader,
    sync::{Mutex, PoisonError, atomic::AtomicBool},
    time::Duration,
};

use secrecy::ExposeSecret;
use serde_json::Value;

use crate::{Error, Event, Model, Request, Result, Usage, chatgpt::Account, http};

/// Where requests go: the public API, never ChatGPT's own backend.
pub const API: &str = "https://api.openai.com/v1";

/// A model the account can use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

/// The Responses API, as the signed-in account.
pub struct Responses {
    account: Account,
    base: String,
    stream: ureq::Agent,
    short: ureq::Agent,
    /// Top-level request fields the service refused as unsupported, left out
    /// from then on.
    dropped: Mutex<BTreeSet<String>>,
}

impl Responses {
    pub fn new(account: Account) -> Self {
        Self::with_base(account, API)
    }

    /// The same, at another address, for a test server.
    pub fn with_base(account: Account, base: &str) -> Self {
        Self {
            account,
            base: base.trim_end_matches('/').to_owned(),
            stream: http::agent(None),
            short: http::agent(Some(Duration::from_secs(30))),
            dropped: Mutex::default(),
        }
    }

    pub fn account(&self) -> &Account {
        &self.account
    }

    /// The models the account can choose, in the service's order.
    pub fn models(&self) -> Result<Vec<ModelInfo>> {
        let bearer = self.account.bearer()?;
        let mut response = self
            .short
            .get(format!("{}/models", self.base))
            .header(
                "Authorization",
                format!("Bearer {}", bearer.expose_secret()),
            )
            .call()?;
        let status = response.status().as_u16();
        let body = http::body(&mut response)?;
        if status != 200 {
            return Err(http::failure(status, &body));
        }
        Ok(models(&serde_json::from_slice(&body)?))
    }

    fn post(&self, body: &Value, retried: bool) -> Result<ureq::http::Response<ureq::Body>> {
        let bearer = if retried {
            self.account.refresh()?
        } else {
            self.account.bearer()?
        };
        let response = self
            .stream
            .post(format!("{}/responses", self.base))
            .header(
                "Authorization",
                format!("Bearer {}", bearer.expose_secret()),
            )
            .header("Accept", "text/event-stream")
            .header("Content-Type", "application/json")
            .send(&serde_json::to_vec(body)?)?;
        Ok(response)
    }
}

impl Model for Responses {
    fn respond(
        &self,
        request: &Request<'_>,
        cancel: &AtomicBool,
        on: &mut dyn FnMut(Event<'_>),
    ) -> Result<Usage> {
        let mut refreshed = false;
        loop {
            let body = {
                let dropped = self.dropped.lock().unwrap_or_else(PoisonError::into_inner);
                body::build(request, &dropped)
            };
            let mut response = self.post(&body, refreshed)?;
            let status = response.status().as_u16();
            if status == 200 {
                let reader = BufReader::new(response.into_body().into_reader());
                return stream::read(reader, cancel, on);
            }
            let error = http::failure(status, &http::body(&mut response)?);
            // An access token can lapse between the check and the call.
            if status == 401 && !refreshed {
                refreshed = true;
                continue;
            }
            match unsupported(&error) {
                Some(field) if body::optional(&field) => {
                    let mut dropped = self.dropped.lock().unwrap_or_else(PoisonError::into_inner);
                    if !dropped.insert(field) {
                        return Err(error);
                    }
                }
                _ => return Err(error),
            }
        }
    }
}

/// The request field a capability refusal names, from its message, since the
/// refusal's `param` is not kept by [`http::failure`].
fn unsupported(error: &Error) -> Option<String> {
    let Error::Status {
        status: 400,
        code: Some(code),
        message,
    } = error
    else {
        return None;
    };
    if code != "subscription_sharing_unsupported_capability" {
        return None;
    }
    let message = message.as_deref()?;
    body::OPTIONAL
        .iter()
        .find(|field| message.contains(*field))
        .map(|field| (*field).to_owned())
}

/// The listed models of a `/models` answer: plan usage's `models` with
/// `visibility: "list"`, or the API's usual `data`.
fn models(value: &Value) -> Vec<ModelInfo> {
    if let Some(models) = value.get("models").and_then(Value::as_array) {
        return models
            .iter()
            .filter(|model| model.get("visibility").and_then(Value::as_str) == Some("list"))
            .filter_map(|model| {
                let id = model.get("slug")?.as_str()?.to_owned();
                let name = model
                    .get("display_name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_owned();
                Some(ModelInfo { id, name })
            })
            .collect();
    }
    value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model.get("id")?.as_str()?.to_owned();
            Some(ModelInfo {
                name: id.clone(),
                id,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
