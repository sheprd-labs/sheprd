//! `[sequences]`: one keystroke that runs several steps in order.

use super::*;
use crate::keymap::sequences::{SequenceConfig, SequenceTable};

fn table(entries: &[(&str, &str, &[&str])]) -> SequenceTable {
    entries
        .iter()
        .map(|(name, keys, run)| {
            let entry = SequenceConfig {
                keys: Some(one(keys)),
                run: run.iter().map(|step| (*step).to_owned()).collect(),
            };
            ((*name).to_owned(), entry)
        })
        .collect()
}

fn checked(entries: &[(&str, &str, &[&str])]) -> Result<Vec<Sequence>> {
    resolve_sequences(&table(entries))
}

fn keymap(bindings: &[(&str, Binding)], entries: &[(&str, &str, &[&str])]) -> Result<Keymap> {
    let sequences = checked(entries)?;
    Keymap::with_sequences(
        &overrides(bindings),
        &PaneKeys::new(),
        &sequences,
        &no_keys(),
    )
}

#[test]
fn steps_are_commands_or_text_in_order() {
    let sequences = checked(&[("claude", "cmd-alt-c", &["new_tab", "text:claude\r"])]).unwrap();
    assert_eq!(sequences.len(), 1);
    assert_eq!(sequences[0].name, "claude");
    assert_eq!(sequences[0].keys, ["cmd-alt-c"]);
    assert_eq!(
        &*sequences[0].steps,
        [Step::Command(Command::Tab), Step::Text("claude\r".into())]
    );
    let keymap = keymap(&[], &[("claude", "cmd-alt-c", &["new_tab"])]).unwrap();
    assert_eq!(
        keymap.sequence_bindings().collect::<Vec<_>>(),
        [(0, "cmd-alt-c")]
    );
    assert_eq!(keymap.sequence(0).unwrap().name, "claude");
    assert!(keymap.sequence(1).is_none());
}

#[test]
fn a_bad_step_or_key_names_its_sequence() {
    let error = |run: &[&str], key: &str| match checked(&[("s", key, run)]) {
        Err(crate::Error::Keymap(error)) => error,
        other => panic!("{other:?}"),
    };
    assert!(matches!(error(&[], "cmd-alt-c"), Error::EmptySequence(name) if name == "s"));
    assert!(matches!(
        error(&["new_tabb"], "cmd-alt-c"),
        Error::UnknownSequenceStep { step, .. } if step == "new_tabb"
    ));
    assert!(matches!(
        error(&["text:"], "cmd-alt-c"),
        Error::EmptySequenceText(_)
    ));
    let long = format!("text:{}", "a".repeat(MAX_PANE_TEXT + 1));
    assert!(matches!(
        error(&[long.as_str()], "cmd-alt-c"),
        Error::SequenceTextTooLong { .. }
    ));
    assert!(matches!(
        error(&["new_tab"; 17], "cmd-alt-c"),
        Error::TooManySteps { limit: 16, .. }
    ));
    assert!(matches!(
        error(&["new_tab"], "c"),
        Error::SequenceKeyWithoutModifier { .. }
    ));
    assert!(matches!(
        error(&["new_tab"], "prefix-c"),
        Error::SequenceChord { .. }
    ));
    assert!(matches!(
        error(&["new_tab"], "cmd-nonsense-c"),
        Error::InvalidSequenceKey { .. }
    ));
    // Sixteen steps and a function key are fine.
    assert!(checked(&[("s", "f5", &["new_tab"; 16])]).is_ok());
}

#[test]
fn a_sequence_key_takes_over_a_default_shortcut() {
    let shortcut = default("cmd-b");
    let keymap = keymap(&[], &[("s", shortcut, &["new_tab"])]).unwrap();
    assert!(list(&keymap, Command::ToggleSidebar).is_empty());
    assert_eq!(
        keymap.sequence_bindings().collect::<Vec<_>>(),
        [(0, shortcut)]
    );
}

#[test]
fn a_key_bound_twice_is_an_error() {
    assert!(matches!(
        keymap(
            &[("new_tab", one("cmd-alt-c"))],
            &[("s", "cmd-alt-c", &["new_tab"])]
        ),
        Err(crate::Error::Keymap(Error::SequenceKeyBound {
            owner: "new_tab",
            ..
        }))
    ));
    assert!(matches!(
        keymap(
            &[],
            &[("a", "cmd-alt-c", &["new_tab"]), ("b", "alt-cmd-c", &["new_tab"])]
        ),
        Err(crate::Error::Keymap(Error::DuplicateSequenceKey { first, second, .. }))
            if first == "a" && second == "b"
    ));
}
