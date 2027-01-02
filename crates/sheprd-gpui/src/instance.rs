//! Whether this app process is the user's primary Sheprd or a secondary one
//! started beside it.
//!
//! The primary owns what only one app may: the control socket, the saved
//! tabs and their lock, the app's state files, the updater, and the services
//! that act for the whole machine. A secondary shows the same daemons and
//! terminals, but reads the app's state once and saves none of it, so neither
//! app overwrites the other's drafts, notes, or tabs.
//!
//! The stores daemons share (device tags, text shortcuts, favorite agents)
//! read each daemon in a secondary but offer it nothing, keeping the
//! secondary's own edits until it quits. Read marks still go to the daemon,
//! as reading an agent in either app is reading it.
//!
//! The role is settled once, before any store is read, by binding the
//! control socket: whichever app holds it is the primary. Only a live app
//! answering on it makes this one secondary, so a daemon briefly holding
//! the saved-tab lock never does.

use std::sync::atomic::{AtomicBool, Ordering};

static SECONDARY: AtomicBool = AtomicBool::new(false);

/// Settles this process's role by claiming the control socket, which
/// [`crate::control::install`] then serves. Call it once, before the stores
/// are read.
pub(crate) fn claim() {
    if crate::control::claim() == crate::control::Claim::Taken {
        tracing::info!("Another Sheprd is running: this one saves no app state");
        SECONDARY.store(true, Ordering::Relaxed);
    }
}

/// Whether another app is the primary, so this one must not write the
/// app's shared state or run its machine-wide services.
pub(crate) fn is_secondary() -> bool {
    SECONDARY.load(Ordering::Relaxed)
}

/// Whether `args` ask for another app beside a running one rather than
/// bringing that one forward, which only Linux and Windows launches do.
#[cfg(any(feature = "moonframe", windows, target_os = "linux", test))]
pub(crate) fn wants_new(args: &[std::ffi::OsString]) -> bool {
    args.iter().any(|arg| arg == NEW_INSTANCE)
}

/// The launch flag that starts a secondary app beside a running one.
pub(crate) const NEW_INSTANCE: &str = "--new-instance";

/// Set, to `1`, on the app [`relaunch_for_moonframe`] restarts, saying the
/// launch asked for a secondary app although its arguments no longer do.
#[cfg(feature = "moonframe")]
const NEW_INSTANCE_ENV: &str = "SHEPRD_NEW_INSTANCE";

/// What `--dev` is called in the arguments of an app showing the Luau window.
pub(crate) const DEV_SESSION: &str = "--dev-session";

/// `args` as Moonframe can read them, or `None` when they already are:
/// without [`NEW_INSTANCE`], which it does not know, and with [`DEV_SESSION`]
/// for `--dev`, which would turn on its own Developer Mode.
#[cfg(any(feature = "moonframe", test))]
fn for_moonframe(args: &[std::ffi::OsString]) -> Option<Vec<std::ffi::OsString>> {
    let plain: Vec<_> = args
        .iter()
        .filter(|arg| *arg != NEW_INSTANCE)
        .map(|arg| {
            if arg == "--dev" {
                DEV_SESSION.into()
            } else {
                arg.clone()
            }
        })
        .collect();
    (plain != args).then_some(plain)
}

/// Restarts this app with arguments Moonframe can read when `args` are not,
/// for the Luau window: it reads the process's own. An app restarted without
/// [`NEW_INSTANCE`] has no bring-forward step to skip,
/// and becomes secondary as any launch beside a live app does
/// ([`claim`]). Returns the launch's exit status, or `None` to go on.
#[cfg(feature = "moonframe")]
pub(crate) fn relaunch_for_moonframe(
    args: &[std::ffi::OsString],
) -> Option<std::process::ExitCode> {
    Some(relaunch(&for_moonframe(args)?, wants_new(args)))
}

/// Runs this app again with `args` in place of this process, or beside it
/// where a process cannot be replaced, and returns its exit status. `new`
/// says the launch asked for a secondary app.
#[cfg(feature = "moonframe")]
pub(crate) fn relaunch(args: &[std::ffi::OsString], new: bool) -> std::process::ExitCode {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            tracing::error!(%error, "Cannot find the app to start it again");
            return std::process::ExitCode::FAILURE;
        }
    };
    let mut command = sheprd_client::new_command(exe);
    command.args(args);
    if new {
        command.env(NEW_INSTANCE_ENV, "1");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let error = command.exec();
        tracing::error!(%error, "Cannot start the app again");
        std::process::ExitCode::FAILURE
    }
    #[cfg(not(unix))]
    match command.status() {
        Ok(status) => std::process::ExitCode::from(
            status
                .code()
                .map_or(1, |code| u8::try_from(code).unwrap_or(1)),
        ),
        Err(error) => {
            tracing::error!(%error, "Cannot start the app again");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Whether this app is one [`relaunch_for_moonframe`] restarted, so a second
/// app beside a running one rather than the app a restart should reopen.
#[cfg(feature = "moonframe")]
pub(crate) fn relaunched() -> bool {
    std::env::var_os(NEW_INSTANCE_ENV).as_deref() == Some(std::ffi::OsStr::new("1"))
}

impl crate::SheprdWindow {
    /// Says, once as the app's first window opens, that a secondary app
    /// saves none of its changes, so none is lost unknowingly.
    pub(crate) fn note_secondary(&mut self, cx: &mut gpui::Context<Self>) {
        if is_secondary() {
            let notice = crate::i18n::fl!("window-secondary-notice");
            self.show_flash(crate::window::Flash::hint(notice).of_launch(), cx);
        }
    }
}

#[cfg(test)]
mod tests;
