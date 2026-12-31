//! Sheprd's built-in agent (`sheprd-harness`): a chat that talks to the model
//! service directly, with Sheprd's own tools, signed in with ChatGPT.
//!
//! `builtin` starts a chat with it, the way any agent starts; the chat runs
//! `builtin serve`, which speaks ACP on stdio, so the session cannot tell it
//! from an agent's own ACP server. `login`, `status` and `logout` manage the
//! ChatGPT sign-in.

mod host;
mod serve;

use std::{ffi::OsString, time::Duration};

use anyhow::{Context, Result};
use sheprd_harness::chatgpt::Account;

use crate::cli::Error;

/// The name the chat shows.
const NAME: &str = "Sheprd";
/// How long `login` waits for the browser.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Start a chat with the built-in agent in this terminal.
    Chat {
        model: Option<String>,
        headless: bool,
    },
    /// Speak ACP on stdio, as the chat's agent.
    Serve {
        model: Option<String>,
    },
    Login,
    Status {
        json: bool,
    },
    Logout,
}

pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Result<Command, Error> {
    let mut first = args.next();
    let action = match first.as_deref() {
        Some(action @ ("serve" | "login" | "status" | "logout")) => {
            let action = action.to_owned();
            first = args.next();
            action
        }
        _ => String::new(),
    };
    let (mut model, mut headless, mut json) = (None, false, false);
    while let Some(arg) = first.take().or_else(|| args.next()) {
        match arg.as_str() {
            "--model" if matches!(action.as_str(), "" | "serve") => {
                model = Some(args.next().ok_or(Error::MissingValue("--model MODEL"))?);
            }
            "--headless" if action.is_empty() => headless = true,
            "--json" if action == "status" => json = true,
            _ => return Err(Error::UnknownOption(arg.into())),
        }
    }
    Ok(match action.as_str() {
        "serve" => Command::Serve { model },
        "login" => Command::Login,
        "status" => Command::Status { json },
        "logout" => Command::Logout,
        _ => Command::Chat { model, headless },
    })
}

pub(crate) fn run(command: Command) -> Result<()> {
    match command {
        Command::Chat { model, headless } => chat(model, headless),
        Command::Serve { model } => serve::run(model),
        Command::Login => login(),
        Command::Status { json } => status(json),
        Command::Logout => {
            let account = Account::open()?;
            if account.sign_out()? {
                println!("Signed out of ChatGPT.");
            } else {
                println!("Not signed in to ChatGPT.");
            }
            Ok(())
        }
    }
}

fn chat(model: Option<String>, headless: bool) -> Result<()> {
    let mut args: Vec<OsString> = vec!["builtin".into(), "serve".into()];
    if let Some(model) = model {
        args.extend(["--model".into(), model.into()]);
    }
    let mut options = crate::cli::Options::command(std::env::current_exe()?.into_os_string(), args);
    options.headless = headless;
    options.name = Some(NAME.to_owned());
    crate::app::run(options)
}

fn login() -> Result<()> {
    let account = Account::open()?;
    let sign_in = account
        .sign_in(NAME)
        .context("could not start the ChatGPT sign-in")?;
    println!(
        "Opening the ChatGPT sign-in in your browser. If it does not open, visit:\n\n{}\n",
        sign_in.authorize_url()
    );
    open_browser(sign_in.authorize_url());
    let status = sign_in
        .wait(|| false, LOGIN_TIMEOUT)
        .context("the ChatGPT sign-in did not finish")?;
    let who = status.email.as_deref().unwrap_or("your ChatGPT account");
    if status.plan_usage {
        println!("Signed in as {who}.");
    } else {
        println!(
            "Signed in as {who}, but this account does not allow its plan to be used by other apps."
        );
    }
    Ok(())
}

fn status(json: bool) -> Result<()> {
    let status = Account::open()?.status()?;
    if json {
        let value = match &status {
            Some(status) => serde_json::json!({
                "signedIn": true,
                "email": status.email,
                "planUsage": status.plan_usage,
                "expiresAt": status.expires_at,
            }),
            None => serde_json::json!({"signedIn": false}),
        };
        println!("{value}");
        return Ok(());
    }
    match status {
        Some(status) => {
            let who = status.email.as_deref().unwrap_or("a ChatGPT account");
            let plan = if status.plan_usage {
                "plan usage allowed"
            } else {
                "plan usage not allowed"
            };
            println!("Signed in as {who} ({plan}).");
        }
        None => println!("Not signed in. Run `sheprd-acp builtin login`."),
    }
    Ok(())
}

/// Opens `url` in the default browser, quietly doing nothing where it cannot.
fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let mut command = sheprd_client::new_command("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = sheprd_client::new_command("xdg-open");
    #[cfg(windows)]
    let mut command = {
        let mut command = sheprd_client::new_command("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    let _ = command
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(test)]
mod tests;
