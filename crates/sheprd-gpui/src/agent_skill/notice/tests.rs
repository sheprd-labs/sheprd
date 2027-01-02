#![allow(clippy::unwrap_used)]
use super::*;
use crate::sidebar::layout_tests::fixture_window;

fn text(view: &SheprdWindow) -> Option<String> {
    let (flash, _) = view.flash.as_ref()?;
    Some(flash.text.to_string())
}

#[gpui::test]
fn added_skills_are_told_until_the_user_closes_the_message(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(fixture_window);
    view.update(cx, |view, cx| {
        view.active = true;
        view.flash = None;
        view.tell_added_skills(cx);
        assert!(view.flash.is_none(), "nothing was added");

        for computer in ["studio", "relay", "studio"] {
            added(computer.into(), cx);
        }
        // Another message is not cut short.
        view.show_flash(Flash::success("copied"), cx);
        view.tell_added_skills(cx);
        assert_eq!(text(view).unwrap(), "copied");
        view.dismiss_flash(cx);
        view.tell_added_skills(cx);
        assert!(text(view).unwrap().contains("studio, relay"));
        assert!(view.flash.as_ref().unwrap().0.sticky);

        // One that replaces it, such as copying text, only delays it.
        view.show_flash(Flash::success("copied"), cx);
        view.dismiss_flash(cx);
        view.tell_added_skills(cx);
        assert!(text(view).unwrap().contains("studio, relay"));

        // A computer that joins while it is up is named too.
        added("box".into(), cx);
        view.tell_added_skills(cx);
        assert!(text(view).unwrap().contains("studio, relay, box"));

        view.close_flash(cx);
        view.tell_added_skills(cx);
        assert!(view.flash.is_none(), "closed for good");
    });
}

#[gpui::test]
fn closing_it_keeps_a_computer_it_did_not_name(cx: &mut gpui::TestAppContext) {
    let (view, cx) = cx.add_window_view(fixture_window);
    view.update(cx, |view, cx| {
        view.active = true;
        view.flash = None;
        added("studio".into(), cx);
        view.tell_added_skills(cx);
        added("relay".into(), cx);
        view.close_flash(cx);
        view.tell_added_skills(cx);
        let shown = text(view).unwrap();
        assert!(shown.contains("relay") && !shown.contains("studio"));

        // Closed in another window, it leaves this one.
        seen(&["relay".into()], cx);
        view.tell_added_skills(cx);
        assert!(view.flash.is_none());
    });
}
