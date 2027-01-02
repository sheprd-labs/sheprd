#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::*;
use crate::{
    luau_window::Feed,
    sidebar::layout_tests::fixture_window,
    updater::{Disabled, State},
};
use gpui::{AnyWindowHandle, Entity, TestAppContext};
use moonframe::{Data, Handle, Native as _};
use std::path::Path;

/// What reached Moonframe, as its events print.
type Heard = Arc<Mutex<Vec<String>>>;

/// Feeds whose `sheprd` provider has started, and what it publishes.
fn started(lines: &Lines) -> (Feeds, Heard) {
    let heard = Heard::default();
    let said = heard.clone();
    let handle = Handle::new(
        "sheprd",
        Path::new("."),
        Data::Nil,
        Arc::new(move |event| said.lock().unwrap().push(format!("{event:?}"))),
    );
    let mut main = Feed::new(lines.clone());
    main.start(&handle).unwrap();
    let quiet = || Feed::new(lines.clone());
    let feeds = Feeds {
        agents: quiet(),
        details_scopes: Default::default(),
        device_load: quiet(),
        load: quiet(),
        main,
        new_worktree: quiet(),
        offered_layouts: quiet(),
        theme: quiet(),
    };
    (feeds, heard)
}

/// Another of the app's windows, numbered `number`, on a fixture. Only the
/// first has the updater, as in the app.
fn open(
    windows: &Windows,
    number: u64,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<SheprdWindow>) {
    let handle = cx.add_window(|window, cx| {
        let mut view = fixture_window(window, cx);
        view.hosted = true;
        if number > 0 {
            view.updater = Updater::secondary();
        }
        view
    });
    let view = handle.root(cx).unwrap();
    let host = Host::for_test(view.clone());
    handle
        .update(cx, |_, window, cx| {
            let windows = windows.clone();
            window.defer(cx, move |window, cx| {
                windows.serve(number, host, window, cx);
            });
        })
        .unwrap();
    (handle.into(), view)
}

/// How many times each of windows 0 and 1 was published to since the last look.
fn published(heard: &Heard) -> [usize; 2] {
    let heard = std::mem::take(&mut *heard.lock().unwrap());
    assert!(
        heard.iter().all(|event| event.starts_with("PublishedTo")),
        "a window's state is never everyone's: {heard:?}"
    );
    [0, 1].map(|window| {
        let to = format!("window: {window},");
        heard.iter().filter(|event| event.contains(&to)).count()
    })
}

#[gpui::test]
fn each_window_has_its_own_state_and_actions(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let lines = Lines::default();
    let (feeds, heard) = started(&lines);
    let scopes = feeds.details_scopes.clone();
    let windows = Windows::new(feeds, lines.clone(), None, ConnectTarget::Local);
    let (first, one) = open(&windows, 0, cx);
    let (_, two) = open(&windows, 1, cx);
    cx.run_until_parked();
    assert!(published(&heard).iter().all(|times| *times > 0));

    // What a mod asks happens in its own window.
    lines.act(Some(1), Action::HeaderTrailing(96.));
    cx.run_until_parked();
    let room = |cx: &mut TestAppContext| {
        [&one, &two].map(|view| view.read_with(cx, |view, _| view.switcher_room))
    };
    assert_eq!(room(cx), [0., 96.]);

    // A change in one is published to that one alone.
    published(&heard);
    one.update(cx, |view, cx| {
        view.live.snapshot = Some(Arc::new(crate::sidebar::layout_tests::snapshot(3)));
        cx.notify();
    });
    lines.wake();
    cx.run_until_parked();
    let [changed, other] = published(&heard);
    assert!(changed > 0);
    assert_eq!(other, 0);

    // Closing one leaves the other working, and nothing of the closed one.
    let forget = windows.clone();
    cx.update(|cx| {
        cx.on_window_closed(move |cx, id| forget.closed(id, cx))
            .detach()
    });
    let gone = one.downgrade();
    drop(one);
    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(gone.upgrade().is_none(), "the closed window's view is held");
    assert!(windows.host_of(0).is_none() && windows.host_of(1).is_some());
    assert_eq!(scopes.lock().unwrap().keys().collect::<Vec<_>>(), [&1]);
    lines.act(Some(0), Action::HeaderTrailing(12.));
    lines.act(Some(1), Action::HeaderTrailing(48.));
    cx.run_until_parked();
    assert_eq!(two.read_with(cx, |view, _| view.switcher_room), 48.);
}

#[gpui::test]
fn the_updater_outlives_the_window_that_started_it(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let lines = Lines::default();
    let (feeds, _) = started(&lines);
    let windows = Windows::new(feeds, lines, None, ConnectTarget::Local);
    let forget = windows.clone();
    cx.update(|cx| {
        cx.on_window_closed(move |cx, id| forget.closed(id, cx))
            .detach();
    });
    let runs = |view: &Entity<SheprdWindow>, cx: &mut TestAppContext| {
        view.read_with(cx, |view, _| {
            *view.updater.state() != State::Disabled(Disabled::Secondary)
        })
    };
    let close = |window: AnyWindowHandle, cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    };
    let (first, _) = open(&windows, 0, cx);
    let (second, two) = open(&windows, 1, cx);
    let (third, _) = open(&windows, 2, cx);
    cx.run_until_parked();

    // A window without it closes: nothing changes hands.
    close(third, cx);
    assert!(!runs(&two, cx));
    close(first, cx);
    assert!(runs(&two, cx));

    // With none left, as under Settings alone, it waits for the next one.
    close(second, cx);
    let (_, four) = open(&windows, 3, cx);
    cx.run_until_parked();
    assert!(runs(&four, cx));
}

#[test]
fn an_action_waits_for_no_window() {
    let lines = Lines::default();
    // No window open, or none with that number: dropped.
    lines.act(None, Action::NewChat);
    let (asked, woken, _wake) = lines.open(3);
    lines.act(Some(4), Action::NewChat);
    assert!(asked.is_empty());
    // Asked by no window in particular: the first one's.
    for _ in 0..ACTION_QUEUE + 3 {
        lines.act(None, Action::NewChat);
    }
    assert_eq!(asked.len(), ACTION_QUEUE);
    lines.wake();
    lines.wake();
    assert_eq!(woken.len(), 1);
    lines.close(3);
    lines.act(Some(3), Action::NewChat);
    assert_eq!(asked.len(), ACTION_QUEUE);
}
