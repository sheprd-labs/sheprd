//! Owner-only annotations. They never become entries, including in the
//! conversation file that supplies handoffs, searches and agent tools.
use crate::{CommandId, EntryId, thread::ThreadId};
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

pub const MAX_NOTES: usize = 32;
pub const MAX_TEXT: usize = 2048;
const MAX_STORED_BYTES: usize = 256 * 1024;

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

/// Also recognize the command in older saved tools, where the shell may
/// have wrapped it in a title, a script or JSON-encoded arguments.
pub fn contains_command(text: &str) -> bool {
    let separator =
        |c: char| c.is_ascii_whitespace() || matches!(c, '\'' | '"' | '\\' | '\x60' | ',');
    text.match_indices("sheprd").any(|(at, _)| {
        if text[..at].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-')) {
            return false;
        }
        let rest = &text[at + "sheprd".len()..];
        let rest = rest.strip_prefix(".exe").unwrap_or(rest);
        if !rest.starts_with(separator) {
            return false;
        }
        let mut words = rest.split(separator).filter(|word| !word.is_empty());
        words.next() == Some("chat") && words.next() == Some("note")
    })
}

pub const COMMAND_TITLE: &str = "Send a private chat note";

/// Preserve call identity and progress while dropping the command and any
/// output that might echo it. Reuse the title as a marker for later updates.
pub fn redact_tool(tool: &mut crate::Tool) {
    tool.title = COMMAND_TITLE.to_owned();
    tool.content.clear();
    tool.locations.clear();
}

pub fn is_note_tool(tool: &crate::Tool) -> bool {
    tool.title == COMMAND_TITLE
        || contains_command(&tool.title)
        || tool
            .content
            .iter()
            .any(|part| matches!(part, crate::ToolContent::Text { text } if contains_command(text)))
}

impl crate::Transcript {
    /// The row immediately preceding the note, or None for a note before
    /// all retained entries. Follow saved IDs through session replay.
    pub fn note_row(&self, note: &PrivateNote) -> Option<usize> {
        let after = note.after?;
        // A provider may omit turn summaries. Replay IDs start above the
        // saved tail. Follow the preceding restored message for a missing
        // saved row, but never move an existing entry or a new live anchor.
        let shown = self
            .session
            .as_ref()
            .and_then(|session| {
                let (&saved, &display) = session.restored_entries.range(..=after).next_back()?;
                (saved == after || (after < display && self.entry(after).is_none()))
                    .then_some(display)
            })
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
    text.len() <= MAX_TEXT
        && crate::shows_as_written(text)
        && text
            .chars()
            .any(|c| !c.is_whitespace() && !matches!(c, '\u{200d}' | '\u{fe0e}' | '\u{fe0f}'))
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
    let bytes =
        match crate::private::read_up_to(&dir.join(format!("{id}.notes")), MAX_STORED_BYTES as u64)
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other?,
        };
    if bytes.len() > MAX_STORED_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let notes: Vec<PrivateNote> = serde_json::from_slice(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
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
    fn recognizes_wrapped_note_commands_but_not_other_chat_tools() {
        assert!(contains_command(
            "'/usr/bin/sheprd'  chat\tnote --text 'one\ntwo'"
        ));
        assert!(contains_command(
            r#"{"cmd":"sheprd.exe chat note --pane t"}"#
        ));
        assert!(!contains_command(
            "sheprd chat message --prompt 'take note'"
        ));
        assert!(!contains_command("sheprd chat notebook"));
        assert!(!contains_command("other-sheprd chat note"));
        assert!(!contains_command("sheprdchat note"));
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
        assert!(valid_text("👩‍💻"));
        for text in [
            " \u{200d}\t\u{fe0e}\u{fe0f}".into(),
            "  ".into(),
            "a".repeat(MAX_TEXT + 1),
            "\x1b[1m".into(),
        ] {
            let mut bad = note();
            bad.text = text;
            assert!(t.apply(&Change::PrivateNotes { notes: vec![bad] }).is_err());
            assert_eq!(t, original);
        }
        assert!(!valid(&[note(), note()]));
        let mut full: Vec<_> = (0..MAX_NOTES)
            .map(|_| PrivateNote {
                pinned: false,
                ..note()
            })
            .collect();
        assert!(valid(&full));
        full.push(note());
        assert!(!valid(&full));
        full.pop();
        full[1].id = full[0].id;
        assert!(!valid(&full));
        assert!(t.entries.is_empty());
        let mut other = Transcript::default();
        other.apply_meta(t.meta());
        assert_eq!(t, other);
    }

    #[test]
    fn a_valid_json_prefix_cannot_hide_an_oversized_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let id = ThreadId::random();
        let mut bytes = b"[]".to_vec();
        bytes.resize(MAX_STORED_BYTES + 1, b' ');
        bytes.extend_from_slice(b"corrupt");
        std::fs::write(dir.path().join(format!("{id}.notes")), bytes).unwrap();
        assert_eq!(
            read(dir.path(), id).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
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
