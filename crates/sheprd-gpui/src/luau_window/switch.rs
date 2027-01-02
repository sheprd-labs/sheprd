//! What a launch settles before its window opens: the place the window had
//! before Moonframe, and going on without the person's own copies of the
//! layout when they cannot be drawn.

use crate::embed::Startup;
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::{Child, ExitCode, Stdio},
    time::{Duration, Instant},
};

/// Moonframe's option that loads the layout, says what is wrong, and exits.
pub(super) const CHECK: &str = "--check";
/// Moonframe's option that leaves out the person's own copies.
pub(super) const NO_USER: &str = "--no-user";
/// How long a check may hold up a launch. One that takes longer settles
/// nothing, and the window opens as it would have without it.
const CHECK_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);

/// Where Moonframe finds this window's place (`moonframe::placement`), by its
/// own rule for the state folder.
fn window_file(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let state = var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".local/state")))?;
    Some(state.join(super::NAME).join("window.json"))
}

/// Opens the first Luau window where the one before Moonframe was. The tabs, the
/// sidebar's width and what is folded in it are already the same files.
pub(super) fn carry_window(startup: &Startup) {
    let Some(file) = window_file(|name| std::env::var_os(name)) else {
        return;
    };
    match startup.carry_window(&file) {
        Ok(true) => tracing::info!("The window opens where it was before Moonframe"),
        Ok(false) => {}
        Err(error) => tracing::warn!(%error, "Cannot carry the window's place over"),
    }
}

/// Starts the app again without the person's own copies of the layout when
/// they leave nothing to draw, and returns its exit status, or `None` to go
/// on. Moonframe shows the shipped file while a copy does not load, and a
/// broken mod costs only its own place, but a shell that loads and then fails
/// to draw leaves an empty window, and the app behind it never starts.
///
/// Only the shell and what it is built from can do that, so without a copy of
/// those this looks at two paths and starts nothing.
pub(crate) fn relaunch_without_copies(args: &[OsString]) -> Option<ExitCode> {
    // A launch from Finder or a desktop launcher may lack the login shell's
    // `XDG_CONFIG_HOME`, and would look for the copies in another folder.
    crate::login_env::adopt_config_home();
    if args.iter().any(|arg| arg == NO_USER) {
        return None;
    }
    let folder = user_folder(|name| std::env::var_os(name))?;
    if !shell_changed(&folder) {
        return None;
    }
    let problem = check()?;
    // i18n: data
    eprintln!(
        "The window's layout in {} cannot be drawn: {problem}\nOpening Sheprd's own. `sheprd --check` says what is wrong.",
        folder.display(),
    );
    let mut args = args.to_vec();
    args.push(NO_USER.into());
    Some(crate::instance::relaunch(&args, false))
}

/// The folder whose copies a launch with `args` leaves out, if it has any the
/// window would be built from, for the window to say so.
pub(super) fn left_out(args: &[OsString]) -> Option<PathBuf> {
    args.iter()
        .any(|arg| arg == NO_USER)
        .then(|| user_folder(|name| std::env::var_os(name)))
        .flatten()
        .filter(|folder| shell_changed(folder))
}

/// What a `--check` of the layout says keeps the window from being drawn.
fn check() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let mut command = sheprd_client::new_command(exe);
    command.arg(CHECK);
    let errors = match command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|child| finish(child, CHECK_WAIT))
    {
        Ok(errors) => errors?,
        Err(error) => {
            tracing::warn!(%error, "Cannot check the window's layout");
            return None;
        }
    };
    shell_problem(&errors)
}

/// The folder Moonframe reads the person's copies from, by its own rule.
fn user_folder(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let config = var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config.join(super::NAME))
}

fn shell_changed(folder: &Path) -> bool {
    folder.join("main.luau").is_file() || folder.join("components").is_dir()
}

/// What `child` wrote to stderr, or `None` when it ran past `wait` and was
/// stopped.
fn finish(mut child: Child, wait: Duration) -> std::io::Result<Option<String>> {
    // Read beside it: a check with much to say must not wait for a reader.
    let reader = child.stderr.take().map(|mut errors| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = std::io::Read::read_to_end(&mut errors, &mut text);
            String::from_utf8_lossy(&text).into_owned()
        })
    });
    let deadline = Instant::now() + wait;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            tracing::warn!("The layout's check took too long; opening the window anyway");
            child.kill()?;
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(POLL);
    }
    Ok(reader.and_then(|reader| reader.join().ok()))
}

/// The shell's problem in a check's `errors`, unless the shipped shell is
/// drawn in its place.
fn shell_problem(errors: &str) -> Option<String> {
    let start = errors
        .lines()
        .position(|line| line.starts_with("shell: "))?;
    let mut lines = errors.lines().skip(start);
    let problem = lines.next()?.strip_prefix("shell: ")?;
    // The note follows the traceback, which a tab or the next module ends.
    let rest = lines.take_while(|line| {
        line.is_empty() || line.starts_with(char::is_whitespace) || line.starts_with("stack ")
    });
    let shown_instead = std::iter::once(problem)
        .chain(rest)
        .any(|line| line.ends_with(" until it loads)"));
    (!shown_instead).then(|| problem.to_owned())
}

/// Whether an app launched with `args` takes a check for the window.
pub(crate) fn is_check(args: &[OsString]) -> bool {
    args.first().is_some_and(|first| first == OsStr::new(CHECK))
}

#[cfg(test)]
mod tests;
