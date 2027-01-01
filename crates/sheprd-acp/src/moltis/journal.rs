//! Display-only suffix of the last interrupted request. A generation in
//! the atomic history checkpoint makes an older suffix inert, even if the
//! process dies before cleanup. Never use this file to construct a Turn.

use std::{
    fs::{self, File},
    io::{self, BufWriter, Read, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use acp::v1 as wire;
use moonkit_llm::ChatMessage;
use moonkit_provider_setup::CancellationToken;
use serde::{Deserialize, Serialize};
use sheprd_client::private_file;
use tempfile::NamedTempFile;
use tokio::sync::mpsc;

use super::{Session, continuity, out};

const TEXT_LIMIT: usize = 4 * 1024 * 1024;
const TRUNCATED: &str = "\n[Interrupted reply truncated at the recovery limit.]";
const PROMPT_LIMIT: u64 = super::MAX_INPUT + 1024;
pub(super) const INTERRUPTED: &str =
    "The previous turn was interrupted. Any reply shown may be incomplete. Nothing was sent again.";
pub(super) const UNREADABLE: &str = "The interrupted turn could not be read. Only completed steps were restored. Nothing was sent again.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    session: String,
    checkpoint: Option<String>,
    // After a tool checkpoint the user message is already in history.
    prompt: Option<ChatMessage>,
}

pub(super) struct Recovered {
    pub prompt: Option<ChatMessage>,
    pub text: String,
}

pub(super) fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn storage<T>(_: T) -> wire::Error {
    out::failure("Could not save the active Moltis turn. Check private session storage.")
}

#[derive(Default)]
pub(super) struct Journal(Mutex<Option<Arc<Segment>>>);

impl Journal {
    pub(super) async fn start(
        &self,
        path: &Path,
        session: &str,
        checkpoint: Option<String>,
        mut prompt: Option<ChatMessage>,
    ) -> Result<(), wire::Error> {
        let path = path.with_extension("turn");
        let session = session.to_owned();
        let target = path.clone();
        // Cancellation can only drop a temporary file. Never detach a
        // task that might replace a newer turn after the session closes.
        let staged = tokio::task::spawn_blocking(move || -> io::Result<_> {
            private_file::check_existing(&target).map_err(io::Error::other)?;
            if let Some(message) = &mut prompt {
                continuity::strip_notes(std::slice::from_mut(message));
            }
            let dir = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
            let mut tmp = NamedTempFile::new_in(dir)?;
            {
                let mut writer = BufWriter::new(tmp.as_file_mut());
                serde_json::to_writer(
                    &mut writer,
                    &Header {
                        session,
                        checkpoint,
                        prompt,
                    },
                )?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
            if tmp.as_file().metadata()?.len() > PROMPT_LIMIT {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            tmp.as_file().sync_all()?;
            Ok(tmp)
        })
        .await
        .map_err(storage)?
        .map_err(storage)?;
        let file = staged.persist(&path).map_err(storage)?;
        sync_parent(&path).map_err(storage)?;
        *self.0.lock().map_err(storage)? = Some(Segment::new(file));
        Ok(())
    }

    pub(super) fn delta(&self, text: String) -> Option<Delta> {
        if text.is_empty() {
            return None;
        }
        let segment = self.0.lock().ok()?.as_ref()?.clone();
        Some(Delta { segment, text })
    }

    pub(super) fn discard(&self, path: &Path) -> io::Result<()> {
        if self.remove(path)? {
            // No replacement checkpoint makes a cancelled prompt inert.
            sync_parent(path)?;
        }
        Ok(())
    }

    pub(super) fn after_commit(&self, path: &Path) -> io::Result<()> {
        // The checkpoint and its directory are already durable. Even if
        // this unlink is lost, load() ignores the superseded generation.
        self.remove(path).map(|_| ())
    }

    fn remove(&self, path: &Path) -> io::Result<bool> {
        let Some(segment) = self
            .0
            .lock()
            .map_err(|_| io::ErrorKind::InvalidData)?
            .take()
        else {
            return Ok(false);
        };
        fs::remove_file(path.with_extension("turn"))?;
        segment.retired.cancel();
        Ok(true)
    }
}

// Only the worker's dedicated stdout thread appends, before publishing
// visible text. Queued deltas retain the old inode across checkpoints.
struct Segment {
    file: Arc<File>,
    written: AtomicUsize,
    dirty: mpsc::Sender<()>,
    retired: CancellationToken,
}

impl Segment {
    fn new(file: File) -> Arc<Self> {
        let file = Arc::new(file);
        let (dirty, mut signals) = mpsc::channel(1);
        let flush = file.clone();
        let retired = CancellationToken::new();
        let stop = retired.clone();
        // At most one pending sync. No timer or thread while idle. A
        // completed response is synced separately in the main checkpoint.
        tokio::spawn(async move {
            while signals.recv().await.is_some() {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
                let file = flush.clone();
                if !matches!(
                    tokio::task::spawn_blocking(move || file.sync_data()).await,
                    Ok(Ok(()))
                ) {
                    // A closed receiver makes the next append fail closed.
                    break;
                }
            }
        });
        Arc::new(Self {
            file,
            written: AtomicUsize::new(0),
            dirty,
            retired,
        })
    }
}

pub(super) struct Delta {
    segment: Arc<Segment>,
    text: String,
}

impl Delta {
    // Coalesce only deltas already queued for this same generation.
    // Never wait for more text or combine distinct tool iterations.
    pub(super) fn append_batch(deltas: impl Iterator<Item = Self>) -> io::Result<()> {
        let mut pending: Option<Self> = None;
        for next in deltas {
            if let Some(current) = &mut pending
                && Arc::ptr_eq(&current.segment, &next.segment)
                && current.text.len() + next.text.len() <= 256 * 1024
            {
                current.text.push_str(&next.text);
            } else if let Some(previous) = pending.replace(next) {
                previous.append()?;
            }
        }
        if let Some(last) = pending {
            last.append()?;
        }
        Ok(())
    }

    fn append(self) -> io::Result<()> {
        let segment = self.segment;
        let start = segment.written.load(Ordering::Relaxed);
        if start > TEXT_LIMIT || segment.retired.is_cancelled() {
            return Ok(());
        }
        let mut file = &*segment.file;
        let end = self.text.floor_char_boundary(TEXT_LIMIT - start);
        file.write_all(&self.text.as_bytes()[..end])?;
        let mut written = start + end;
        if end < self.text.len() {
            file.write_all(TRUNCATED.as_bytes())?;
            written += TRUNCATED.len();
        }
        segment.written.store(written, Ordering::Relaxed);
        if start == 0 {
            file.sync_data()?;
        } else if let Err(mpsc::error::TrySendError::Closed(())) = segment.dirty.try_send(())
            && !segment.retired.is_cancelled()
        {
            return Err(io::Error::other("Moltis turn sync failed"));
        }
        Ok(())
    }
}

pub(super) fn load(session: &Session) -> io::Result<Option<Recovered>> {
    let path = session.path.with_extension("turn");
    if !private_file::check_existing(&path).map_err(io::Error::other)? {
        return Ok(None);
    }
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len > PROMPT_LIMIT + (TEXT_LIMIT + TRUNCATED.len()) as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::with_capacity(len as usize + 1);
    file.take(len + 1).read_to_end(&mut bytes)?;
    let split = bytes
        .iter()
        .position(|b| *b == b'\n')
        .ok_or(io::ErrorKind::InvalidData)?;
    if bytes.len() as u64 != len || split as u64 >= PROMPT_LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let header: Header = serde_json::from_slice(&bytes[..split])?;
    if header.session != session.id
        || !matches!(header.prompt, None | Some(ChatMessage::User { .. }))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if header.checkpoint.is_none() || header.checkpoint != session.state.checkpoint {
        return Ok(None);
    }
    let text = &bytes[split + 1..];
    if text.len() > TEXT_LIMIT + TRUNCATED.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // A process kill can leave the final UTF-8 character incomplete.
    let text = match std::str::from_utf8(text) {
        Ok(s) => s,
        Err(error) if error.error_len().is_none() => {
            std::str::from_utf8(&text[..error.valid_up_to()]).map_err(io::Error::other)?
        }
        Err(_) => return Err(io::ErrorKind::InvalidData.into()),
    };
    Ok(Some(Recovered {
        prompt: header.prompt,
        text: text.to_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[tokio::test]
    async fn completed_turn_retires_queued_writes_and_pending_flushes() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("private/session");
        private_file::prepare(&path)?;
        let journal = Journal::default();
        journal
            .start(&path, "id", Some("old".into()), None)
            .await
            .map_err(|_| anyhow::anyhow!("start failed"))?;
        journal
            .delta("first".into())
            .context("first delta")?
            .append()?;
        journal
            .delta("second".into())
            .context("second delta")?
            .append()?;
        let queued = journal.delta("queued".into()).context("queued delta")?;
        let segment = queued.segment.clone();
        let before = segment.written.load(Ordering::Relaxed);
        journal.after_commit(&path)?;
        tokio::time::timeout(Duration::from_secs(1), segment.dirty.closed()).await?;
        queued.append()?;
        assert_eq!(segment.written.load(Ordering::Relaxed), before);
        assert!(!path.with_extension("turn").exists());
        Ok(())
    }

    #[tokio::test]
    async fn bursts_are_bounded_and_cannot_cross_tool_checkpoint_files() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let one = dir.path().join("one");
        let two = dir.path().join("two");
        let first = Segment::new(File::create(&one)?);
        let second = Segment::new(File::create(&two)?);
        Delta::append_batch(
            [
                Delta {
                    segment: first.clone(),
                    text: "a".repeat(TEXT_LIMIT - 1),
                },
                Delta {
                    segment: first.clone(),
                    text: "🪐".into(),
                },
                Delta {
                    segment: second.clone(),
                    text: "new".into(),
                },
                Delta {
                    segment: second,
                    text: " bytes".into(),
                },
            ]
            .into_iter(),
        )?;
        Delta {
            segment: first,
            text: "past the cap".into(),
        }
        .append()?;
        let bounded = fs::read_to_string(&one)?;
        assert_eq!(bounded.len(), TEXT_LIMIT - 1 + TRUNCATED.len());
        assert!(bounded.ends_with(TRUNCATED));
        assert_eq!(fs::read_to_string(two)?, "new bytes");
        Ok(())
    }
}
