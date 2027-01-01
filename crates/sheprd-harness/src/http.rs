//! The HTTP client every request shares.

use std::{io::Read, time::Duration};

use serde_json::Value;

use crate::{Error, Result};

/// The largest body read whole, such as a token or an error.
const BODY_LIMIT: u64 = 1024 * 1024;

/// An agent that leaves statuses to the caller and follows no redirect.
/// `timeout` bounds a whole call; a stream passes `None` and is bounded by
/// how long it waits for the response to start instead.
pub(crate) fn agent(timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(timeout)
        .timeout_recv_response(Some(Duration::from_secs(120)))
        .max_redirects(0)
        .http_status_as_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// Reads a whole body, refusing one over [`BODY_LIMIT`].
pub(crate) fn body(response: &mut ureq::http::Response<ureq::Body>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(BODY_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > BODY_LIMIT {
        return Err(Error::TooLarge);
    }
    Ok(bytes)
}

/// The error a failed response describes: OpenAI's `{"error": {...}}`, an
/// OAuth `{"error": "...", "error_description": ...}`, or `{"detail": ...}`.
pub(crate) fn failure(status: u16, body: &[u8]) -> Error {
    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    let (code, message) = match value.get("error") {
        Some(Value::Object(error)) => (text(error.get("code")), text(error.get("message"))),
        Some(Value::String(code)) => (Some(code.clone()), text(value.get("error_description"))),
        _ => (None, text(value.get("detail"))),
    };
    if code.as_deref() == Some("subscription_sharing_usage_limit_exceeded") {
        return Error::UsageLimit;
    }
    Error::Status {
        status,
        code,
        message,
    }
}
