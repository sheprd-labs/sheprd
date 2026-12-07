//! Undo and redo for a text field. Each step keeps the field's text and
//! selection as they were before an edit. A run of typed characters is one
//! step up to and including the space after a word, and a run of Backspace
//! or Delete presses is one step, as in a native text field. A paste, a cut,
//! or typing over a selection is a step of its own.

use std::ops::Range;

/// Steps kept; the oldest goes first.
const MAX_STEPS: usize = 100;
/// Bytes of text kept across all steps, so a long draft edited many times
/// stays bounded.
const MAX_BYTES: usize = 1 << 20;

/// A field's text and selection at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) text: String,
    pub(crate) anchor: usize,
    pub(crate) cursor: usize,
}

/// The kind of edit the last step began, which the next edit may join.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Run {
    #[default]
    None,
    /// Characters typed in a row, the last ending at `end`.
    Typing { end: usize },
    /// Characters deleted in a row, around `at`.
    Deleting { at: usize },
}

/// One edit, as [`History::record`] classifies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Edit {
    /// One character typed at the caret, with nothing selected.
    Type { at: usize, end: usize, space: bool },
    /// One character deleted, with nothing selected.
    Delete { range: Range<usize> },
    /// Anything else: a paste, a cut, typing over a selection.
    Other,
}

#[derive(Debug, Default)]
pub(crate) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    run: Run,
}

impl History {
    /// Notes an edit about to change the text. `before` is taken only when
    /// the edit starts a new step.
    pub(crate) fn record(&mut self, edit: Edit, before: impl FnOnce() -> Snapshot) {
        let joins = match (self.run, &edit) {
            (Run::Typing { end }, Edit::Type { at, .. }) => end == *at,
            (Run::Deleting { at }, Edit::Delete { range }) => {
                // Backspace deletes before the last spot, Delete after it.
                range.end == at || range.start == at
            }
            _ => false,
        };
        if !joins {
            self.push(before());
        }
        self.redo.clear();
        self.run = match edit {
            // A space ends the word, so the next word is a step of its own.
            Edit::Type { space: true, .. } => Run::None,
            Edit::Type { end, .. } => Run::Typing { end },
            Edit::Delete { range } => Run::Deleting { at: range.start },
            Edit::Other => Run::None,
        };
    }

    /// The state to restore for undo, with `now` kept for redo.
    pub(crate) fn undo(&mut self, now: Snapshot) -> Option<Snapshot> {
        let before = self.undo.pop()?;
        self.redo.push(now);
        self.run = Run::None;
        Some(before)
    }

    /// The state to restore for redo, with `now` kept for undo.
    pub(crate) fn redo(&mut self, now: Snapshot) -> Option<Snapshot> {
        let after = self.redo.pop()?;
        self.undo.push(now);
        self.run = Run::None;
        Some(after)
    }

    fn push(&mut self, snapshot: Snapshot) {
        self.undo.push(snapshot);
        let mut bytes: usize = self.undo.iter().map(|step| step.text.len()).sum();
        while self.undo.len() > MAX_STEPS || (bytes > MAX_BYTES && self.undo.len() > 1) {
            bytes -= self.undo.remove(0).text.len();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
