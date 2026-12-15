//! Undo and redo keys in the composer.

use super::*;

fn keys(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

#[gpui::test]
fn undo_and_redo_keys_step_through_typed_words(cx: &mut TestAppContext) {
    let (input, cx) = field(cx);
    cx.simulate_input("fix the bug");
    cx.simulate_keystrokes(keys("cmd-z", "ctrl-z"));
    assert_eq!(
        input.read_with(cx, |input, _| input.text().to_owned()),
        "fix the "
    );
    cx.simulate_keystrokes(keys("cmd-z cmd-z", "ctrl-z ctrl-z"));
    assert_eq!(input.read_with(cx, |input, _| input.text().to_owned()), "");
    cx.simulate_keystrokes(keys("cmd-shift-z", "ctrl-shift-z"));
    assert_eq!(
        input.read_with(cx, |input, _| input.text().to_owned()),
        "fix "
    );
    cx.simulate_keystrokes(keys("cmd-shift-z cmd-shift-z", "ctrl-y ctrl-y"));
    assert_eq!(
        input.read_with(cx, |input, _| input.text().to_owned()),
        "fix the bug"
    );
}
