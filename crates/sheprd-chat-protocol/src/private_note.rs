//! Owner-only annotations. They never become entries, including in the
//! conversation file that supplies handoffs, searches and agent tools.
use crate::{CommandId, EntryId, thread::ThreadId};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

pub const MAX_NOTES: usize = 32;
pub const MAX_TEXT: usize = 2048;

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrivateNote {
    pub id: CommandId,
    /// Saved ID of the last entry when posted. Resolve through the session's
    /// restored entries only for display. None means before the first entry.
    pub after: Option<EntryId>,
    /// Opaque chat target, never the sender's socket address.
    pub from: String,
    pub thread: Option<ThreadId>,
    pub agent: Option<crate::Agent>,
    pub posted_ms: u64,
    pub text: String,
    pub pinned: bool,
}

impl crate::Transcript {
    /// The row immediately preceding the note, or None for a note before
    /// all retained entries. Follow saved IDs through session replay.
    pub fn note_row(&self, note: &PrivateNote) -> Option<usize> {
        let after = note.after?;
        let shown = self
            .session
            .as_ref()
            .and_then(|s| s.restored_entries.get(&after))
            .copied()
            .unwrap_or(after);
        self.entries
            .partition_point(|e| e.id <= shown)
            .checked_sub(1)
    }
}

impl std::fmt::Debug for PrivateNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrivateNote")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

pub fn valid_text(text: &str) -> bool {
    text.len() <= MAX_TEXT && !text.trim().is_empty() && crate::shows_as_written(text)
}

pub fn valid(notes: &[PrivateNote]) -> bool {
    notes.len() <= MAX_NOTES
        && notes.iter().filter(|n| n.pinned).count() <= 1
        && notes.iter().enumerate().all(|(i, n)| {
            valid_text(&n.text)
                && n.from.len() == 43
                && n.from
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                && !notes[..i].iter().any(|prev| prev.id == n.id)
        })
}

pub(crate) fn decode<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<PrivateNote>, D::Error> {
    let notes = Vec::deserialize(d)?;
    if !valid(&notes) {
        return Err(serde::de::Error::custom("invalid private notes"));
    }
    Ok(notes)
}

// A thread has one writer, under its existing lock. Keep the sidecar out
// of records and transcript exports, even when a thread is transferred.
pub fn read(dir: &Path, id: ThreadId) -> io::Result<Vec<PrivateNote>> {
    let bytes = match crate::private::read_up_to(&dir.join(format!("{id}.notes")), 256 * 1024) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let notes: Vec<PrivateNote> = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if !valid(&notes) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(notes)
}

pub fn write(dir: &Path, id: ThreadId, notes: &[PrivateNote]) -> io::Result<()> {
    if !valid(notes) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let bytes = serde_json::to_vec(notes).map_err(io::Error::other)?;
    crate::private::write(dir, &dir.join(format!("{id}.notes")), &bytes)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{Change, EndpointId, Transcript};

    fn note() -> PrivateNote {
        PrivateNote {
            id: CommandId::random(),
            from: EndpointId::random().chat_target(),
            after: Some(EntryId(7)),
            thread: None,
            agent: None,
            posted_ms: 42,
            pinned: true,
            text: "All findings fixed".into(),
        }
    }

    #[test]
    fn a_note_before_the_first_visible_entry_has_no_preceding_row() {
        let mut t = Transcript::default();
        let mut n = note();
        n.after = None;
        assert_eq!(t.note_row(&n), None);
        t.entries.push(crate::Entry {
            id: EntryId(7),
            kind: crate::EntryKind::Agent {
                text: "Ready".into(),
            },
        });
        assert_eq!(t.note_row(&n), None);
        n.after = Some(EntryId(6));
        assert_eq!(t.note_row(&n), None);
        n.after = Some(EntryId(7));
        assert_eq!(t.note_row(&n), Some(0));
    }

    #[test]
    fn invalid_notes_never_replace_existing_notes() {
        let mut t = Transcript::default();
        t.apply(&Change::PrivateNotes {
            notes: vec![note()],
        })
        .unwrap();
        let original = t.clone();
        for text in ["  ".into(), "a".repeat(MAX_TEXT + 1), "\x1b[1m".into()] {
            let mut bad = note();
            bad.text = text;
            assert!(t.apply(&Change::PrivateNotes { notes: vec![bad] }).is_err());
            assert_eq!(t, original);
        }
        assert!(!valid(&[note(), note()]));
        assert!(!valid(&vec![note(); MAX_NOTES + 1]));
        assert!(t.entries.is_empty());
        let mut other = Transcript::default();
        other.apply_meta(t.meta());
        assert_eq!(t, other);
    }

    #[test]
    fn storage_is_private_to_the_thread_and_separate_from_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let id = ThreadId::random();
        let notes = [note()];
        write(dir.path(), id, &notes).unwrap();
        assert_eq!(read(dir.path(), id).unwrap(), notes);
        assert!(read(dir.path(), ThreadId::random()).unwrap().is_empty());
        assert!(!crate::thread::transcript_path(dir.path(), &id).exists());
    }
}
