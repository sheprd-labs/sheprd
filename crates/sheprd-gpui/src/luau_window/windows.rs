//! The app's Moonframe windows. Each shows a main view of its own, with its
//! own layout; they share the app's providers, so what those publish and hear
//! goes by the number Moonframe gives each window.

use {
    super::{ACTION_QUEUE, Feeds, Published, REFRESH, new_worktree, theme, window_keys},
    crate::{
        app::Placement,
        embed::{Action, Host, Stamp, Startup},
        updater::Updater,
        window::SheprdWindow,
        window_state::WindowState,
    },
    async_channel::{Receiver, Sender, bounded},
    futures_lite::future::or,
    gpui::{App, Context, Global, Window, WindowId},
    moonframe::MainWindowOptions,
    sheprd_client::ConnectTarget,
    std::{
        cell::RefCell,
        collections::BTreeMap,
        rc::Rc,
        sync::{Arc, Mutex},
        time::Instant,
    },
};

/// How the providers' threads reach each open window, by its number.
#[derive(Clone, Default)]
pub(super) struct Lines(Arc<Mutex<BTreeMap<u64, Line>>>);

struct Line {
    actions: Sender<Action>,
    /// Told the window changed, or a provider started.
    wake: Sender<()>,
}

impl Lines {
    /// Hands `action` to the window whose mod asked for it. One asked by no
    /// window in particular is the first one's. Dropped when the window has
    /// closed or its queue is full: clicks must never wait.
    pub(super) fn act(&self, window: Option<u64>, action: Action) {
        let Ok(lines) = self.0.lock() else {
            return;
        };
        let line = match window {
            Some(window) => lines.get(&window),
            None => lines.values().next(),
        };
        if let Some(line) = line {
            let _ = line.actions.try_send(action);
        }
    }

    /// Has every window look whether its mods have its state.
    pub(super) fn wake(&self) {
        if let Ok(lines) = self.0.lock() {
            for line in lines.values() {
                let _ = line.wake.try_send(());
            }
        }
    }

    /// What the window numbered `window` hears: what its mods ask, and wakes.
    pub(super) fn open(&self, window: u64) -> (Receiver<Action>, Receiver<()>, Sender<()>) {
        let (actions, asked) = bounded(ACTION_QUEUE);
        // One is enough: a wake only says to look.
        let (wake, woken) = bounded(1);
        if let Ok(mut lines) = self.0.lock() {
            let wake = wake.clone();
            lines.insert(window, Line { actions, wake });
        }
        (asked, woken, wake)
    }

    fn close(&self, window: u64) {
        if let Ok(mut lines) = self.0.lock() {
            lines.remove(&window);
        }
    }
}

/// A window and the main view its layout places.
struct Open {
    /// True once the shell mounted a dedicated `region "host"` anchor so
    /// sizes, overlays, and state publishing stay alive even when a
    /// full-canvas layout zooms away `region "body"`.
    anchored: bool,
    host: Host,
    id: WindowId,
    wake: Sender<()>,
}

struct State {
    feeds: Feeds,
    lines: Lines,
    /// Whether the layout draws the new worktree dialog's form, read before
    /// the event loop; see `new_worktree::layout_draws`.
    new_worktree: bool,
    open: BTreeMap<u64, Open>,
    /// What is read before the event loop, until the first window takes it.
    startup: Option<Startup>,
    /// The daemon a window shows unless it is opened for another, from the
    /// command line.
    target: ConnectTarget,
    /// The app's updater while no window is open to run it.
    updater: Option<Updater>,
}

/// The windows, as Moonframe's views and what opens another one reach them.
#[derive(Clone)]
pub(super) struct Windows(Rc<RefCell<State>>);

impl Global for Windows {}

impl Windows {
    pub(super) fn new(
        feeds: Feeds,
        lines: Lines,
        startup: Option<Startup>,
        target: ConnectTarget,
    ) -> Self {
        Self(Rc::new(RefCell::new(State {
            feeds,
            lines,
            new_worktree: new_worktree::layout_draws(),
            open: BTreeMap::new(),
            startup,
            target,
            updater: None,
        })))
    }

    /// The main view of the window numbered `number`, if it has one yet.
    pub(super) fn host_of(&self, number: u64) -> Option<Host> {
        let state = self.0.borrow();
        state.open.get(&number).map(|open| open.host.clone())
    }

    /// The main view of the window numbered `number`, which is `window`, made
    /// on the app's own target the first time its layout asks for it.
    pub(super) fn host(&self, number: u64, window: &mut Window, cx: &mut App) -> Host {
        self.host_of(number).unwrap_or_else(|| {
            let target = self.0.borrow().target.clone();
            self.make(number, target, window, cx)
        })
    }

    fn make(&self, number: u64, target: ConnectTarget, window: &mut Window, cx: &mut App) -> Host {
        if !cx.has_global::<Self>() {
            // Before the host installs: from then on Sheprd's own changes to
            // its menus (a layout picked, the language) rebuild Moonframe's bar.
            crate::embed::keep_menus(moonframe::refresh_menus, cx);
            cx.bind_keys(window_keys());
            let windows = self.clone();
            cx.on_window_closed(move |cx, id| windows.closed(id, cx))
                .detach();
            cx.set_global(self.clone());
        }
        let (startup, new_worktree) = {
            let mut state = self.0.borrow_mut();
            (state.startup.take(), state.new_worktree)
        };
        let host = Host::new(startup, target, window, cx);
        host.draw_new_worktree(new_worktree, cx);
        self.serve(number, host.clone(), window, cx);
        host
    }

    /// Publishes `host`'s state to the mods of the window numbered `number`,
    /// and does what they ask, until the window closes.
    fn serve(&self, number: u64, host: Host, window: &mut Window, cx: &mut App) {
        let (feeds, lines, updater) = {
            let mut state = self.0.borrow_mut();
            let updater = state.updater.take();
            (state.feeds.clone(), state.lines.clone(), updater)
        };
        if let Some(updater) = updater {
            host.adopt_updater(updater, cx);
        }
        // Served from here rather than from a region, as any of them may be
        // the first to mount (a full-canvas layout zooms `region "body"` away).
        let (actions, woken, wake) = lines.open(number);
        take_actions(host.clone(), actions, window, cx);
        publish_state(number, host.clone(), feeds, woken, window, cx);
        let _ = wake.try_send(());
        self.0.borrow_mut().open.insert(
            number,
            Open {
                anchored: false,
                host,
                id: window.window_handle().window_id(),
                wake,
            },
        );
    }

    /// Lets go of what the window `id` had: its main view goes with it, and
    /// its connection to the daemon, whose terminals keep running. The app's
    /// updater, which the first window started, goes on in one still open.
    fn closed(&self, id: WindowId, cx: &mut App) {
        let (gone, heir) = {
            let mut state = self.0.borrow_mut();
            let Some(number) =
                (state.open.iter()).find_map(|(number, open)| (open.id == id).then_some(*number))
            else {
                return;
            };
            state.lines.close(number);
            if let Ok(mut scopes) = state.feeds.details_scopes.lock() {
                scopes.remove(&number);
            }
            let gone = state.open.remove(&number);
            let heir = state.open.values().next().map(|open| open.host.clone());
            (gone, heir)
        };
        let Some(updater) = gone.and_then(|gone| gone.host.release_updater(cx)) else {
            return;
        };
        match heir {
            Some(heir) => heir.adopt_updater(updater, cx),
            None => self.0.borrow_mut().updater = Some(updater),
        }
    }

    /// Notes that the shell of `number` mounted `region "host"`.
    pub(super) fn anchor(&self, number: u64) {
        if let Some(open) = self.0.borrow_mut().open.get_mut(&number) {
            open.anchored = true;
        }
    }

    pub(super) fn anchored(&self, number: u64) -> bool {
        (self.0.borrow().open.get(&number)).is_some_and(|open| open.anchored)
    }

    /// What has `number` look whether its mods have its state.
    pub(super) fn wake(&self, number: u64) -> Option<Sender<()>> {
        let state = self.0.borrow();
        state.open.get(&number).map(|open| open.wake.clone())
    }
}

/// Whether the app's windows are Moonframe's: not in a fixture's window.
pub(crate) fn runs(cx: &App) -> bool {
    cx.has_global::<Windows>()
}

/// Opens another window on `target`, laid out as the front one is: at
/// `placement`, else where one was when the app last quit, else beside the
/// front one. Then runs `then` on its main view before it is shown in front,
/// or `failed` when it cannot be opened.
pub(crate) fn open_another(
    target: ConnectTarget,
    placement: Option<Placement>,
    then: impl FnOnce(&mut SheprdWindow, &mut Window, &mut Context<SheprdWindow>) + 'static,
    failed: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let Some(windows) = cx.try_global::<Windows>().cloned() else {
        failed(cx);
        return;
    };
    let placement = placement.or_else(|| WindowState::restored(cx));
    let options = MainWindowOptions {
        bounds: placement.map(|(bounds, _)| bounds),
        display: placement.and_then(|(_, display)| display),
        like_front: true,
    };
    let made = Rc::new(RefCell::new(None));
    let host = made.clone();
    moonframe::open_main_window_with(
        options,
        move |number, window, cx| {
            *host.borrow_mut() = Some(windows.make(number, target, window, cx));
        },
        move |opened, cx| {
            let shown = opened.zip(made.take()).and_then(|(handle, host)| {
                handle
                    .update(cx, |_, window, cx| {
                        host.with_view(window, cx, then);
                        window.activate_window();
                    })
                    .ok()
            });
            if shown.is_none() {
                tracing::error!("Unable to open an additional Sheprd window");
                failed(cx);
            }
        },
        cx,
    );
}

/// Does what mods ask as it arrives: a click must not wait for a tick.
fn take_actions(host: Host, actions: Receiver<Action>, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            while let Ok(action) = actions.recv().await {
                if cx
                    .update(|window, cx| host.act(action, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
}

/// Offers mods the window's state as soon as it changes. The window notifies
/// for every terminal frame, so its [`Stamp`] says first whether anything mods
/// show changed, and only then is state built. [`REFRESH`] covers the rest,
/// and keeps its time however busy the window is.
fn publish_state(
    number: u64,
    host: Host,
    feeds: Feeds,
    woken: Receiver<()>,
    window: &mut Window,
    cx: &mut App,
) {
    window
        .spawn(cx, async move |cx| {
            let mut follow = theme::Follow::default();
            let mut last = Published::default();
            let mut stamp: Option<(Stamp, u64)> = None;
            let mut refresh = Instant::now() + REFRESH;
            loop {
                let wait = refresh.saturating_duration_since(Instant::now());
                let timer = cx.background_executor().timer(wait);
                let woke = or(async { Some(woken.recv().await) }, async {
                    timer.await;
                    None
                })
                .await;
                // The window went: nothing wakes this any more.
                if matches!(woke, Some(Err(_))) {
                    break;
                }
                let due = Instant::now() >= refresh;
                if due {
                    refresh = Instant::now() + REFRESH;
                }
                let alive = cx.update(|_, cx| {
                    let now = (
                        host.stamp(cx),
                        cx.try_global::<crate::sidebar::hosted::project_groups::Groups>()
                            .map_or(0, |groups| groups.revision()),
                    );
                    if due || stamp.as_ref() != Some(&now) {
                        let state = host.state(cx);
                        follow.apply(&state.palette, cx);
                        let delivered = feeds.offer(number, &mut last, state);
                        stamp = delivered.then_some(now);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
}

#[cfg(test)]
mod tests;
