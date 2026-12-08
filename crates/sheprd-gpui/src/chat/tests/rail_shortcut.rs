use super::{
    overlay::{attach_with, open, poll},
    timeline::conversation,
    *,
};
use gpui::{Modifiers, TestAppContext};
use sheprd_client::ConnectTarget;

#[gpui::test]
fn the_chat_sidebar_shortcut_toggles_the_panel_and_keeps_composer_focus(cx: &mut TestAppContext) {
    let (view, _peer, cx) = open(cx, ConnectTarget::Local);
    cx.update(|_, cx| crate::bind_keys(cx));
    let program = Program::new();
    let _stream = attach_with(&view, &program, conversation(true), cx);
    let input = view.read_with(cx, |view, _| {
        view.chats.pane("w1:p1").unwrap().composer.clone().unwrap()
    });
    let key = crate::controls::platform_default("cmd-alt-r");

    assert!(cx.debug_bounds("chat-rail").is_some());
    cx.simulate_keystrokes(key);
    cx.update(|window, cx| assert!(input.read(cx).focus.is_focused(window)));
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-rail").is_none());

    let toggle = cx.debug_bounds("chat-rail-toggle").unwrap();
    cx.simulate_click(toggle.center(), Modifiers::default());
    poll(&view, &program, cx);
    assert!(cx.debug_bounds("chat-rail").is_some());

    for open in [false, true] {
        cx.simulate_keystrokes(key);
        poll(&view, &program, cx);
        assert_eq!(cx.debug_bounds("chat-rail").is_some(), open);
    }
}
