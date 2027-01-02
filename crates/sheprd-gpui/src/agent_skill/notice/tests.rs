#![allow(clippy::unwrap_used)]
use super::*;
use crate::sidebar::layout_tests::fixture_window;

#[gpui::test]
fn added_skills_are_told_once_and_wait_for_a_message_in_the_way(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(fixture_window);
    view.update(cx, |view, cx| {
        view.active = true;
        view.flash = None;
        view.tell_added_skills(cx);
        assert!(view.flash.is_none(), "nothing was added");

        for computer in ["studio", "relay", "studio"] {
            added(computer.into(), cx);
        }
        view.show_flash(Flash::warning("act on this").sticky(), cx);
        view.tell_added_skills(cx);
        assert_eq!(view.flash.as_ref().unwrap().0.text.as_ref(), "act on this");

        view.flash = None;
        view.tell_added_skills(cx);
        let (flash, _) = view.flash.take().unwrap();
        assert!(flash.sticky && flash.detail.is_some());
        assert!(flash.text.contains("studio, relay"), "{}", flash.text);
        view.tell_added_skills(cx);
        assert!(view.flash.is_none(), "told once");
    });
}
