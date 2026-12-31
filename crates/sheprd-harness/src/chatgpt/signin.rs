//! The browser sign-in: an authorization code with PKCE, returned to a
//! loopback listener on `127.0.0.1`, as OpenAI requires for a native app.

use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};

use super::{Account, PLAN_SCOPE, RESOURCE, Status, tokens};
use crate::{Error, Result};

/// The client ID of a first sign-in, before OpenAI issues one.
const DYNAMIC_CLIENT: &str = "dynamic_agent_client";
/// The port OpenAI's examples use; another is taken when it is busy.
const PORT: u16 = 1455;
const PATH: &str = "/auth/callback";
const REQUEST_LIMIT: usize = 16 * 1024;

/// A sign-in waiting for the browser to come back.
pub struct SignIn {
    account: Account,
    listener: TcpListener,
    redirect_uri: String,
    verifier: SecretString,
    state: String,
    saved_client: Option<String>,
    authorize_url: String,
}

impl Account {
    /// Starts a sign-in: listens for the browser's return and makes the
    /// address to open. `app` names Sheprd on OpenAI's consent page.
    pub fn sign_in(&self, app: &str) -> Result<SignIn> {
        let registration = self.registered()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))
            .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))?;
        listener.set_nonblocking(true)?;
        let redirect_uri = format!("http://127.0.0.1:{}{PATH}", listener.local_addr()?.port());
        let verifier = random(32)?;
        let state = random(24)?;
        let nonce = random(24)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let scope = format!("openid profile email offline_access resource.invoke {PLAN_SCOPE}");
        let client = registration.client_id.as_deref().unwrap_or(DYNAMIC_CLIENT);
        let mut query = vec![
            ("client_id", client),
            ("ext_agent_host_id", &registration.host_id),
            ("response_type", "code"),
            ("redirect_uri", &redirect_uri),
            ("scope", &scope),
            ("resource", RESOURCE),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ];
        if registration.client_id.is_none() {
            query.push(("agent_name_hint", app));
        }
        let authorize_url =
            url::Url::parse_with_params(&format!("{}/api/accounts/authorize", self.auth), &query)
                .map_err(|_| Error::Refused("bad sign-in address".into()))?
                .to_string();
        Ok(SignIn {
            account: self.clone(),
            listener,
            redirect_uri,
            verifier: verifier.into(),
            state,
            saved_client: registration.client_id,
            authorize_url,
        })
    }
}

impl SignIn {
    /// The page to open in the browser.
    pub fn authorize_url(&self) -> &str {
        &self.authorize_url
    }

    /// Waits for the browser, checking `cancelled` as it waits, and keeps
    /// the tokens it brings back.
    pub fn wait(self, cancelled: impl Fn() -> bool, timeout: Duration) -> Result<Status> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(Error::TimedOut);
            }
            let mut stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let Some(query) = callback_query(&mut stream) else {
                // A browser asking for something else, such as a favicon.
                let _ = respond(&mut stream, "404 Not Found", "Not found.");
                continue;
            };
            let result = self.finish(&query);
            let page = match &result {
                Ok(status) if status.plan_usage => {
                    "Signed in to ChatGPT. You can close this tab and return to Sheprd."
                }
                Ok(_) => "Signed in, but this ChatGPT account does not allow its plan to be used.",
                Err(_) => "Sign-in failed. Return to Sheprd to try again.",
            };
            let _ = respond(&mut stream, "200 OK", page);
            return result;
        }
    }

    fn finish(&self, query: &[(String, String)]) -> Result<Status> {
        let field = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        if let Some(error) = field("error") {
            return Err(Error::Refused(error.to_owned()));
        }
        if field("state") != Some(self.state.as_str()) {
            return Err(Error::StateMismatch);
        }
        let code = field("code").ok_or_else(|| Error::Refused("no code".into()))?;
        let client_id = match (field("client_id"), &self.saved_client) {
            (Some(issued), Some(saved)) if issued != saved => return Err(Error::ClientMismatch),
            (_, Some(saved)) => saved.clone(),
            (Some(DYNAMIC_CLIENT) | None, None) => {
                return Err(Error::Refused("no app ID was issued".into()));
            }
            (Some(issued), None) => issued.to_owned(),
        };
        let granted = tokens::grant(
            &self.account.agent,
            &self.account.auth,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", code),
                ("code_verifier", self.verifier.expose_secret()),
                ("redirect_uri", &self.redirect_uri),
                ("resource", RESOURCE),
            ],
        )?;
        let tokens = tokens::Tokens::granted(granted, None)?;
        let _lock = self.account.lock()?;
        if self.saved_client.is_none() {
            let mut registration = self.account.registered()?;
            registration.client_id = Some(client_id);
            self.account.save_registration(&registration)?;
        }
        self.account.save_tokens(Some(&tokens))?;
        Ok(Status {
            email: tokens.email(),
            plan_usage: tokens.allows_plan(),
            expires_at: tokens.expires_at,
        })
    }
}

/// The query of a request for the callback path, or `None` for any other.
fn callback_query(stream: &mut TcpStream) -> Option<Vec<(String, String)>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut request = Vec::new();
    let mut buffer = [0; 2048];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut buffer).ok()?;
        if read == 0 || request.len() + read > REQUEST_LIMIT {
            break;
        }
        request.extend_from_slice(&buffer[..read]);
    }
    let line = String::from_utf8_lossy(&request);
    let target = line
        .lines()
        .next()?
        .strip_prefix("GET ")?
        .split(' ')
        .next()?;
    let url = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    (url.path() == PATH).then(|| url.query_pairs().into_owned().collect())
}

fn respond(stream: &mut TcpStream, status: &str, text: &str) -> std::io::Result<()> {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Sheprd</title>\
         <body style=\"font:16px system-ui;margin:4em;text-align:center\"><p>{text}</p>"
    );
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    )
}

fn random(bytes: usize) -> Result<String> {
    let mut buffer = vec![0; bytes];
    getrandom::fill(&mut buffer)?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}
