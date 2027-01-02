//! Where Moonframe keeps this app's files, by its own rule
//! (`moonframe_packages::paths`), which it does not export.

use std::{ffi::OsString, path::PathBuf};

/// One of Moonframe's folders for the app.
#[derive(Clone, Copy, Debug)]
pub(super) enum Folder {
    /// The layout's images.
    Cache,
    /// The person's own copies of the layout.
    Config,
    /// The window's place and each mod's state.
    State,
}

impl Folder {
    /// The folder under the environment `var` reads: in its XDG variable when
    /// that is absolute, else in the home folder.
    pub(super) fn find(self, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
        let (xdg, fallback) = match self {
            Self::Cache => ("XDG_CACHE_HOME", ".cache"),
            Self::Config => ("XDG_CONFIG_HOME", ".config"),
            Self::State => ("XDG_STATE_HOME", ".local/state"),
        };
        var(xdg)
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
            .or_else(|| home(&var, cfg!(windows)).map(|home| home.join(fallback)))
            .map(|folder| folder.join(super::NAME))
    }
}

/// `HOME`, or on Windows, which sets none for the apps it starts,
/// `USERPROFILE`. An empty one counts as unset.
fn home(var: &impl Fn(&str) -> Option<OsString>, windows: bool) -> Option<PathBuf> {
    let set = |name| var(name).filter(|value| !value.is_empty());
    set("HOME")
        .or_else(|| windows.then(|| set("USERPROFILE")).flatten())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests;
