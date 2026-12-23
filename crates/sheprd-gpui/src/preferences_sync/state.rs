//! What the preferences sync client remembers between runs, in
//! `<state_dir>/preferences-sync.json` (`0600` on Unix): the merged
//! document, sequence numbers each way, and envelopes not yet posted.
//!
//! The file holds no secrets — the same curated UI values the chrome
//! file already stores, plus sequence numbers — so unlike the vault
//! sync state it is plain JSON; the sealing keys never land here.

use super::{Error, Result};
use serde::{Deserialize, Serialize};
use sheprd_remote_control::control::preferences_sync::{PreferencesEnvelope, PrefsDocument};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The state file's name in the state directory.
pub(crate) const FILE: &str = "preferences-sync.json";
/// The largest state file read back; the document's fields are small,
/// but the outbound queue may wait out a long offline stretch.
const FILE_LIMIT: u64 = 16 * 1024 * 1024;

/// The persisted session, JSON so a person can read it; nothing here is
/// secret and tampering only ever costs the writer its own clock.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PrefsState {
    /// The member id the state was written for; another member's state
    /// never loads, so a fleet rejoin starts afresh.
    pub me: String,
    /// The merged last-writer-wins document: the state itself, since
    /// every push carries it whole and every pull folds into it.
    #[serde(default)]
    pub document: PrefsDocument,
    /// Last sequence number sealed for each recipient, by member id.
    #[serde(default)]
    pub sent_seq: BTreeMap<String, u64>,
    /// Last sequence number applied from each sender, by member id.
    #[serde(default)]
    pub applied_seq: BTreeMap<String, u64>,
    /// Envelopes sealed but not yet posted; a daemon restart or an
    /// offline stretch never loses a queued change.
    #[serde(default)]
    pub outbound: Vec<PreferencesEnvelope>,
}

impl PrefsState {
    pub(crate) fn new(me: String) -> Self {
        Self {
            me,
            ..Self::default()
        }
    }

    fn path(dir: &Path) -> PathBuf {
        dir.join(FILE)
    }

    /// Reads the state; a missing file is an empty one, a damaged one
    /// is an error rather than a silent reset — losing sequence numbers
    /// re-sends everything, which is annoying but safe, while merging a
    /// half-written document is neither.
    pub(crate) fn load(dir: &Path) -> Result<Option<PrefsState>> {
        let path = Self::path(dir);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(Error::Io(error)),
        };
        if bytes.len() as u64 > FILE_LIMIT {
            return Err(Error::Format);
        }
        let state: PrefsState = serde_json::from_slice(&bytes).map_err(|_| Error::Format)?;
        Ok(Some(state))
    }

    /// Writes the state atomically: a temporary file, synced, renamed
    /// over the old one, so a crash mid-write never halves the file.
    pub(crate) fn save(&self, dir: &Path) -> Result<()> {
        let json = serde_json::to_vec(self).map_err(|_| Error::Format)?;
        let path = Self::path(dir);
        let mut temp = path.clone();
        temp.set_extension(format!("tmp-{}", std::process::id()));
        {
            use std::io::Write as _;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .map_err(Error::Io)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
            }
            file.write_all(&json).map_err(Error::Io)?;
            file.sync_all().map_err(Error::Io)?;
        }
        fs::rename(&temp, &path).map_err(Error::Io)?;
        Ok(())
    }
}
