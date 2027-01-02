//! A thread lock covers the journal as well as the transcript. Only the
//! session owner writes it. Never infer a missing acknowledgement from an
//! incomplete transcript or from provider history.

use std::{
    collections::{HashSet, VecDeque},
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};
use sheprd_chat_protocol::{
    CommandId, MAX_ATTACHMENTS, MAX_PROMPT_SIZE, Origin, Queued, thread::ThreadId,
};

use super::super::{
    HANDLED,
    commands::{MAX_QUEUED, MAX_QUEUED_TEXT},
};

const LIMIT: usize = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("turn storage I/O failed")]
    Io(#[from] io::Error),
    #[error("invalid turn data")]
    Json(#[from] serde_json::Error),
    #[error("invalid or incompatible turn file")]
    Invalid,
    #[error("turn storage limit exceeded")]
    Full,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Saved {
    pub row: Queued,
    pub origin: Option<Origin>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub version: u8,
    pub thread: ThreadId,
    /// Committed with the terminal response. Never infer it from a replay,
    /// which cannot distinguish Stop from an interruption for Send Now.
    #[serde(default)]
    pub withdrawn: bool,
    pub active: Option<Saved>,
    pub waiting: Vec<Saved>,
    pub accepted: VecDeque<CommandId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<super::drafts::Shared>,
}

impl Snapshot {
    fn validate(&self, id: ThreadId) -> Result<(), Error> {
        if self.version != 1 || self.thread != id || self.accepted.len() > HANDLED {
            return Err(Error::Invalid);
        }
        // The running prompt may return at the front as a held row.
        let mut ids = HashSet::new();
        let mut text = 0;
        for Saved { row, origin } in self.active.iter().chain(&self.waiting) {
            if !ids.insert(row.id)
                || row.attachments.len() > MAX_ATTACHMENTS
                || row
                    .attachments
                    .iter()
                    .any(|a| !std::path::Path::new(&a.path).is_absolute())
                || row.text.len() > MAX_PROMPT_SIZE
                || (row.text.trim().is_empty() && row.attachments.is_empty())
                || row.guest.as_ref() != origin.as_ref().and_then(|o| o.guest.as_ref())
                || (row.guest.is_some() && row.edit_token.is_some())
            {
                return Err(Error::Invalid);
            }
            text += row.text.len();
        }
        if ids.len() > MAX_QUEUED + 1 || text > MAX_QUEUED_TEXT + MAX_PROMPT_SIZE {
            return Err(Error::Full);
        }
        Ok(())
    }
}

/// A successful replace commits the entire ordered queue, dispatch fence
/// and receipts together, before the caller can publish or send anything.
pub(super) trait TurnStore {
    fn load(&self) -> Result<Option<Snapshot>, Error>;
    fn prepare(&self, next: &Snapshot) -> Result<Prepared, Error>;
    fn replace_using(&self, next: &Snapshot, prepared: Option<Prepared>) -> Result<(), Error>;
    fn replace(&self, next: &Snapshot) -> Result<(), Error> {
        self.replace_using(next, None)
    }
}

/// A synced private file with no authority to retire the active dispatch.
/// Only reuse it if the actual commit encodes to exactly these bytes.
pub(super) struct Prepared {
    bytes: Vec<u8>,
    file: tempfile::NamedTempFile,
}

#[derive(Clone)]
pub(super) struct FileStore {
    pub dir: PathBuf,
    pub thread: ThreadId,
}

impl FileStore {
    fn path(&self) -> PathBuf {
        self.dir.join(format!("{}.turns", self.thread))
    }
}

/// Grow with the actual queue while bounding JSON expansion.
#[derive(Default)]
struct Buffer(Vec<u8>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > LIMIT - self.0.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl TurnStore for FileStore {
    fn load(&self) -> Result<Option<Snapshot>, Error> {
        let path = self.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if !meta.is_file() || meta.len() > LIMIT as u64 {
            return Err(Error::Invalid);
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(Error::Full);
        }
        let state: Snapshot = serde_json::from_slice(&bytes)?;
        state.validate(self.thread)?;
        Ok(Some(state))
    }

    fn prepare(&self, next: &Snapshot) -> Result<Prepared, Error> {
        self.stage(self.encode(next)?)
    }

    fn replace_using(&self, next: &Snapshot, prepared: Option<Prepared>) -> Result<(), Error> {
        let bytes = self.encode(next)?;
        let ready = match prepared {
            Some(ready) if ready.bytes == bytes => ready,
            _ => self.stage(bytes)?,
        };
        ready.file.persist(self.path()).map_err(|e| e.error)?;
        #[cfg(unix)]
        File::open(&self.dir)?.sync_all()?;
        Ok(())
    }
}

impl FileStore {
    fn stage(&self, bytes: Vec<u8>) -> Result<Prepared, Error> {
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        Ok(Prepared { bytes, file })
    }

    fn encode(&self, next: &Snapshot) -> Result<Vec<u8>, Error> {
        next.validate(self.thread)?;
        // Bound encoding too, including escaped text and origin metadata.
        let mut writer = Buffer::default();
        match serde_json::to_writer(&mut writer, next) {
            Err(e) if e.io_error_kind() == Some(io::ErrorKind::WriteZero) => {
                return Err(Error::Full);
            }
            result => result?,
        }
        // Even a full queue must admit a Stop. Reserve room for every
        // remaining UUID receipt and any missing hold markers. Moving an
        // active row back to waiting also restores the active null field.
        let missing_holds = next
            .active
            .iter()
            .chain(&next.waiting)
            .filter(|saved| !saved.row.held)
            .count();
        let reserve = (HANDLED - next.accepted.len()) * 40
            + missing_holds * 16
            + usize::from(next.active.is_some()) * 8;
        if writer.0.len() + reserve > LIMIT {
            return Err(Error::Full);
        }
        Ok(writer.0)
    }
}
