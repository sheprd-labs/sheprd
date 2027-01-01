use std::path::PathBuf;

/// Why the built-in agent could not sign in, reach its model, or run a tool.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not reach the model service")]
    Http(#[from] ureq::Error),
    #[error("input or output failed")]
    Io(#[from] std::io::Error),
    #[error("could not read {path}")]
    File {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("unexpected JSON")]
    Json(#[from] serde_json::Error),
    #[error("could not read or save the sign-in")]
    Credentials(#[from] sheprd_credentials::Error),
    #[error("no configuration directory")]
    ConfigDir(#[from] sheprd_client::local_path::PathError),
    #[error("randomness unavailable")]
    Random(#[from] getrandom::Error),
    #[error("not signed in to ChatGPT")]
    SignedOut,
    /// The browser came back with an error, such as `access_denied`.
    #[error("sign-in refused: {0}")]
    Refused(String),
    /// The callback did not match the sign-in Sheprd started.
    #[error("the browser returned from a different sign-in")]
    StateMismatch,
    #[error("OpenAI issued a different app ID than the one saved")]
    ClientMismatch,
    #[error("the sign-in did not finish in time")]
    TimedOut,
    /// The sign-in is valid but does not allow using the ChatGPT plan.
    #[error("this ChatGPT sign-in does not allow plan usage")]
    NoPlanUsage,
    /// The refresh token is gone for good; signing in again is the fix.
    #[error("the ChatGPT sign-in expired; sign in again")]
    Expired,
    #[error("the ChatGPT plan's usage limit is reached")]
    UsageLimit,
    /// A status the service gave, with its code and message when it sent them.
    #[error("the model service answered {status}{}", describe(.code, .message))]
    Status {
        status: u16,
        code: Option<String>,
        message: Option<String>,
    },
    /// The model ended the response with a failure.
    #[error("the model failed{}", describe(.code, .message))]
    Failed {
        code: Option<String>,
        message: Option<String>,
    },
    #[error("the model's reply ended early")]
    Interrupted,
    #[error("a response was larger than allowed")]
    TooLarge,
    #[error("cancelled")]
    Cancelled,
}

fn describe(code: &Option<String>, message: &Option<String>) -> String {
    match (code, message) {
        (_, Some(message)) => format!(": {message}"),
        (Some(code), None) => format!(" ({code})"),
        (None, None) => String::new(),
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
