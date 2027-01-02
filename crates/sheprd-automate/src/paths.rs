//! Where the daemon keeps its state and finds personal scripts. Everything
//! lives under the user's home; `HERDR_AUTOMATE_HOME` moves all of it, so
//! tests never touch a real installation. The user service is given the
//! directories the command that installed it used, as
//! `HERDR_AUTOMATE_STATE_DIR` and `HERDR_AUTOMATE_CONFIG_DIR`, so the daemon
//! reads what the user's shell does without that shell's environment.

use crate::{Error, Result};
use std::{
    env,
    path::{Path, PathBuf},
};

/// The state and config directories themselves, as the user service is
/// given them.
pub use sheprd_client::local_path::{
    AUTOMATE_CONFIG_DIR as CONFIG_DIR, AUTOMATE_STATE_DIR as STATE_DIR,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    /// Runtime state: the database, the lock, logs, run output.
    pub state: PathBuf,
    /// The user's settings and personal scripts.
    pub config: PathBuf,
    /// Host-side directory for worktree-scoped chat right-sidebar panels.
    pub worktree_rail: Option<PathBuf>,
}

fn worktree_rail_from_state_root(state_root: &Path) -> PathBuf {
    sheprd_chat_protocol::state_layout::CHATS
        .resolve(state_root)
        .join("worktree-rail")
}

impl Paths {
    pub fn from_env() -> Result<Self> {
        Self::from_vars(|name| {
            env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
    }

    /// As `from_env`, reading set, non-empty variables through `var`.
    fn from_vars(var: impl Fn(&str) -> Option<PathBuf>) -> Result<Self> {
        // Resolved where remote control resolves it too, for `hooks.sock`.
        let state =
            sheprd_client::local_path::automate_state_dir_with(&var).ok_or(Error::NoHome)?;
        if let (Some(_), Some(config)) = (var(STATE_DIR), var(CONFIG_DIR)) {
            let worktree_rail = state
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| *name == "herdr-automate")
                .and_then(|_| state.parent().map(worktree_rail_from_state_root))
                .or_else(|| {
                    sheprd_chat_protocol::worktree_rail::worktree_rail_dir_with(|name| {
                        var(name).map(PathBuf::into_os_string)
                    })
                });
            return Ok(Self {
                state,
                config,
                worktree_rail,
            });
        }
        if let Some(root) = var(sheprd_client::local_path::AUTOMATE_HOME) {
            return Ok(Self {
                state,
                ..Self::under(&root)
            });
        }
        let home = var("HOME")
            .or_else(|| var("USERPROFILE"))
            .ok_or(Error::NoHome)?;
        let worktree_rail = sheprd_chat_protocol::worktree_rail::worktree_rail_dir_with(|name| {
            var(name).map(PathBuf::into_os_string)
        });
        if cfg!(windows) {
            let roaming = var("APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"));
            return Ok(Self {
                worktree_rail,
                state,
                config: roaming.join("herdr-automate"),
            });
        }
        let config = var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        Ok(Self {
            worktree_rail,
            state,
            config: config.join("herdr-automate"),
        })
    }

    /// Both directories under one root, for tests and `HERDR_AUTOMATE_HOME`.
    pub fn under(root: &Path) -> Self {
        Self {
            state: root.join("state"),
            config: root.join("config"),
            worktree_rail: Some(root.join("worktree-rail")),
        }
    }

    pub fn database(&self) -> PathBuf {
        self.state.join("state.sqlite")
    }

    pub fn lock(&self) -> PathBuf {
        self.state.join("daemon.lock")
    }

    /// Held by the one command that may change webhooks now.
    pub fn hooks_lock(&self) -> PathBuf {
        self.state.join("hooks.lock")
    }

    pub fn log(&self) -> PathBuf {
        self.state.join("daemon.log")
    }

    #[cfg(unix)]
    /// Where remote control hands this daemon webhook deliveries.
    pub fn hooks_socket(&self) -> PathBuf {
        self.state
            .join(sheprd_client::local_path::AUTOMATE_HOOKS_SOCKET)
    }

    /// Step output, one directory per run.
    pub fn runs(&self) -> PathBuf {
        self.state.join("runs")
    }

    pub fn run_dir(&self, run: i64) -> PathBuf {
        self.runs().join(run.to_string())
    }

    pub fn step_log(&self, run: i64, position: u32) -> PathBuf {
        self.run_dir(run).join(format!("step-{position}.log"))
    }

    /// Personal scripts, which run against no repository.
    pub fn personal(&self) -> PathBuf {
        self.config.join("automations")
    }

    /// Personal scripts synced from another host (never overwrites local edits).
    pub fn synced_personal(&self) -> PathBuf {
        self.personal().join("synced")
    }

    pub fn settings(&self) -> PathBuf {
        self.config.join("config.toml")
    }
}

/// Creates `dir` and its parents, readable only by the user: step output,
/// the database and logs can hold secrets. Tightens a directory that
/// already exists.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Options for a file only the user may read, when it is created.
pub fn private_file() -> std::fs::OpenOptions {
    #[cfg(unix)]
    {
        let mut options = std::fs::OpenOptions::new();
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
    }
    #[cfg(not(unix))]
    std::fs::OpenOptions::new()
}

/// Canonicalizes `path` and, on Windows, strips plain verbatim prefixes
/// (`\\?\` drive paths and `\\?\UNC\` share paths) so paths stored and
/// looked up in SQLite match plain paths returned by `fs::read_dir`.
pub(crate) fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path).map(strip_windows_verbatim)
}

/// Strips a plain Windows verbatim prefix (`\\?\` or `\\?\UNC\`) from `path`;
/// returns `path` unchanged on non-Windows platforms and for non-plain forms.
pub(crate) fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(text) = path.to_str() {
        return PathBuf::from(strip_windows_verbatim_prefix(text).into_owned());
    }
    path
}

/// The longest path Win32 accepts without the verbatim prefix.
#[cfg(any(windows, test))]
const MAX_PLAIN_PATH: usize = 260;

/// Whether any segment ends with a dot or space, which plain Win32 paths
/// silently strip (requiring the verbatim prefix to preserve the real path).
#[cfg(any(windows, test))]
fn has_trailing_dot_or_space(path: &str) -> bool {
    path.split('\\').any(|part| part.ends_with(['.', ' ']))
}

/// Strips a Windows verbatim path prefix (`\\?\` for drive paths, `\\?\UNC\`
/// for UNC shares), leaving forms with no equivalent plain Win32 path
/// (including `GLOBALROOT`, `Volume{...}`, paths at or above `MAX_PATH`, and
/// segments ending in a dot or space) unchanged.
#[cfg(any(windows, test))]
pub(crate) fn strip_windows_verbatim_prefix(path: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;

    let Some(rest) = path.strip_prefix(r"\\?\") else {
        return Cow::Borrowed(path);
    };
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        if let Some((server, after_server)) = unc.split_once('\\')
            && !server.is_empty()
            && !after_server.is_empty()
            && !after_server.starts_with('\\')
            && unc.len() + 2 < MAX_PLAIN_PATH
            && !has_trailing_dot_or_space(unc)
        {
            return Cow::Owned(format!(r"\\{unc}"));
        }
        return Cow::Borrowed(path);
    }
    let bytes = rest.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] == b'\\'
        && rest.len() < MAX_PLAIN_PATH
        && !has_trailing_dot_or_space(&rest[3..])
    {
        return Cow::Borrowed(rest);
    }
    Cow::Borrowed(path)
}

/// Where a repository keeps its scripts.
pub fn repository_scripts(repo: &Path) -> PathBuf {
    repo.join(".herdr").join("automations")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
