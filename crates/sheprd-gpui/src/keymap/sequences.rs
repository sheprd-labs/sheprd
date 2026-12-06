//! The config's `[sequences]` table: one keystroke that runs several steps
//! in order, each a catalog command or text typed into the focused pane.
//!
//! ```toml
//! [sequences.claude]
//! keys = "cmd-alt-c"
//! run = ["new_tab", "text:claude\r"]
//! ```
//!
//! A sequence's keystroke takes precedence over a catalog default or a daemon
//! `[keys]` entry, as a `[keybindings]` entry does; one that a `[keybindings]`
//! entry, a pane key, or another sequence also names is an error. The window
//! runs each step once the one before it has settled (`window::sequence`).

use super::{Binding, CHORD_PREFIX, Claimed, Error, MAX_KEYSTROKES, MAX_PANE_TEXT, TEXT_PREFIX};
use super::{has_modifier, identity, is_function_key, parse_keystroke};
use crate::{
    Result,
    controls::{COMMANDS, Command},
};
use gpui::Keystroke;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

/// More sequences than a keyboard has spare chords.
const MAX_SEQUENCES: usize = 32;

/// A sequence is a short chain, not a script.
const MAX_STEPS: usize = 16;

/// What `[sequences]` claims a keystroke as, in conflict errors.
const OWNER: &str = "sequences";

/// The raw `[sequences]` table, by name.
pub(crate) type SequenceTable = BTreeMap<String, SequenceConfig>;

/// One raw `[sequences.NAME]` entry.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct SequenceConfig {
    /// A keystroke, or a list of them. Left out or empty, the sequence is
    /// unbound.
    pub(crate) keys: Option<Binding>,
    /// The steps, in order.
    pub(crate) run: Vec<String>,
}

/// One step of a sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// A catalog command, as its `[keybindings]` name runs it.
    Command(Command),
    /// Text the focused pane receives as typed, `\r` for Enter.
    Text(String),
}

/// A checked `[sequences.NAME]` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sequence {
    pub(crate) name: String,
    /// The keystrokes GPUI binds to it, as written.
    pub(crate) keys: Vec<String>,
    pub(crate) steps: Arc<[Step]>,
}

/// Checks every entry of `table`, in name order.
pub(crate) fn resolve(table: &SequenceTable) -> Result<Vec<Sequence>> {
    if table.len() > MAX_SEQUENCES {
        return Err(Error::TooManySequences(MAX_SEQUENCES).into());
    }
    table
        .iter()
        .map(|(name, entry)| resolve_one(name, entry))
        .collect()
}

fn resolve_one(name: &str, entry: &SequenceConfig) -> Result<Sequence> {
    if entry.run.is_empty() {
        return Err(Error::EmptySequence(name.to_owned()).into());
    }
    if entry.run.len() > MAX_STEPS {
        return Err(Error::TooManySteps {
            name: name.to_owned(),
            limit: MAX_STEPS,
        }
        .into());
    }
    let steps = entry
        .run
        .iter()
        .map(|step| resolve_step(name, step))
        .collect::<Result<Arc<[Step]>>>()?;
    let keys: Vec<String> = entry
        .keys
        .iter()
        .flat_map(Binding::keystrokes)
        .map(str::to_owned)
        .collect();
    if keys.len() > MAX_KEYSTROKES {
        return Err(Error::TooManySequenceKeys(name.to_owned()).into());
    }
    for key in &keys {
        parse_key(name, key)?;
    }
    Ok(Sequence {
        name: name.to_owned(),
        keys,
        steps,
    })
}

fn resolve_step(name: &str, step: &str) -> Result<Step> {
    // Text is typed as written, spaces included.
    if let Some(text) = step.strip_prefix(TEXT_PREFIX) {
        if text.is_empty() {
            return Err(Error::EmptySequenceText(name.to_owned()).into());
        }
        if text.len() > MAX_PANE_TEXT {
            return Err(Error::SequenceTextTooLong {
                name: name.to_owned(),
                limit: MAX_PANE_TEXT,
            }
            .into());
        }
        return Ok(Step::Text(text.to_owned()));
    }
    COMMANDS
        .iter()
        .find(|info| info.name == step.trim())
        .map(|info| Step::Command(info.command))
        .ok_or_else(|| {
            Error::UnknownSequenceStep {
                name: name.to_owned(),
                step: step.to_owned(),
            }
            .into()
        })
}

/// A sequence key is bound directly: a prefix chord would need the daemon's
/// chord dispatch, which runs catalog commands only.
fn parse_key(name: &str, key: &str) -> Result<Keystroke> {
    if key.starts_with(CHORD_PREFIX) {
        return Err(Error::SequenceChord {
            name: name.to_owned(),
            keystroke: key.to_owned(),
        }
        .into());
    }
    let parsed = parse_keystroke(key).map_err(|source| Error::InvalidSequenceKey {
        name: name.to_owned(),
        keystroke: key.to_owned(),
        source,
    })?;
    if !has_modifier(&parsed) && !is_function_key(&parsed) {
        return Err(Error::SequenceKeyWithoutModifier {
            name: name.to_owned(),
            keystroke: key.to_owned(),
        }
        .into());
    }
    Ok(parsed)
}

/// Adds every sequence key to `claimed`, which already holds the
/// `[keybindings]` and pane keys, so no later layer takes them.
pub(super) fn claim(sequences: &[Sequence], claimed: &mut Claimed) -> Result<()> {
    let mut seen: HashMap<_, &str> = HashMap::new();
    for sequence in sequences {
        for key in &sequence.keys {
            let parsed = parse_key(&sequence.name, key)?;
            let id = identity(&parsed);
            if let Some(&owner) = claimed.get(&id) {
                return Err(Error::SequenceKeyBound {
                    name: sequence.name.clone(),
                    keystroke: key.clone(),
                    owner,
                }
                .into());
            }
            if let Some(first) = seen.insert(id, &sequence.name) {
                return Err(Error::DuplicateSequenceKey {
                    keystroke: key.clone(),
                    first: first.to_owned(),
                    second: sequence.name.clone(),
                }
                .into());
            }
        }
    }
    for sequence in sequences {
        for key in &sequence.keys {
            let parsed = parse_key(&sequence.name, key)?;
            claimed.insert(identity(&parsed), OWNER);
        }
    }
    Ok(())
}
