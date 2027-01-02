//! A link that starts the app, handed to a fresh one.
//!
//! With Moonframe, which takes no links among its arguments, every link goes
//! this way. Without it, only a shared session's does, on Windows and Linux:
//! there the browser hands `sheprd://share?link=…` over as a process
//! argument, which other accounts on the computer can list, and the link's
//! fragment is the secret that admits a guest. A link handed to an app
//! already running leaves with the short-lived process that carried it;
//! one that would start the app instead starts a fresh one without
//! arguments, hands the link over its control socket, and exits, so the
//! secret never stays in a long-running process's arguments.

use super::Link;
use std::{
    process::ExitCode,
    time::{Duration, Instant},
};

/// How long a fresh app may take to listen for the link.
const WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(200);

/// Whether `link` should not start the app from the process carrying it.
pub(crate) fn wanted(link: &Link) -> bool {
    matches!(link, Link::Share { .. })
}

/// What starting a fresh app gives: whether it is still running.
pub(crate) trait Started {
    fn running(&mut self) -> bool;
}

impl Started for std::process::Child {
    fn running(&mut self) -> bool {
        matches!(self.try_wait(), Ok(None))
    }
}

/// Starts a fresh app with no arguments.
pub(crate) fn start() -> std::io::Result<std::process::Child> {
    sheprd_client::new_command(std::env::current_exe()?)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
}

/// Hands `link` to a fresh app `start` begins, through `send`. `None` when
/// none could take it, so this process starts the app with it after all.
pub(crate) fn hand_over<S: Started>(
    link: &Link,
    start: impl FnOnce() -> std::io::Result<S>,
    send: impl Fn(&Link) -> crate::Result<String>,
    wait: Duration,
) -> Option<ExitCode> {
    let mut app = match start() {
        Ok(app) => app,
        Err(error) => {
            tracing::warn!(%error, "Could not start the app to hand it a link");
            return None;
        }
    };
    let deadline = Instant::now() + wait;
    loop {
        match send(link) {
            Ok(_) => return Some(ExitCode::SUCCESS),
            Err(crate::Error::Control(crate::control::Error::Unavailable { .. })) => {}
            Err(error) => {
                tracing::warn!(%error, "The app refused a link");
                eprintln!("{error}");
                return Some(ExitCode::from(crate::control::exit_status(&error)));
            }
        }
        if !app.running() || Instant::now() >= deadline {
            tracing::warn!("The app did not take a link in time");
            return None;
        }
        std::thread::sleep(POLL);
    }
}

/// Opens a fresh app with `link`, and returns how that went, or `None` when
/// this process is to open the app with it.
pub(crate) fn start_app(link: &Link) -> Option<ExitCode> {
    let through_new_app = || hand_over(link, start, crate::control::send_link, WAIT);
    if cfg!(feature = "moonframe") {
        // This process could only open the window from before Moonframe.
        return through_new_app().or_else(|| {
            eprintln!(
                // i18n: data
                "Sheprd did not open the link in time. Open Sheprd, then try the link again."
            );
            Some(ExitCode::FAILURE)
        });
    }
    (cfg!(any(windows, target_os = "linux")) && wanted(link))
        .then(through_new_app)
        .flatten()
}
