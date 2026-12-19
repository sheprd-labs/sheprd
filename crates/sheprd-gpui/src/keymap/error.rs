//! Why the configured keybindings or pane keys could not be resolved.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    // keep-sorted start
    #[error("keybindings.{0}: prefix- needs the key typed after the prefix")]
    ChordWithoutKey(&'static str),
    #[error("keybindings: {keystroke:?} is bound to both {first} and {second}")]
    DuplicateKeystroke {
        keystroke: String,
        first: &'static str,
        second: &'static str,
    },
    #[error("pane_keys: {0:?} is listed twice")]
    DuplicatePaneKey(String),
    #[error("sequences: {keystroke:?} is bound to both {first} and {second}")]
    DuplicateSequenceKey {
        keystroke: String,
        first: String,
        second: String,
    },
    #[error("pane_keys.{0:?}: text: needs something to send")]
    EmptyPaneKeyText(String),
    #[error("sequences.{0}: run needs at least one step")]
    EmptySequence(String),
    #[error("sequences.{0}: text: needs something to type")]
    EmptySequenceText(String),
    #[error("keybindings.{command}: invalid keystroke {keystroke:?}")]
    InvalidKeystroke {
        command: &'static str,
        keystroke: String,
        #[source]
        source: gpui::InvalidKeystrokeError,
    },
    #[error("pane_keys: invalid keystroke {keystroke:?}")]
    InvalidPaneKey {
        keystroke: String,
        #[source]
        source: gpui::InvalidKeystrokeError,
    },
    #[error("sequences.{name}: invalid keystroke {keystroke:?}")]
    InvalidSequenceKey {
        name: String,
        keystroke: String,
        #[source]
        source: gpui::InvalidKeystrokeError,
    },
    #[error(
        "keybindings.{command}: {keystroke:?} needs a cmd, ctrl, alt, or fn modifier so typing still reaches the terminal"
    )]
    KeystrokeWithoutModifier {
        command: &'static str,
        keystroke: String,
    },
    #[error("pane_keys: {keystroke:?} is also bound to keybindings.{command}")]
    PaneKeyBound {
        keystroke: String,
        command: &'static str,
    },
    #[error("pane_keys.{keystroke:?}: text may be at most {limit} bytes")]
    PaneKeyTextTooLong { keystroke: String, limit: usize },
    #[error(
        "pane_keys: {0:?} needs a cmd, ctrl, alt, or fn modifier so typing still reaches the terminal"
    )]
    PaneKeyWithoutModifier(String),
    #[error(
        "sequences.{name}: {keystroke:?} is a prefix chord; a sequence needs a direct keystroke"
    )]
    SequenceChord { name: String, keystroke: String },
    #[error("sequences.{name}: {keystroke:?} is already bound to {owner}")]
    SequenceKeyBound {
        name: String,
        keystroke: String,
        owner: &'static str,
    },
    #[error(
        "sequences.{name}: {keystroke:?} needs a cmd, ctrl, alt, or fn modifier so typing still reaches the terminal"
    )]
    SequenceKeyWithoutModifier { name: String, keystroke: String },
    #[error("sequences.{name}: text may be at most {limit} bytes")]
    SequenceTextTooLong { name: String, limit: usize },
    #[error("keybindings.{0} must list at most 8 keystrokes")]
    TooManyKeystrokes(&'static str),
    #[error("pane_keys must list at most {0} keystrokes")]
    TooManyPaneKeys(usize),
    #[error("sequences.{0} must list at most 8 keystrokes")]
    TooManySequenceKeys(String),
    #[error("sequences must list at most {0} sequences")]
    TooManySequences(usize),
    #[error("sequences.{name} must run at most {limit} steps")]
    TooManySteps { name: String, limit: usize },
    #[error("keybindings.{0} is not a command; see the keybindings list in config-gpui.toml")]
    UnknownKeybinding(String),
    #[error("sequences.{name}: {step:?} is neither a command nor text:")]
    UnknownSequenceStep { name: String, step: String },
    #[error("pane_keys.{from:?}: a pane cannot receive {to:?}")]
    UnsendablePaneKey { from: String, to: String },
    // keep-sorted end
}
