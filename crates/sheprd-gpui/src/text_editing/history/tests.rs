//! Undo and redo through the editing model the fields share.

use super::MAX_STEPS;
use crate::text_editing::{Editing, Newlines};

fn type_text(edit: &mut Editing, text: &str) {
    for ch in text.chars() {
        edit.replace(None, &ch.to_string(), false, None, Newlines::Keep);
    }
}

fn backspace(edit: &mut Editing) {
    let at = edit.cursor;
    edit.select_to(edit.previous(), false);
    edit.anchor = at;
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
