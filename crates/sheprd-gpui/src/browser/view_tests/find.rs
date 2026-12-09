use super::*;
use crate::controls::Command;

#[gpui::test]
fn find_opens_in_the_browser_and_escape_closes_it(cx: &mut gpui::TestAppContext) {
    let (view, cx) = window(cx);
    cx.update(|_, cx| crate::bind_keys(cx));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.command(Command::NewBrowserTab, window, cx)
        });
    });
    draw(cx);
    cx.simulate_keystrokes("cmd-f");
    draw(cx);
    assert!(cx.debug_bounds("find-bar").is_some());
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(cx.debug_bounds("find-bar").is_none());
}
