//! A separate owner-only stream. Posting does not enter the prompt, inbox,
//! report, or agent wake paths, even for a busy or sleeping chat.
use super::{Session, Update, now_ms};
use sheprd_chat_protocol::{
    Change, CommandId, PrivateNote, Rejection, WorkerMessage, private_note,
};

impl<R: FnMut(Update)> Session<R> {
    pub(super) fn post_note(
        &mut self,
        id: CommandId,
        message: WorkerMessage,
        pinned: bool,
    ) -> Result<(), Rejection> {
        if !private_note::valid_text(&message.text) {
            return Err(Rejection::InvalidNote);
        }
        if self.transcript.private_notes.iter().any(|n| n.id == id) {
            return Ok(());
        }
        self.unshelve();
        let mut notes = self.transcript.private_notes.clone();
        if pinned {
            for note in &mut notes {
                note.pinned = false;
            }
        }
        if notes.len() == private_note::MAX_NOTES {
            let oldest = notes
                .iter()
                .position(|n| !n.pinned)
                .ok_or(Rejection::NoteStorage)?;
            notes.remove(oldest);
        }
        notes.push(PrivateNote {
            id,
            after: self.transcript.last_entry_id(),
            from: message.from.chat_target(),
            thread: message.thread,
            agent: message.agent,
            posted_ms: now_ms(),
            text: message.text,
            pinned,
        });
        self.save_notes(notes)
    }

    pub(super) fn pin_note(&mut self, id: CommandId, pinned: bool) -> Result<(), Rejection> {
        let mut notes = self.transcript.private_notes.clone();
        let note = notes
            .iter_mut()
            .find(|note| note.id == id)
            .ok_or(Rejection::UnknownNote)?;
        if note.pinned == pinned {
            return Ok(());
        }
        note.pinned = pinned;
        if pinned {
            for note in &mut notes {
                note.pinned = note.id == id;
            }
        }
        self.save_notes(notes)
    }

    fn save_notes(&mut self, notes: Vec<PrivateNote>) -> Result<(), Rejection> {
        if self.transcript.read_only {
            return Err(Rejection::NotReady);
        }
        if let Some(thread) = &self.transcript.thread {
            let keep = self.keep.as_ref().ok_or(Rejection::NoteStorage)?;
            if keep.notes_unreadable {
                return Err(Rejection::NoteStorage);
            }
            let mut saved = notes.clone();
            for note in &mut saved {
                note.after = note.after.map(|id| keep.saved_id(id));
            }
            private_note::write(&keep.dir, thread.id, &saved)
                .map_err(|_| Rejection::NoteStorage)?;
        }
        self.emit(Change::PrivateNotes { notes });
        Ok(())
    }
}

pub(super) fn restore(
    transcript: &mut sheprd_chat_protocol::Transcript,
    opened: &mut super::keep::Opened,
) {
    // An unreadable sidecar must neither block the conversation nor be overwritten.
    let Ok(notes) = private_note::read(&opened.keep.dir, opened.thread.id) else {
        opened.keep.notes_unreadable = true;
        return;
    };
    transcript.private_notes = notes;
    for note in &mut transcript.private_notes {
        if let Some(saved) = note.after
            && let Some(entry) = transcript
                .entries
                .iter()
                .find(|e| opened.keep.saved_id(e.id) == saved)
        {
            note.after = Some(entry.id);
        }
    }
}
