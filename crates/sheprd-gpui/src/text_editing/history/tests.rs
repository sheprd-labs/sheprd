//! Undo and redo through the editing model the fields share.

use super::{MAX_BYTES, MAX_STEPS};
use crate::text_editing::{Editing, Newlines};

fn type_text(edit: &mut Editing, text: &str) {
    for ch in text.chars() {
        edit.replace(None, &ch.to_string(), false, None, Newlines::Keep);
    }
}

fn backspace(edit: &mut Editing) {
    let offset = edit.previous();
    edit.select_for_delete(offset);
    edit.replace(None, "", false, None, Newlines::Keep);
}

fn paste(edit: &mut Editing, text: &str) {
    edit.replace(None, text, false, None, Newlines::Keep);
}

#[test]
fn typing_undoes_a_word_at_a_time_and_redoes_it() {
    let mut edit = Editing::default();
    type_text(&mut edit, "hello world");
    assert!(edit.undo());
    assert_eq!(edit.text, "hello ");
    assert_eq!(edit.cursor, 6);
    assert!(edit.undo());
    assert_eq!(edit.text, "");
    assert!(!edit.undo(), "nothing is left to undo");
    assert!(edit.redo());
    assert_eq!(edit.text, "hello ");
    assert!(edit.redo());
    assert_eq!(edit.text, "hello world");
    assert_eq!(edit.cursor, 11);
    assert!(!edit.redo());
}

#[test]
fn a_run_of_backspaces_is_one_step_and_a_paste_its_own() {
    let mut edit = Editing::default();
    paste(&mut edit, "abcdef");
    for _ in 0..3 {
        backspace(&mut edit);
    }
    assert_eq!(edit.text, "abc");
    paste(&mut edit, "XY");
    assert!(edit.undo());
    assert_eq!(edit.text, "abc");
    assert!(edit.undo());
    assert_eq!(edit.text, "abcdef");
    assert!(edit.undo());
    assert_eq!(edit.text, "");
}

#[test]
fn a_new_edit_after_undo_drops_what_redo_had() {
    let mut edit = Editing::default();
    paste(&mut edit, "one");
    paste(&mut edit, " two");
    assert!(edit.undo());
    paste(&mut edit, " three");
    assert!(!edit.redo());
    assert_eq!(edit.text, "one three");
}

#[test]
fn typing_somewhere_else_starts_a_step() {
    let mut edit = Editing::default();
    type_text(&mut edit, "ab");
    edit.select_to(0, false);
    type_text(&mut edit, "x");
    assert_eq!(edit.text, "xab");
    assert!(edit.undo());
    assert_eq!(edit.text, "ab");
}

#[test]
fn an_input_methods_composition_undoes_as_one_step() {
    let mut edit = Editing::default();
    paste(&mut edit, "a");
    edit.replace(None, "n", true, None, Newlines::Keep);
    edit.replace(None, "ni", true, None, Newlines::Keep);
    // Undo waits while the composition is open.
    assert!(!edit.undo());
    edit.replace(None, "\u{4f60}", false, None, Newlines::Keep);
    assert_eq!(edit.text, "a\u{4f60}");
    assert!(edit.undo());
    assert_eq!(edit.text, "a");
}

#[test]
fn history_keeps_only_the_latest_steps() {
    let mut edit = Editing::default();
    for _ in 0..MAX_STEPS + 20 {
        paste(&mut edit, "x");
        edit.select_to(edit.text.len(), false);
        paste(&mut edit, " ");
    }
    let mut undone = 0;
    while edit.undo() {
        undone += 1;
    }
    assert_eq!(undone, MAX_STEPS);
}

#[test]
fn a_one_character_paste_does_not_join_the_word_before_it() {
    let mut edit = Editing::default();
    type_text(&mut edit, "abc");
    edit.own_step();
    paste(&mut edit, "x");
    assert!(edit.undo());
    assert_eq!(edit.text, "abc");
}

#[test]
fn undoing_backspace_puts_back_the_caret_not_a_selection() {
    let mut edit = Editing::default();
    paste(&mut edit, "abc");
    let offset = edit.previous();
    edit.select_for_delete(offset);
    paste(&mut edit, "");
    assert!(edit.undo());
    assert_eq!((edit.text.as_str(), edit.selection()), ("abc", 3..3));
}

#[test]
fn a_canceled_composition_leaves_history_as_it_was() {
    let mut edit = Editing::default();
    paste(&mut edit, "one");
    paste(&mut edit, " two");
    assert!(edit.undo());
    edit.replace(None, "n", true, None, Newlines::Keep);
    edit.replace(None, "", true, None, Newlines::Keep);
    assert_eq!(edit.text, "one");
    assert!(edit.redo(), "a canceled composition keeps redo");
    assert!(edit.undo());
    assert!(edit.undo());
    assert_eq!(edit.text, "");
}

#[test]
fn a_composition_kept_by_unmark_is_one_step() {
    let mut edit = Editing::default();
    edit.replace(None, "ni", true, None, Newlines::Keep);
    edit.unmark();
    assert!(edit.undo());
    assert_eq!(edit.text, "");
}

#[test]
fn large_text_never_stays_in_either_stack_past_the_bound() {
    let big = "x".repeat(MAX_BYTES + 1);
    let mut edit = Editing::default();
    paste(&mut edit, "small");
    edit.select_to(0, false);
    edit.anchor = edit.text.len();
    paste(&mut edit, &big);
    // The step before the paste is small and stays.
    assert!(edit.undo());
    assert_eq!(edit.text, "small");
    // The large text would go to redo, so it is not kept.
    assert!(!edit.redo());
    let bytes = |stack: &Vec<super::Snapshot>| stack.iter().map(|s| s.text.len()).sum::<usize>();
    assert!(bytes(&edit.history.undo) + bytes(&edit.history.redo) <= MAX_BYTES);
}
