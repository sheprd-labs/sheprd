//! What waits while a window enters full screen.
use super::super::{FULL_SCREEN_LIMIT, enter as enter_full_screen, new_window, restored};
use super::*;
use crate::i18n::fl;
use async_channel::Sender;
use sheprd_client::ConnectTarget;
use std::{cell::RefCell, rc::Rc, time::Duration};

type Entered = Rc<RefCell<Vec<Sender<bool>>>>;

/// Opens a window as one that enters full screen, which the test ends. Each
/// try adds its sender; the second one also logs "again".
fn enter(entry: &'static str, entered: &Entered, cx: &mut gpui::App) {
    enter_within(FULL_SCREEN_LIMIT, entry, entered, cx);
}

fn enter_within(limit: Duration, entry: &'static str, entered: &Entered, cx: &mut gpui::App) {
    let entered = entered.clone();
    window(
        WindowOptions::default(),
        |_, cx| cx.new(|_| Empty),
        move |opened, cx| {
            assert!(opened.is_ok());
            log(entry, cx);
            let tries = entered.clone();
            enter_full_screen(
                move |sender| entered.borrow_mut().push(sender),
                move |sender, cx| {
                    log("again", cx);
                    tries.borrow_mut().push(sender);
                    Some(())
                },
                limit,
                cx,
            );
        },
        cx,
    );
}

fn entries(cx: &mut TestAppContext) -> Vec<&'static str> {
    cx.run_until_parked();
    cx.update(|cx| cx.global::<Log>().0.clone())
}

#[gpui::test]
fn each_window_enters_full_screen_before_the_next_one_opens(cx: &mut TestAppContext) {
    let entered = Entered::default();
    cx.update(|cx| {
        enter("first", &entered, cx);
        let second = entered.clone();
        settled(move |cx| enter("second", &second, cx), cx);
        settled(|cx| open("third", cx), cx);
    });
    assert_eq!(entries(cx), ["first"]);
    assert!(entered.borrow()[0].try_send(true).is_ok());
    assert_eq!(entries(cx), ["first", "second"]);
    assert!(entered.borrow()[1].try_send(true).is_ok());
    assert_eq!(entries(cx), ["first", "second", "third"]);

    // The limits pass later without a further effect.
    cx.executor().advance_clock(FULL_SCREEN_LIMIT);
    cx.update(|cx| settled(|cx| log("at once", cx), cx));
    assert_eq!(entries(cx), ["first", "second", "third", "at once"]);
}

#[gpui::test]
fn a_refused_full_screen_holds_the_next_window_only_until_the_limit(cx: &mut TestAppContext) {
    let entered = Entered::default();
    cx.update(|cx| {
        enter("first", &entered, cx);
        settled(|cx| open("second", cx), cx);
    });
    assert_eq!(entries(cx), ["first"]);
    let just_before = FULL_SCREEN_LIMIT - Duration::from_millis(1);
    cx.executor().advance_clock(just_before);
    assert_eq!(entries(cx), ["first"]);
    cx.executor().advance_clock(Duration::from_millis(1));
    assert_eq!(entries(cx), ["first", "second", "again"]);
}

#[gpui::test]
fn a_window_that_did_not_enter_is_asked_once_more_after_all_others(cx: &mut TestAppContext) {
    let entered = Entered::default();
    cx.update(|cx| {
        enter("first", &entered, cx);
        let second = entered.clone();
        settled(move |cx| enter("second", &second, cx), cx);
        settled(|cx| open("third", cx), cx);
    });
    assert_eq!(entries(cx), ["first"]);
    cx.executor().advance_clock(FULL_SCREEN_LIMIT);
    assert_eq!(entries(cx), ["first", "second"]);
    assert!(entered.borrow()[1].try_send(true).is_ok());
    let all = ["first", "second", "third", "again"];
    assert_eq!(entries(cx), all);

    // What is asked for now waits for the second try as for the first.
    cx.update(|cx| settled(|cx| log("later", cx), cx));
    assert_eq!(entries(cx), all);
    // It fails too, and there is no third one.
    cx.executor().advance_clock(FULL_SCREEN_LIMIT);
    assert_eq!(entries(cx).last(), Some(&"later"));
    cx.executor().advance_clock(FULL_SCREEN_LIMIT * 3);
    assert_eq!(entries(cx).len(), 5);
    assert_eq!(entered.borrow().len(), 3);
}

/// As while the screen is locked: no time passes, and the second try still
/// comes after all the others.
#[gpui::test]
fn windows_with_no_time_to_enter_hold_nothing_back(cx: &mut TestAppContext) {
    let entered = Entered::default();
    cx.update(|cx| {
        enter_within(Duration::ZERO, "first", &entered, cx);
        for entry in ["second", "third", "fourth"] {
            let entered = entered.clone();
            restored(
                move |cx| enter_within(Duration::ZERO, entry, &entered, cx),
                cx,
            );
        }
        settled(|cx| log("asked", cx), cx);
    });
    let all = ["first", "second", "third", "fourth", "asked", "again"];
    assert_eq!(entries(cx), all);
}

#[gpui::test]
fn a_window_not_asked_again_holds_nothing_back(cx: &mut TestAppContext) {
    cx.update(|cx| {
        enter_full_screen(|_| (), |_, _| None::<()>, FULL_SCREEN_LIMIT, cx);
        settled(|cx| log("next", cx), cx);
    });
    cx.executor().advance_clock(FULL_SCREEN_LIMIT);
    assert_eq!(entries(cx), ["next"]);
    cx.update(|cx| settled(|cx| log("at once", cx), cx));
    assert_eq!(entries(cx), ["next", "at once"]);
}

/// The real rule, by what the window is opened with.
#[gpui::test]
fn only_a_window_opened_in_full_screen_holds_the_next_one(cx: &mut TestAppContext) {
    fn opened_as(bounds: fn(gpui::Bounds<gpui::Pixels>) -> gpui::WindowBounds, cx: &mut gpui::App) {
        let options = WindowOptions {
            window_bounds: Some(bounds(gpui::Bounds::maximized(None, cx))),
            ..WindowOptions::default()
        };
        window(options, |_, cx| cx.new(|_| Empty), |_, _| {}, cx);
    }
    cx.update(|cx| {
        log("start", cx);
        opened_as(gpui::WindowBounds::Windowed, cx);
        settled(|cx| log("after a normal one", cx), cx);
    });
    assert_eq!(entries(cx), ["start", "after a normal one"]);
    cx.update(|cx| {
        opened_as(gpui::WindowBounds::Fullscreen, cx);
        settled(|cx| log("after a full-screen one", cx), cx);
    });
    let held = entries(cx).len() == 2;
    assert_eq!(held, cfg!(target_os = "macos"));
    cx.executor().advance_clock(FULL_SCREEN_LIMIT);
    assert_eq!(entries(cx).len(), 3);
}

/// A main window, and what its flash says.
fn main_window(cx: &mut TestAppContext) -> gpui::WindowHandle<crate::SheprdWindow> {
    cx.add_window(crate::sidebar::layout_tests::fixture_window)
}

fn said(
    window: gpui::WindowHandle<crate::SheprdWindow>,
    cx: &mut TestAppContext,
) -> Option<String> {
    let flash = window.update(cx, |view, _, _| view.flash.clone());
    flash
        .ok()
        .flatten()
        .map(|(flash, _)| flash.inline_text().to_string())
}

#[gpui::test]
fn what_is_asked_for_meanwhile_says_at_once_that_it_waits(cx: &mut TestAppContext) {
    let shown = main_window(cx);
    let entered = Entered::default();
    cx.update(|cx| {
        enter("first", &entered, cx);
        let second = entered.clone();
        restored(move |cx| enter("second", &second, cx), cx);
    });
    assert_eq!(entries(cx), ["first"]);
    // Restoring alone is nothing the person asked for.
    assert_eq!(said(shown, cx), None);

    // Asked for from the window's own update, as a key press is.
    let _ = shown.update(cx, |_, _, cx| settled(|cx| log("asked", cx), cx));
    let waits = fl!("opening-waits");
    let says = |left: usize| Some(format!("{waits} · {}", fl!("opening-left", count = left)));
    assert_eq!(said(shown, cx), says(2));
    assert_eq!(entries(cx), ["first"]);

    assert!(entered.borrow()[0].try_send(true).is_ok());
    assert_eq!(entries(cx), ["first", "second"]);
    assert_eq!(said(shown, cx), says(1));
    assert!(entered.borrow()[1].try_send(true).is_ok());
    assert_eq!(entries(cx), ["first", "second", "asked"]);
    assert_eq!(said(shown, cx), None);
}

#[gpui::test]
fn new_window_pressed_again_while_it_waits_opens_one(cx: &mut TestAppContext) {
    let shown = main_window(cx);
    let entered = Entered::default();
    let press = |cx: &mut gpui::App| {
        new_window(ConnectTarget::Local, |cx| open("new", cx), cx);
    };
    cx.update(|cx| enter("first", &entered, cx));
    assert_eq!(entries(cx), ["first"]);
    cx.update(press);
    cx.update(press);
    assert!(said(shown, cx).is_some());
    // The next press is answered too, after the flash is gone.
    let _ = shown.update(cx, |view, _, _| view.flash = None);
    cx.update(press);
    assert!(said(shown, cx).is_some());
    assert!(entered.borrow()[0].try_send(true).is_ok());
    assert_eq!(entries(cx), ["first", "new"]);

    // With nothing in full screen to wait for, each press opens one.
    cx.update(|cx| {
        press(cx);
        press(cx);
        press(cx);
    });
    assert_eq!(entries(cx).len(), 5);
    assert_eq!(said(shown, cx), None);
}
