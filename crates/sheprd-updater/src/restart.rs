//! What an app started again after an update is started with.

#[cfg(any(unix, test))]
use std::ffi::OsString;

/// Marks a launch Sheprd itself started again without the person's own copies
/// of the window's layout, because they could not be drawn. [`NO_USER`] goes
/// with it.
pub const LAYOUT_RECOVERY: &str = "--layout-recovery";
/// Moonframe's option that leaves out the person's own copies.
pub const NO_USER: &str = "--no-user";

/// This process's arguments, for the app that takes its place.
#[cfg(unix)]
pub(crate) fn args() -> Vec<OsString> {
    without_recovery(std::env::args_os().skip(1))
}

/// `args` without what [`LAYOUT_RECOVERY`] added: the copies may be fixed by
/// now, so the next launch looks again. A [`NO_USER`] the person typed stays.
#[cfg(any(unix, test))]
fn without_recovery(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args: Vec<_> = args.into_iter().collect();
    if args.iter().any(|arg| arg == LAYOUT_RECOVERY) {
        args.retain(|arg| arg != LAYOUT_RECOVERY && arg != NO_USER);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(args: &[&str]) -> Vec<OsString> {
        without_recovery(args.iter().map(OsString::from))
    }

    #[test]
    fn an_update_looks_at_the_persons_layout_again() {
        let recovered = ["--session", "work", NO_USER, LAYOUT_RECOVERY];
        assert_eq!(kept(&recovered), ["--session", "work"]);
        // They asked for it themselves.
        assert_eq!(
            kept(&["--session", "work", NO_USER]),
            ["--session", "work", NO_USER]
        );
        assert!(kept(&[]).is_empty());
    }
}
