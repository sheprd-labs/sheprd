//! The editing model the app's text fields share: grapheme-aware caret and
//! selection, UTF-16 mapping for the platform's input APIs, and replacing
//! text with or without newlines. Single-line fields drop line breaks; the
//! multi-line composer keeps them.

use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

mod history;
use history::{Edit, History, Snapshot};

/// Whether replaced text keeps its newlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Newlines {
    /// Every line break and carriage return is dropped.
    Strip,
    /// Line endings are normalized to `\n`.
    Keep,
}

/// What replaced text becomes for `newlines`.
pub(crate) fn normalize(text: &str, newlines: Newlines) -> String {
    match newlines {
        Newlines::Strip => text
            .chars()
            .filter(|ch| !matches!(ch, '\r' | '\n'))
            .collect(),
        Newlines::Keep => {
            let mut out = String::with_capacity(text.len());
            let mut chars = text.chars().peekable();
            while let Some(ch) = chars.next() {
                match ch {
                    '\r' => {
                        out.push('\n');
                        if chars.peek() == Some(&'\n') {
                            chars.next();
                        }
                    }
                    _ => out.push(ch),
                }
            }
            out
        }
    }
}

// Internal offsets are UTF-8 boundaries; only the platform input API uses UTF-16.
#[derive(Default)]
pub(crate) struct Editing {
    pub(crate) text: String,
    pub(crate) anchor: usize,
    pub(crate) cursor: usize,
    pub(crate) marked: Option<Range<usize>>,
    /// Undo and redo. Setting a field's text from code starts a new one.
    pub(crate) history: History,
}

pub(crate) fn from_utf16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= offset {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

pub(crate) fn to_utf16(text: &str, offset: usize) -> usize {
    text[..offset].encode_utf16().count()
}

pub(crate) fn byte_range(text: &str, range: Range<usize>) -> Range<usize> {
    // Clamp out-of-bounds requests and round split surrogate pairs forward.
    from_utf16(text, range.start.min(range.end))..from_utf16(text, range.start.max(range.end))
}

impl Editing {
    pub(crate) fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    pub(crate) fn select_to(&mut self, offset: usize, extend: bool) {
        self.cursor = offset;
        if !extend {
            self.anchor = offset;
        }
    }

    // Grapheme boundaries of the whole text, so arrows and deletion never
    // split what reads as one character: an accented letter, an emoji
    // sequence, a Hangul syllable. A slice would start a cluster of its own
    // at the cursor, splitting a letter from the accent typed before it.
    pub(crate) fn boundaries(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain([self.text.len()])
    }

    pub(crate) fn previous(&self) -> usize {
        self.boundaries().rfind(|i| *i < self.cursor).unwrap_or(0)
    }

    pub(crate) fn next(&self) -> usize {
        self.boundaries()
            .find(|i| *i > self.cursor)
            .unwrap_or(self.cursor)
    }

    /// The first boundary at or after `offset`, where an edit leaves the
    /// caret when what it inserted joins the cluster after it.
    fn boundary_from(&self, offset: usize) -> usize {
        self.boundaries()
            .find(|i| *i >= offset)
            .unwrap_or(self.text.len())
    }

    pub(crate) fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        composing: bool,
        selection: Option<Range<usize>>,
        newlines: Newlines,
    ) -> bool {
        let range = range
            .map(|r| byte_range(&self.text, r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let inserted = normalize(text, newlines);
        let changed = self.text[range.clone()] != inserted;
        if changed {
            self.note_edit(&range, &inserted, composing);
        }
        self.text.replace_range(range.clone(), &inserted);
        self.marked = (composing && !inserted.is_empty())
            .then_some(range.start..range.start + inserted.len());
        self.cursor = range.start + inserted.len();
        if !composing {
            self.cursor = self.boundary_from(self.cursor);
        }
        self.anchor = self.cursor;
        if composing && let Some(selection) = selection {
            // IME selection is relative to the supplied text, not the whole buffer.
            // Map through newline handling as well as UTF-16 conversion.
            let upto = |end: usize| normalize(&text[..from_utf16(text, end)], newlines).len();
            self.anchor = range.start + upto(selection.start);
            self.cursor = range.start + upto(selection.end);
        }
        changed
    }

    /// Records the edit of `range` to `inserted` in the undo history. An
    /// input method's composition is one step, taken when it begins.
    fn note_edit(&mut self, range: &Range<usize>, inserted: &str, composing: bool) {
        if self.marked.is_some() {
            // Composing on, or committing what was composed.
            return;
        }
        let one = |text: &str| text.graphemes(true).nth(1).is_none() && !text.is_empty();
        let edit = if composing {
            Edit::Other
        } else if range.is_empty() && one(inserted) {
            Edit::Type {
                at: range.start,
                end: range.start + inserted.len(),
                space: inserted.chars().all(char::is_whitespace),
            }
        } else if inserted.is_empty() && one(&self.text[range.clone()]) {
            Edit::Delete {
                range: range.clone(),
            }
        } else {
            Edit::Other
        };
        self.history.record(edit, || Snapshot {
            text: self.text.clone(),
            anchor: self.anchor,
            cursor: self.cursor,
        });
    }

    /// Puts back the text and selection before the last step. False when
    /// there is none, or while an input method is composing.
    pub(crate) fn undo(&mut self) -> bool {
        if self.marked.is_some() {
            return false;
        }
        let now = self.snapshot();
        self.history
            .undo(now)
            .map(|before| self.restore(before))
            .is_some()
    }

    /// Puts back what the last undo took away.
    pub(crate) fn redo(&mut self) -> bool {
        if self.marked.is_some() {
            return false;
        }
        let now = self.snapshot();
        self.history
            .redo(now)
            .map(|after| self.restore(after))
            .is_some()
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            anchor: self.anchor,
            cursor: self.cursor,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        let clamp = |offset: usize| offset.min(snapshot.text.len());
        self.anchor = clamp(snapshot.anchor);
        self.cursor = clamp(snapshot.cursor);
        self.text = snapshot.text;
        self.marked = None;
    }
}
