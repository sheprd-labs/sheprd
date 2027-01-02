//! Local and remote `~/.agents/skills` catalog scanning, bundling, and atomic
//! installation. Runs identically in-process on this computer and through
//! `sheprd-remote-control call` on remote hosts.

#[cfg(unix)]
mod unix;

use sheprd_client::{
    link::{Refusal, RefusalKind},
    local_path::home_dir,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub use sheprd_client::link::ops::{
    SkillEntry, SkillFile, SkillInstalled, SkillInventory, SkillsInstall, SkillsScan,
};

/// Maximum bytes allowed in a single skill folder (4 MiB).
pub const SKILL_BYTE_LIMIT: u64 = 4 * 1024 * 1024;
/// Maximum entries in one skill folder (including directories) and in the root
/// `~/.agents/skills` directory (excluding `.sheprd-backups`).
pub const MAX_ENTRIES: usize = 1024;
/// Maximum skill folders allowed in one catalog.
pub const MAX_SKILLS: usize = 512;
/// Maximum regular files allowed in one skill folder.
pub const MAX_FILES: usize = 256;
/// Maximum entries allowed in a single subdirectory inside a skill folder.
pub const MAX_DIR_ENTRIES: usize = 512;
/// Maximum aggregate bytes across all skills in one catalog (64 MiB).
pub const CATALOG_BYTE_LIMIT: u64 = 64 * 1024 * 1024;
/// Maximum aggregate entries across all skills in one catalog.
pub const CATALOG_ENTRY_LIMIT: usize = 16_384;
/// Marker written into Sheprd-managed skills, which are never synced.
pub const MANAGED_MARKER: &[u8] = b"<!-- herdr-gpui-managed-skill v1";

/// Typed failures for skill catalog inspection and installation.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    // keep-sorted start
    #[error("Skill operation cancelled")]
    Cancelled,
    #[error("Skill inventory exceeds 64 MiB or 16,384 entries")]
    CapacityExceeded,
    #[error("Destination changed. Refresh skills.")]
    DestinationChanged,
    #[error("Destination changed")]
    DestinationChangedDuringInstall,
    #[error("Empty directory")]
    EmptyDirectory,
    #[error("Interrupted update. Check ~/{pending} before syncing again.")]
    Interrupted { pending: String },
    #[error("Invalid bundle")]
    InvalidBundle,
    #[error("Invalid content")]
    InvalidContent,
    #[error("Invalid skill name")]
    InvalidName,
    #[error("Unsafe, hidden or unsupported path")]
    InvalidPath,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("Linked file")]
    LinkedFile,
    #[error("Link or special file")]
    LinkOrSpecial,
    #[error("Sheprd manages this skill separately")]
    ManagedSkill,
    #[error("Missing SKILL.md")]
    MissingSkillMd,
    #[error("Could not determine home directory")]
    NoHome,
    #[error("Expected an ordinary directory")]
    NotDirectory,
    #[error("Skill size limit exceeded")]
    SizeLimit,
    #[error("Source changed. Refresh skills.")]
    SourceChanged,
    #[error("Too many entries")]
    TooManyEntries,
    #[error("Too many files or entries")]
    TooManyFiles,
    #[error("Too many entries in skills directory")]
    TooManyRootEntries,
    #[error("Too many skills")]
    TooManySkills,
    #[error("Skill sync requires a macOS or Linux host")]
    UnsupportedPlatform,
    // keep-sorted end
}

impl Error {
    /// Whether this error means the whole catalog is incomplete or over
    /// capacity, rather than one individual skill folder being blocked.
    pub fn is_capacity(&self) -> bool {
        matches!(
            self,
            Self::CapacityExceeded | Self::TooManyRootEntries | Self::TooManySkills
        )
    }

    /// Translates this error into a typed [`Refusal`] for `Link` callers.
    pub fn to_refusal(&self) -> Refusal {
        let kind = match self {
            Self::InvalidBundle | Self::InvalidContent | Self::InvalidName | Self::InvalidPath => {
                RefusalKind::BadRequest
            }
            Self::DestinationChanged
            | Self::DestinationChangedDuringInstall
            | Self::Interrupted { .. }
            | Self::ManagedSkill
            | Self::SourceChanged
            | Self::UnsupportedPlatform => RefusalKind::Conflict,
            Self::Io(io_err) if io_err.kind() == std::io::ErrorKind::WouldBlock => {
                RefusalKind::Busy
            }
            _ => RefusalKind::Failed,
        };
        Refusal::new(kind, self.to_string())
    }
}

/// Shared catalog budget tracked across every skill folder in a scan or install.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Capacity {
    pub bytes: u64,
    pub entries: usize,
}

#[cfg(unix)]
impl Capacity {
    pub(crate) fn new() -> Self {
        Self {
            bytes: CATALOG_BYTE_LIMIT,
            entries: CATALOG_ENTRY_LIMIT,
        }
    }

    pub(crate) fn charge(&mut self, size: u64, entries: usize) -> Result<(), Error> {
        self.bytes = self
            .bytes
            .checked_sub(size)
            .ok_or(Error::CapacityExceeded)?;
        self.entries = self
            .entries
            .checked_sub(entries)
            .ok_or(Error::CapacityExceeded)?;
        Ok(())
    }
}

/// Directories that show Antigravity runs on a computer. `~/.gemini` alone may
/// only be Gemini CLI's, which reads the shared one.
const ANTIGRAVITY_SIGNS: [&str; 3] = [
    ".gemini/config",
    ".gemini/antigravity",
    ".gemini/antigravity-cli",
];

/// The agent directories under `home` whose `skills/` Sheprd's own skills go
/// in: the shared one always, Claude Code's and Antigravity's when they are
/// there.
pub fn agent_roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = vec![home.join(".agents")];
    if home.join(".claude").is_dir() {
        roots.push(home.join(".claude"));
    }
    if ANTIGRAVITY_SIGNS
        .iter()
        .any(|sign| home.join(sign).is_dir())
    {
        roots.push(home.join(".gemini/config"));
    }
    roots
}

/// Validates a top-level skill folder name (`[a-zA-Z0-9][a-zA-Z0-9_.-]{0,95}`).
pub fn valid_slug(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 96
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(byte))
}

/// Validates a relative path inside a skill bundle.
pub fn valid_path(name: &str) -> Result<(), Error> {
    if name.is_empty() || name.len() >= 512 {
        return Err(Error::InvalidPath);
    }
    let mut parts = 0usize;
    for part in name.split('/') {
        parts += 1;
        if parts > 12 {
            return Err(Error::InvalidPath);
        }
        let bytes = part.as_bytes();
        if bytes.is_empty()
            || !(bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_')
            || !bytes
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_. +@-".contains(byte))
        {
            return Err(Error::InvalidPath);
        }
        let lower = part.to_ascii_lowercase();
        if lower.ends_with(".pem")
            || lower.ends_with(".key")
            || lower.ends_with(".p12")
            || lower.ends_with(".pfx")
            || matches!(
                lower.as_str(),
                "id_rsa" | "id_ed25519" | "credentials.json" | "auth.json"
            )
        {
            return Err(Error::InvalidPath);
        }
    }
    Ok(())
}

/// Scans `~/.agents/skills` under `home` without writing any files.
pub fn scan(home: &Path, local: bool) -> Result<SkillInventory, Error> {
    scan_cancellable(home, local, &AtomicBool::new(false))
}

/// Scans `~/.agents/skills` under `home`, stopping early if `cancelled` is set.
pub fn scan_cancellable(
    home: &Path,
    local: bool,
    cancelled: &AtomicBool,
) -> Result<SkillInventory, Error> {
    #[cfg(unix)]
    {
        unix::scan(home, local, cancelled)
    }
    #[cfg(not(unix))]
    {
        let _ = (home, local, cancelled);
        Err(Error::UnsupportedPlatform)
    }
}

/// Reads and verifies one local skill bundle under `home` before copying.
pub fn read(home: &Path, name: &str, digest: &str) -> Result<BTreeMap<String, SkillFile>, Error> {
    read_cancellable(home, name, digest, &AtomicBool::new(false))
}

/// Reads and verifies one local skill bundle under `home`, stopping early if
/// `cancelled` is set.
pub fn read_cancellable(
    home: &Path,
    name: &str,
    digest: &str,
    cancelled: &AtomicBool,
) -> Result<BTreeMap<String, SkillFile>, Error> {
    #[cfg(unix)]
    {
        unix::read(home, name, digest, cancelled)
    }
    #[cfg(not(unix))]
    {
        let _ = (home, name, digest, cancelled);
        Err(Error::UnsupportedPlatform)
    }
}

/// Installs or replaces one skill folder under `home/.agents/skills`.
pub fn install(home: &Path, request: &SkillsInstall) -> Result<(), Error> {
    #[cfg(unix)]
    {
        unix::install(home, request)
    }
    #[cfg(not(unix))]
    {
        let _ = (home, request);
        Err(Error::UnsupportedPlatform)
    }
}

/// Scans the current user's `~/.agents/skills` catalog.
pub fn scan_home(local: bool) -> Result<SkillInventory, Error> {
    scan_home_cancellable(local, &AtomicBool::new(false))
}

/// Scans the current user's `~/.agents/skills` catalog, honoring `cancelled`.
pub fn scan_home_cancellable(local: bool, cancelled: &AtomicBool) -> Result<SkillInventory, Error> {
    let home = home_dir().ok_or(Error::NoHome)?;
    scan_cancellable(&home, local, cancelled)
}

/// Reads one verified skill folder from the current user's `~/.agents/skills`.
pub fn read_home(name: &str, digest: &str) -> Result<BTreeMap<String, SkillFile>, Error> {
    read_home_cancellable(name, digest, &AtomicBool::new(false))
}

/// Reads one verified skill folder from the current user's `~/.agents/skills`,
/// honoring `cancelled`.
pub fn read_home_cancellable(
    name: &str,
    digest: &str,
    cancelled: &AtomicBool,
) -> Result<BTreeMap<String, SkillFile>, Error> {
    let home = home_dir().ok_or(Error::NoHome)?;
    read_cancellable(&home, name, digest, cancelled)
}

/// Installs or replaces one skill folder in the current user's `~/.agents/skills`.
pub fn install_home(request: &SkillsInstall) -> Result<(), Error> {
    let home = home_dir().ok_or(Error::NoHome)?;
    install(&home, request)
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
