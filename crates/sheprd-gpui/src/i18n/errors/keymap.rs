//! Keybindings, the app's and a host's: `error-keymap.ftl`. Keystrokes are
//! quoted as the `Display` quotes them, with `{:?}`.

use super::Localize;
use crate::{
    i18n::fl,
    keymap::{Error, daemon},
};

fn quoted(text: &str) -> String {
    format!("{text:?}")
}

impl Localize for Error {
    fn localize(&self) -> String {
        match self {
            // keep-sorted start
            Self::ChordWithoutKey(command) => {
                fl!("error-keymap-chord-without-key", command = *command)
            }
            Self::DuplicateKeystroke {
                keystroke,
                first,
                second,
            } => fl!(
                "error-keymap-duplicate-keystroke",
                keystroke = quoted(keystroke),
                first = *first,
                second = *second
            ),
            Self::DuplicatePaneKey(keystroke) => fl!(
                "error-keymap-duplicate-pane-key",
                keystroke = quoted(keystroke)
            ),
            Self::DuplicateSequenceKey {
                keystroke,
                first,
                second,
            } => fl!(
                "error-keymap-duplicate-sequence-key",
                keystroke = quoted(keystroke),
                first = first.as_str(),
                second = second.as_str()
            ),
            Self::EmptyPaneKeyText(keystroke) => fl!(
                "error-keymap-empty-pane-key-text",
                keystroke = quoted(keystroke)
            ),
            Self::EmptySequence(name) => {
                fl!("error-keymap-empty-sequence", name = name.as_str())
            }
            Self::EmptySequenceText(name) => {
                fl!("error-keymap-empty-sequence-text", name = name.as_str())
            }
            Self::InvalidKeystroke {
                command, keystroke, ..
            } => fl!(
                "error-keymap-invalid-keystroke",
                command = *command,
                keystroke = quoted(keystroke)
            ),
            Self::InvalidPaneKey { keystroke, .. } => fl!(
                "error-keymap-invalid-pane-key",
                keystroke = quoted(keystroke)
            ),
            Self::InvalidSequenceKey {
                name, keystroke, ..
            } => fl!(
                "error-keymap-invalid-sequence-key",
                name = name.as_str(),
                keystroke = quoted(keystroke)
            ),
            Self::KeystrokeWithoutModifier { command, keystroke } => fl!(
                "error-keymap-keystroke-without-modifier",
                command = *command,
                keystroke = quoted(keystroke)
            ),
            Self::PaneKeyBound { keystroke, command } => fl!(
                "error-keymap-pane-key-bound",
                keystroke = quoted(keystroke),
                command = *command
            ),
            Self::PaneKeyTextTooLong { keystroke, limit } => fl!(
                "error-keymap-pane-key-text-too-long",
                keystroke = quoted(keystroke),
                limit = *limit
            ),
            Self::PaneKeyWithoutModifier(keystroke) => fl!(
                "error-keymap-pane-key-without-modifier",
                keystroke = quoted(keystroke)
            ),
            Self::SequenceChord { name, keystroke } => fl!(
                "error-keymap-sequence-chord",
                name = name.as_str(),
                keystroke = quoted(keystroke)
            ),
            Self::SequenceKeyBound {
                name,
                keystroke,
                owner,
            } => fl!(
                "error-keymap-sequence-key-bound",
                name = name.as_str(),
                keystroke = quoted(keystroke),
                owner = *owner
            ),
            Self::SequenceKeyWithoutModifier { name, keystroke } => fl!(
                "error-keymap-sequence-key-without-modifier",
                name = name.as_str(),
                keystroke = quoted(keystroke)
            ),
            Self::SequenceTextTooLong { name, limit } => fl!(
                "error-keymap-sequence-text-too-long",
                name = name.as_str(),
                limit = *limit
            ),
            Self::TooManyKeystrokes(command) => {
                fl!("error-keymap-too-many-keystrokes", command = *command)
            }
            Self::TooManyPaneKeys(limit) => fl!("error-keymap-too-many-pane-keys", limit = *limit),
            Self::TooManySequenceKeys(name) => {
                fl!("error-keymap-too-many-sequence-keys", name = name.as_str())
            }
            Self::TooManySequences(limit) => {
                fl!("error-keymap-too-many-sequences", limit = *limit)
            }
            Self::TooManySteps { name, limit } => fl!(
                "error-keymap-too-many-steps",
                name = name.as_str(),
                limit = *limit
            ),
            Self::UnknownKeybinding(command) => {
                fl!(
                    "error-keymap-unknown-keybinding",
                    command = command.as_str()
                )
            }
            Self::UnknownSequenceStep { name, step } => fl!(
                "error-keymap-unknown-sequence-step",
                name = name.as_str(),
                step = quoted(step)
            ),
            Self::UnsendablePaneKey { from, to } => fl!(
                "error-keymap-unsendable-pane-key",
                from = quoted(from),
                to = quoted(to)
            ),
            // keep-sorted end
        }
    }
}

impl Localize for daemon::Error {
    fn localize(&self) -> String {
        match self {
            // keep-sorted start
            Self::Missing => fl!("error-keymap-daemon-missing"),
            Self::NoKeys => fl!("error-keymap-daemon-no-keys"),
            // The parser's own diagnostic.
            Self::Parse(error) => fl!("error-keymap-daemon-parse", error = error.to_string()),
            Self::TooLarge { max } => fl!("error-keymap-daemon-too-large", max = *max),
            // keep-sorted end
        }
    }
}
