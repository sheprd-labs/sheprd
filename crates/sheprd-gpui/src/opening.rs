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
//! see [`enter_full_screen`]. One that fell out nevertheless, whatever the
//! cause, is asked once more after all the others.
use crate::{
    i18n::fl,
    window::{Flash, dismiss_all, flash_all},
};
use async_channel::{Receiver, Sender};
#[cfg(target_os = "macos")]
use gpui::AnyWindowHandle;
use gpui::{App, Entity, Global, Render, Window, WindowBounds, WindowHandle, WindowOptions};
use sheprd_client::ConnectTarget;
use std::{collections::VecDeque, time::Duration};

#[cfg(target_os = "macos")]
pub(crate) mod full_screen;

/// How long a window may take to enter full screen before the next one opens
/// anyway. The animation takes one to two seconds; macOS says nothing when it
/// refuses, as it does while the screen is locked.
const FULL_SCREEN_LIMIT: Duration = Duration::from_secs(3);

type Waiting = Box<dyn FnOnce(&mut App)>;

#[derive(Default)]
struct Opening {
    /// Windows asked for that are not open yet, or still enter full screen.
    pending: usize,
    /// How many of those still enter full screen.
    entering: usize,
    /// Whether any did since nothing was opening last.
    held: bool,
    /// What waits for them, in the order it was asked for.
    waiting: VecDeque<(Reason, Waiting)>,
    /// Whether the windows say that something the person asked for waits.
    told: bool,
    /// Second tries of windows that did not enter full screen, once nothing
    /// else opens a window that could throw them out again.
    retries: VecDeque<Waiting>,
}

impl Global for Opening {}

/// Why something waits for the windows that are opening.
#[derive(PartialEq)]
enum Reason {
    /// A window of the last session, which nobody asked for just now.
    Restore,
    /// Something the person or a script asked for.
    Asked,
    /// The person's New Window, onto this target.
    NewWindow(ConnectTarget),
}

impl Opening {
    fn restores(&self) -> usize {
        let waiting = self.waiting.iter();
        waiting.filter(|(why, _)| *why == Reason::Restore).count()
    }

    /// Whether what waits can wait for longer than a window takes to open.
    fn is_slow(&self) -> bool {
        self.entering > 0 || (self.held && self.restores() > 0)
    }
}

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
            if full_screen && let Ok(window) = &opened {
                let _ = window.update(cx, |_, window, cx| enter_full_screen(window, cx));
            }
            then(opened, cx);
            finished(cx);
        });
    })
    .detach();
}

/// Holds back what waits for windows until `window`, just opened in full
/// screen, has entered it, or [`FULL_SCREEN_LIMIT`] passed. In that case it is
/// asked once more after the other windows. Nothing waits while the screen is
/// locked, when macOS refuses it. Only macOS needs this; elsewhere it does
/// nothing.
pub(crate) fn enter_full_screen(window: &Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        let handle = window.window_handle();
        enter(
            |entered| full_screen::Entered::watch(window, entered),
            move |entered, cx| ask_again(handle, entered, cx),
            if locked() {
                Duration::ZERO
            } else {
                FULL_SCREEN_LIMIT
            },
            cx,
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, cx);
}

/// Whether the screen is locked. Tests must not depend on the screen of the
/// Mac they run on.
#[cfg(target_os = "macos")]
fn locked() -> bool {
    !cfg!(test) && sheprd_vm::daemon::session::is_locked()
}

/// Asks for full screen again and watches for it, unless `window` has it, is
/// closed, or was changed by the person meanwhile, or the screen is locked,
/// when macOS refuses it.
#[cfg(target_os = "macos")]
fn ask_again(
    window: AnyWindowHandle,
    entered: Sender<bool>,
    cx: &mut App,
) -> Option<full_screen::Entered> {
    if locked() || !crate::window_state::WindowState::awaits(window.window_id(), cx) {
        return None;
    }
    window
        .update(cx, |_, window, _| {
            if window.is_fullscreen() {
                return None;
            }
            tracing::info!("A window did not enter full screen; asking once more");
            let watching = full_screen::Entered::watch(window, entered);
            window.toggle_fullscreen();
            watching
        })
        .ok()
        .flatten()
}

/// Counts a window as opening until the sender given to `watch` sends that it
/// has entered full screen, or `limit` passed. When it has not entered, `again`
/// runs once nothing waits any more. If that asks a second time and returns
/// what watches for it, the window counts as opening one more time, whatever
/// comes of it.
#[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
fn enter<W: 'static, A: 'static>(
    watch: impl FnOnce(Sender<bool>) -> W,
    again: impl FnOnce(Sender<bool>, &mut App) -> Option<A> + 'static,
    limit: Duration,
    cx: &mut App,
) {
    let (sender, ended) = async_channel::bounded(1);
    let watching = watch(sender.clone());
    let retry = move |cx: &mut App| {
        let (sender, ended) = async_channel::bounded(1);
        if let Some(watching) = again(sender.clone(), cx) {
            hold(watching, sender, ended, FULL_SCREEN_LIMIT, |_| {}, cx);
        }
    };
    let missed = |cx: &mut App| {
        cx.default_global::<Opening>()
            .retries
            .push_back(Box::new(retry));
    };
    hold(watching, sender, ended, limit, missed, cx);
}

/// Counts one more window as opening until `ended` receives, `false` once
/// `limit` passed, which runs `missed`. Keeps `watching` until then.
#[cfg_attr(not(any(target_os = "macos", test)), expect(dead_code))]
fn hold<W: 'static>(
    watching: W,
    sender: Sender<bool>,
    ended: Receiver<bool>,
    limit: Duration,
    missed: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let opening = cx.default_global::<Opening>();
    opening.pending += 1;
    opening.entering += 1;
    opening.held = true;
    tell(cx);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(limit).await;
        // Full once the window has entered, or closed as nothing waits.
        let _ = sender.try_send(false);
    })
    .detach();
    cx.spawn(async move |cx| {
        let entered = ended.recv().await.unwrap_or(false);
        drop(watching);
        cx.update(|cx| {
            cx.default_global::<Opening>().entering -= 1;
            if !entered {
                missed(cx);
            }
            finished(cx);
        });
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
    let opening = cx.default_global::<Opening>();
    opening.held &= opening.pending > 0;
    tell(cx);
}

/// Runs `f` once no window is still opening: now, when none is. The windows
/// say so while it waits for one that enters full screen.
pub(crate) fn settled(f: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    wait(Reason::Asked, f, cx);
}

/// [`settled`] for a window of the last session.
pub(crate) fn restored(f: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    wait(Reason::Restore, f, cx);
}

/// [`settled`] for the person's New Window onto `target`. Pressed again while
/// one waits for windows that enter full screen, it asks for no further one.
pub(crate) fn new_window(target: ConnectTarget, f: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let why = Reason::NewWindow(target);
    let opening = cx.default_global::<Opening>();
    if opening.is_slow() && opening.waiting.iter().any(|(other, _)| *other == why) {
        tell(cx);
    } else {
        wait(why, f, cx);
    }
}

fn wait(why: Reason, f: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let opening = cx.default_global::<Opening>();
    if opening.pending == 0 {
        return f(cx);
    }
    let asked = why != Reason::Restore;
    opening.waiting.push_back((why, Box::new(f)));
    if asked {
        tell(cx);
    }
}

/// Says in every main window that something asked for waits, and for how many
/// windows, or takes that back once nothing does. Each window that is done
/// says it anew, before the last flash retires.
fn tell(cx: &mut App) {
    let opening = cx.default_global::<Opening>();
    if opening.waiting.len() == opening.restores() {
        if std::mem::take(&mut opening.told) {
            cx.defer(|cx| dismiss_all(&fl!("opening-waits"), cx));
        }
    } else if opening.is_slow() {
        opening.told = true;
        let left = opening.pending + opening.restores();
        let flash =
            Flash::hint(fl!("opening-waits")).with_detail(fl!("opening-left", count = left));
        // The window that asked may still be updating.
        cx.defer(move |cx| flash_all(&flash, cx));
    }
}

fn next(cx: &mut App) -> Option<Waiting> {
    let opening = cx.default_global::<Opening>();
    if opening.pending > 0 {
        return None;
    }
    opening
        .waiting
        .pop_front()
        .map(|(_, run)| run)
        .or_else(|| opening.retries.pop_front())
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
