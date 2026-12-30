//! Opens windows, and keeps what follows an open in order.
//!
//! GPUI opens a window in a task of its own rather than before
//! `App::open_window` returns, and dropping that task cancels the window. So
//! what uses a new window goes in [`window`]'s `then`, and what expects one
//! asked for earlier, or must not ask for a second one meanwhile, goes through
//! [`settled`].
//!
//! On macOS a window that is still entering full screen falls out of it when
//! another window opens, so it counts as opening until it is in full screen;
//! see [`enter_full_screen`].
use async_channel::Sender;
use gpui::{App, Entity, Global, Render, Window, WindowBounds, WindowHandle, WindowOptions};
use std::{collections::VecDeque, time::Duration};

#[cfg(target_os = "macos")]
mod full_screen;

/// How long a window may take to enter full screen before the next one opens
/// anyway. The animation takes one to two seconds; macOS says nothing when it
/// refuses, as it does while the screen is locked.
const FULL_SCREEN_LIMIT: Duration = Duration::from_secs(3);

type Waiting = Box<dyn FnOnce(&mut App)>;

#[derive(Default)]
struct Opening {
    /// Windows asked for that are not open yet, or still enter full screen.
    pending: usize,
    /// What waits for them, in the order it was asked for.
    waiting: VecDeque<Waiting>,
}

impl Global for Opening {}

/// Opens a window showing what `build` returns, then hands `then` its handle,
/// or why it could not open.
pub(crate) fn window<V: Render + 'static>(
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    then: impl FnOnce(anyhow::Result<WindowHandle<V>>, &mut App) + 'static,
    cx: &mut App,
) {
    cx.default_global::<Opening>().pending += 1;
    let full_screen = matches!(options.window_bounds, Some(WindowBounds::Fullscreen(_)));
    let opening = cx.open_window(options, build);
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            if full_screen && opened.is_ok() {
                enter_full_screen(cx);
            }
            then(opened, cx);
            finished(cx);
        });
    })
    .detach();
}

/// Holds back what waits for windows until the window just opened in full
/// screen has entered it, or [`FULL_SCREEN_LIMIT`] passed. Only macOS needs
/// this; elsewhere it does nothing.
pub(crate) fn enter_full_screen(cx: &mut App) {
    #[cfg(target_os = "macos")]
    hold(full_screen::Entered::watch, cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// Counts one more window as opening until the sender given to `watch` is
/// used, or [`FULL_SCREEN_LIMIT`] passed. Keeps what `watch` returns until then.
#[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
fn hold<W: 'static>(watch: impl FnOnce(Sender<()>) -> W, cx: &mut App) {
    cx.default_global::<Opening>().pending += 1;
    let (entered, ended) = async_channel::bounded(1);
    let watching = watch(entered.clone());
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FULL_SCREEN_LIMIT).await;
        // Full once the window has entered, or closed as nothing waits.
        let _ = entered.try_send(());
    })
    .detach();
    cx.spawn(async move |cx| {
        let _ = ended.recv().await;
        drop(watching);
        cx.update(finished);
    })
    .detach();
}

/// One window fewer is opening: runs what waited, when it was the last.
fn finished(cx: &mut App) {
    cx.default_global::<Opening>().pending -= 1;
    // One of them may open a window itself; the rest then wait again.
    while let Some(next) = next(cx) {
        next(cx);
    }
}

/// Runs `f` once no window is still opening: now, when none is.
pub(crate) fn settled(f: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let opening = cx.default_global::<Opening>();
    if opening.pending == 0 {
        f(cx);
    } else {
        opening.waiting.push_back(Box::new(f));
    }
}

fn next(cx: &mut App) -> Option<Waiting> {
    let opening = cx.default_global::<Opening>();
    (opening.pending == 0)
        .then(|| opening.waiting.pop_front())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::{settled, window};

    mod full_screen;

    use gpui::{AppContext, Empty, Global, TestAppContext, WindowOptions};

    #[derive(Default)]
    struct Log(Vec<&'static str>);

    impl Global for Log {}

    fn log(entry: &'static str, cx: &mut gpui::App) {
        cx.default_global::<Log>().0.push(entry);
    }

    fn open(entry: &'static str, cx: &mut gpui::App) {
        window(
            WindowOptions::default(),
            |_, cx| cx.new(|_| Empty),
            move |opened, cx| {
                assert!(opened.is_ok());
                log(entry, cx);
            },
            cx,
        );
    }

    #[gpui::test]
    fn what_waits_runs_in_order_and_behind_the_windows_it_opens(cx: &mut TestAppContext) {
        cx.update(|cx| {
            settled(|cx| log("at once", cx), cx);
            open("first", cx);
            settled(|cx| open("second", cx), cx);
            settled(|cx| log("after second", cx), cx);
            // The window opens after this update, so nothing ran yet.
            assert_eq!(cx.global::<Log>().0, ["at once"]);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(cx.windows().len(), 2);
            assert_eq!(
                cx.global::<Log>().0,
                ["at once", "first", "second", "after second"]
            );
        });
    }
}
