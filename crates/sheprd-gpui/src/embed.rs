//! The main view, for another GPUI app's window to host. [`prepare`] reads
//! what [`crate::app`] reads before its event loop, and [`Host`] installs it
//! and makes the view, on the target it is given, in the regions a layout
//! places.
//!
//! The host owns the window, so the view registers itself with it (see
//! `window::main_window`), and what looks for main windows (the control
//! socket, system notifications, links) finds it there. Startup is the app's
//! own (`app::install_services`), the menu bar is the app's, kept by the host
//! (see [`keep_menus`]), and the log is the app's, as a layer of the host's
//! (see [`log_layer`]).

pub use crate::{
    sidebar::hosted::{Action, Drag, HostedState, Menu, NewWorktreeEdit, Palette, Stamp},
    window::host_regions::{Region, Sizes},
};

use crate::{
    SheprdWindow,
    app::{InitialAppearance, StartupAppearance, Stores, light_appearance, shared_sound},
    config::Config,
    mark_layer::Marks,
};
use gpui::{
    AnyView, App, AppContext as _, Context, Empty, Entity, EntityId, IntoElement, Render,
    StyleRefinement, Styled as _, Subscription, WeakEntity, Window,
};
#[cfg(feature = "integration-test")]
use gpui::{
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    ScrollDelta, ScrollEvent, point, px,
};
use sheprd_client::ConnectTarget;
use std::rc::Rc;
#[cfg(feature = "integration-test")]
use std::time::Duration;

/// What is read before the event loop; see [`prepare`].
pub struct Startup {
    appearance: StartupAppearance,
    /// Where the person's copies of the layout are, when this launch leaves
    /// them out.
    #[cfg(feature = "moonframe")]
    left_out: Option<std::path::PathBuf>,
    stores: Stores,
}

#[cfg(feature = "moonframe")]
impl Startup {
    /// The window then says that the layout's copies in `folder` are left out.
    pub(crate) fn without_copies(mut self, folder: Option<std::path::PathBuf>) -> Self {
        self.left_out = folder;
        self
    }

    /// Hands the main window's place before Moonframe to the host's own
    /// `file`, once.
    pub(crate) fn carry_window(&self, file: &std::path::Path) -> crate::Result<bool> {
        self.stores.carry_window(file)
    }
}

/// Runs the app's private entry points when this process was started as one:
/// the app starts its own executable to read the clipboard, apply an update,
/// or relay a command, and waits for the answer. Call it first in `main`,
/// before the host reads the command line, and exit with what it returns.
pub fn run_helpers() -> Option<std::process::ExitCode> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    crate::app::run_helpers(&mut args)
}

/// Reads settings and stores. Call it before the host's event loop, so the
/// first frame does no disk work on the UI thread. Fails when another client
/// owns the saved tabs, which the host must not open beside it.
pub fn prepare() -> std::io::Result<Startup> {
    // A panic leaves a report where the app's own do, beside the host's.
    crate::crash::install(crate::APP_VERSION);
    sheprd_client::set_command_environment(crate::login_env::apply);
    sheprd_remote::config::set_loader(Config::load_remote);
    // Before anything resolves a config path or the daemon's socket.
    crate::login_env::adopt_config_home();
    Ok(Startup {
        appearance: StartupAppearance::load(Config::load_startup),
        #[cfg(feature = "moonframe")]
        left_out: None,
        stores: Stores::load(true)?,
    })
}

fn install(startup: Startup, cx: &mut App) {
    startup.stores.install(cx);
    cx.set_global(startup.appearance.select(light_appearance(cx)));
    // Everything the app's own startup sets up: the control socket, system
    // notifications, links, the Dock badge and icon, menus and keys.
    crate::app::install_services(true, cx);
}

/// Shows `png` (1024px) and `icns` as the app's icon, in the Dock and the
/// About box, in place of Sheprd's. Call it before the first [`Host`].
pub fn icon(png: &'static [u8], icns: &'static [u8]) {
    crate::app_icon::set_host(png, icns);
}

/// The app's log, as a layer for the host's subscriber: the file the log
/// window reads and crash reports quote, written as the app writes it. Make it
/// once, before the host starts its workers.
pub fn log_layer()
-> Box<dyn tracing_subscriber::Layer<tracing_subscriber::Registry> + Send + Sync + 'static> {
    sheprd_diagnostics::layer(crate::log_targets::LOG_TARGETS)
}

/// The window's menu bar for the latest config, as the app installs it, for
/// a host that keeps the bar itself; see [`keep_menus`].
pub fn menus(cx: &App) -> Vec<gpui::Menu> {
    crate::menus::bar(cx)
}

/// Has the host keep the menu bar: whenever the window would set its bar
/// again (a layout picked, the language changed), `refresh` runs instead, and
/// the host builds its bar with [`menus`].
pub fn keep_menus(refresh: impl Fn(&mut App) + 'static, cx: &mut App) {
    cx.set_global(crate::menus::HostMenus(Rc::new(refresh)));
}

/// The menu bar's actions a main window handles. In a host's window the focus
/// may sit in the host's own layout, outside the window's view, so an action
/// chosen there reaches no handler: each is sent on from the front main
/// window's view, as if it had been chosen with that view focused.
fn forward_menu_actions(cx: &mut App) {
    fn forward<A: gpui::Action>(cx: &mut App) {
        thread_local! {
            /// Set while an action is sent on, so one the view does not
            /// handle either comes back here once and stops.
            static SENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        cx.on_action(move |action: &A, cx| {
            if SENDING.get() {
                return;
            }
            let action = action.boxed_clone();
            // A key pressed in the layout comes here while its window is being
            // updated, and that window cannot be updated again until it is done.
            cx.defer(move |cx| {
                let Some(front) = crate::control::main_windows(cx).into_iter().next() else {
                    return;
                };
                let Ok(focus) = front.read(cx).map(|view| view.focus.clone()) else {
                    return;
                };
                SENDING.set(true);
                let sent = front.handle().update(cx, |_, window, cx| {
                    focus.dispatch_action(action.as_ref(), window, cx);
                });
                SENDING.set(false);
                if let Err(error) = sent {
                    tracing::warn!(action = action.name(), %error, "Cannot send the action to the window");
                }
            });
        });
    }
    use crate::actions::{
        RingBellPreview, SetChatLayout, SetLayout, SetTabLayout, ShowSystemNotificationPreview,
        ShowToastPreview, ShowUpdateDownloadPreview, ShowUpdateHomebrewPreview,
    };
    use crate::{
        CheckForUpdates, Minimize, PlaySound, RunCommand, SetUpAllHosts, ShowHerdrNotDetected,
        ShowUpdatePreview, UpdateAllSheprd, ZoomWindow,
    };
    // keep-sorted start
    forward::<CheckForUpdates>(cx);
    forward::<Minimize>(cx);
    forward::<PlaySound>(cx);
    forward::<RingBellPreview>(cx);
    forward::<RunCommand>(cx);
    forward::<SetChatLayout>(cx);
    forward::<SetLayout>(cx);
    forward::<SetTabLayout>(cx);
    forward::<SetUpAllHosts>(cx);
    forward::<ShowHerdrNotDetected>(cx);
    forward::<ShowSystemNotificationPreview>(cx);
    forward::<ShowToastPreview>(cx);
    forward::<ShowUpdateDownloadPreview>(cx);
    forward::<ShowUpdateHomebrewPreview>(cx);
    forward::<ShowUpdatePreview>(cx);
    forward::<UpdateAllSheprd>(cx);
    forward::<ZoomWindow>(cx);
    // keep-sorted end
}

/// The app's icons and other assets, for the host's application, with each
/// icon also as the `app-` icon a Moonframe mod names.
pub fn assets() -> impl gpui::AssetSource {
    crate::icons::hosted::HostIcons
}

/// The main window as views for a host's layout; see [`Region`].
#[derive(Clone)]
pub struct Host {
    window: Entity<SheprdWindow>,
}

impl Host {
    /// Makes the view on `target`. `startup` is what [`prepare`] read, `None`
    /// when an earlier host already installed it.
    pub fn new(
        startup: Option<Startup>,
        target: ConnectTarget,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        #[cfg(feature = "moonframe")]
        let left_out = startup
            .as_ref()
            .and_then(|startup| startup.left_out.clone());
        // The first host installs the app, and its view checks for updates
        // as the app's first window does.
        // A secondary app leaves updating to the primary (`instance.rs`).
        let first = startup.is_some();
        let updater = startup.map(|startup| {
            install(startup, cx);
            forward_menu_actions(cx);
            // The windows New Window opened beside the main one come back
            // with it once this one is built.
            let others = crate::window_state::WindowState::host_main(window, cx);
            let shown = target.clone();
            cx.defer(move |cx| {
                for _ in 0..others {
                    crate::app::open_additional_window(shown.clone(), cx);
                }
            });
            // Nor does the demo ever start an updater worker.
            if crate::instance::is_secondary() || crate::demo::active() {
                return crate::updater::Updater::default();
            }
            let updates = cx.global::<InitialAppearance>().config.updates;
            let mut updater = crate::updater::Updater::start(updates.channel);
            updater.set_auto_update(updates.auto_update);
            updater
        });
        let sound = shared_sound(cx);
        let window = cx.new(|cx| {
            let mut view = SheprdWindow::new(
                target,
                window,
                cx,
                #[cfg(feature = "integration-test")]
                false,
            );
            view.hosted = true;
            view.use_sound(sound);
            view.updater = updater.unwrap_or_else(crate::updater::Updater::secondary);
            if first {
                view.note_secondary(cx);
            } else {
                // The host keeps the first one's place itself.
                crate::window_state::WindowState::observe(window, cx);
            }
            #[cfg(feature = "moonframe")]
            if let Some(folder) = left_out {
                let notice = crate::i18n::fl!(
                    "window-broken-layout-notice",
                    folder = folder.display().to_string()
                );
                view.show_flash(crate::window::Flash::hint(notice).of_launch(), cx);
            }
            view
        });
        Self { window }
    }

    /// Takes the app's updater from a window that closed, if it had it.
    #[cfg(feature = "moonframe")]
    pub(crate) fn release_updater(&self, cx: &mut App) -> Option<crate::updater::Updater> {
        self.window.update(cx, |view, _| view.updater.hand_over())
    }

    /// Has this window run the app's updater, which another one had.
    #[cfg(feature = "moonframe")]
    pub(crate) fn adopt_updater(&self, updater: crate::updater::Updater, cx: &mut App) {
        self.window.update(cx, |view, cx| {
            view.updater = updater;
            cx.notify();
        });
    }

    /// Runs `f` on the main view, in the `window` that shows it.
    #[cfg(feature = "moonframe")]
    pub(crate) fn with_view<R>(
        &self,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&mut SheprdWindow, &mut Window, &mut Context<SheprdWindow>) -> R,
    ) -> R {
        self.window.update(cx, |view, cx| f(view, window, cx))
    }

    /// The terminals, tabs and pages: everything the regions leave.
    pub fn main(&self) -> AnyView {
        self.window.clone().into()
    }

    /// Stock layouts place the standalone title bar over the whole window.
    #[cfg(feature = "moonframe")]
    pub(crate) fn layout_main(&self, split_header: bool, cx: &mut App) -> AnyView {
        self.window.update(cx, |view, cx| {
            if view.hosted_full_header.is_some() != split_header {
                view.hosted_full_header = split_header.then_some(false);
                cx.notify();
            }
        });
        self.main()
    }

    #[cfg(feature = "moonframe")]
    pub(crate) fn theme<'a>(&self, cx: &'a App) -> &'a crate::config::Theme {
        &self.window.read(cx).theme
    }

    /// What holds the keyboard for the terminals and pages.
    pub fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.window.read(cx).focus.clone()
    }

    /// What holds the keyboard while a native menu or dialog is open.
    #[cfg(feature = "moonframe")]
    pub(crate) fn menu_focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.window.read(cx).menu.focus.clone()
    }

    /// What takes the keyboard when focus rests on nothing or the host window:
    /// an open native menu or dialog keeps it, otherwise the terminal.
    #[cfg(feature = "moonframe")]
    pub(crate) fn idle_focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        let view = self.window.read(cx);
        if (view.menu.page.is_some() && !view.hosted_picker_open())
            || view.menu.application.is_some()
        {
            view.menu.focus.clone()
        } else if let Some(first) = view.first_screen_focus(cx) {
            first
        } else {
            view.focus.clone()
        }
    }

    #[cfg(all(test, feature = "moonframe"))]
    pub(crate) fn from_window(window: Entity<SheprdWindow>) -> Self {
        Self { window }
    }

    pub fn region(&self, region: Region, cx: &mut App) -> AnyView {
        if region == Region::MenuBar {
            self.window
                .update(cx, |view, cx| view.note_hosted_menu_bar(cx));
        }
        let window = self.window.clone();
        if region.cached() {
            let sidebar = window.read(cx).sidebar_view.clone();
            let body = cx.new(|cx: &mut Context<RegionBody>| {
                // Notified with the window, as the classic sidebar view is,
                // and when only the sidebar is (a slide, a host dragged over).
                let observing = [
                    cx.observe(&window, |_, _, cx| cx.notify()),
                    cx.observe(&sidebar, |_, _, cx| cx.notify()),
                    cx.subscribe(&window, move |_, _, _: &crate::redraw::LoadChanged, cx| {
                        if matches!(
                            region,
                            Region::Sidebar
                                | Region::Worktrees
                                | Region::WorktreesHostedHeader
                                | Region::Devices
                        ) {
                            cx.notify();
                        }
                    }),
                ];
                cx.on_release(|body: &mut RegionBody, _| {
                    if let Some(marks) = body.marks.take() {
                        marks.end_host(body.id);
                    }
                })
                .detach();
                RegionBody {
                    _observing: observing,
                    id: cx.entity_id(),
                    marks: None,
                    region,
                    window: window.downgrade(),
                }
            });
            return cx.new(|_| CachedRegion { body }).into();
        }
        cx.new(|cx: &mut Context<RegionView>| {
            // Regions show the window's state, so they redraw with it.
            let observing = [
                cx.observe(&window, |_, _, cx| cx.notify()),
                cx.subscribe(&window, move |_, _, _: &crate::redraw::LoadChanged, cx| {
                    if region == Region::StatusBar {
                        cx.notify();
                    }
                }),
            ];
            RegionView {
                _observing: observing,
                region,
                window: window.downgrade(),
            }
        })
        .into()
    }

    /// The window's state for a layout of mods; see `sidebar::hosted`.
    pub fn state(&self, cx: &App) -> HostedState {
        self.window.read(cx).hosted_state(cx)
    }

    /// Equal stamps say [`Self::state`] has nothing new from the window.
    pub fn stamp(&self, cx: &App) -> Stamp {
        self.window.read(cx).hosted_stamp(cx)
    }

    /// Has the layout draw the new worktree dialog's form itself, from
    /// `HostedState::new_worktree`, rather than the window drawing it.
    pub fn draw_new_worktree(&self, layout: bool, cx: &mut App) {
        self.window.update(cx, |view, cx| {
            view.luau_new_worktree = layout;
            cx.notify();
        });
    }

    /// Does what a layout of mods asked.
    pub fn act(&self, action: Action, window: &mut Window, cx: &mut App) {
        self.window
            .update(cx, |view, cx| view.hosted_action(action, window, cx));
    }

    pub fn sizes(&self, window: &Window, cx: &App) -> Sizes {
        self.window.read(cx).region_sizes(window)
    }

    /// Calls `changed` whenever the main window changes, with its sizes.
    pub fn observe_sizes<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        mut changed: impl FnMut(&mut T, Sizes, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.observe_in(&self.window, window, move |this, view, window, cx| {
            let sizes = view.read(cx).region_sizes(window);
            changed(this, sizes, cx);
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(window: Entity<SheprdWindow>) -> Self {
        Self { window }
    }
}

/// A [`Region`] drawn through the main window, as `SidebarView` is.
struct RegionView {
    _observing: [Subscription; 2],
    region: Region,
    window: WeakEntity<SheprdWindow>,
}

impl Render for RegionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let region = self.region;
        crate::redraw::count(
            cx,
            match region {
                Region::StatusBar => "render.status_bar",
                Region::Overlay => "render.overlay",
                Region::Panel => "render.panel",
                _ => "render.chrome",
            },
        );
        self.window
            .update(cx, |view, cx| view.render_region(region, window, cx))
            .unwrap_or_else(|_| Empty.into_any_element())
    }
}

/// A sidebar [`Region`], drawn through the main window as a cached view.
///
/// Moonframe draws every region again on each frame of the window (see
/// `moonframe::hosted::layers`), which terminal output and any moving mark
/// ask for many times a second. Rebuilding every worktree and agent row each
/// time kept the UI thread busy; as in the classic window (`sidebar::view`),
/// the rows are now reused until the window or the sidebar is notified, and
/// their moving marks draw in the window's mark layer, so a spinner's frame
/// does not rebuild them either.
struct CachedRegion {
    body: Entity<RegionBody>,
}

impl Render for CachedRegion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Its body's marks show only while Moonframe places this region.
        if let Some(marks) = Marks::of(window, cx) {
            marks.note_drawn(self.body.entity_id());
        }
        AnyView::from(self.body.clone()).cached(StyleRefinement::default().size_full())
    }
}

struct RegionBody {
    _observing: [Subscription; 3],
    id: EntityId,
    marks: Option<Rc<Marks>>,
    region: Region,
    window: WeakEntity<SheprdWindow>,
}

impl Render for RegionBody {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::redraw::count(
            cx,
            match self.region {
                Region::Agents => "render.agents",
                Region::Worktrees | Region::WorktreesHostedHeader => "render.worktrees",
                Region::Devices => "render.devices",
                _ => "render.sidebar",
            },
        );
        // Its moving marks are reserved again as it renders.
        if let Some(marks) = Marks::of(window, cx) {
            marks.begin_host(self.id);
            self.marks = Some(marks);
        }
        let region = self.region;
        self.window
            .update(cx, |view, cx| view.render_region(region, window, cx))
            .unwrap_or_else(|_| Empty.into_any_element())
    }
}

/// What [`drive`] does to the hosted view, in window coordinates.
#[cfg(feature = "integration-test")]
pub enum Drive {
    /// Presses at `from`, drags to `to`, and releases.
    Drag { from: (f32, f32), to: (f32, f32) },
    /// Moves the pointer to `at`.
    Hover { at: (f32, f32) },
    /// Presses and releases the right button at `at`, as a context click.
    RightClick { at: (f32, f32) },
    /// Scrolls by `y` pixels at `at`; negative goes down the content.
    Scroll { at: (f32, f32), y: f32 },
    /// Types each keystroke in turn, a space between them.
    Keys(String),
    /// Types a keystroke such as `cmd-shift-p`.
    Key(String),
}

/// Sends `input` through the window as the platform would, after `delay`, for
/// checking that a pane offset and a host's focus leave input working.
#[cfg(feature = "integration-test")]
pub fn drive(view: AnyView, input: Drive, delay: Duration, window: &Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(delay).await;
            let _ = cx.update(|window, cx| match input {
                Drive::Drag { from, to } => {
                    let from = point(px(from.0), px(from.1));
                    let to = point(px(to.0), px(to.1));
                    let events = [
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: from,
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }),
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position: from,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                            first_mouse: false,
                        }),
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: to,
                            pressed_button: Some(MouseButton::Left),
                            modifiers: Modifiers::default(),
                        }),
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Left,
                            position: to,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                        }),
                    ];
                    for (step, event) in events.into_iter().enumerate() {
                        let result = window.dispatch_event(event, cx);
                        if let Ok(view) = view.clone().downcast::<SheprdWindow>() {
                            let view = view.read(cx);
                            tracing::info!(
                                step,
                                prevented = result.default_prevented,
                                selection = view.selection.is_some(),
                                menu = view.menu.page.is_some(),
                                "drive: after event"
                            );
                        }
                    }
                    if let Ok(view) = view.downcast::<SheprdWindow>() {
                        let view = view.read(cx);
                        tracing::info!(
                            bounds = ?view.bounds,
                            grid = ?view.grid_position(from),
                            ready = view.live.surface_ready(),
                            selection = view.selection.is_some(),
                            menu = view.menu.page.is_some(),
                            "drive: terminal geometry"
                        );
                    }
                }
                Drive::RightClick { at } => {
                    let position = point(px(at.0), px(at.1));
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position,
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Right,
                            position,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                            first_mouse: false,
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Right,
                            position,
                            modifiers: Modifiers::default(),
                            click_count: 1,
                        }),
                        cx,
                    );
                }
                Drive::Hover { at } => {
                    window.dispatch_event(
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: point(px(at.0), px(at.1)),
                            pressed_button: None,
                            modifiers: Modifiers::default(),
                        }),
                        cx,
                    );
                }
                Drive::Scroll { at, y } => {
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: point(px(at.0), px(at.1)),
                            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
                            ..Default::default()
                        }),
                        cx,
                    );
                }
                Drive::Keys(text) => {
                    if let Ok(view) = view.clone().downcast::<SheprdWindow>() {
                        let view = view.read(cx);
                        tracing::info!(
                            focused = view.focus.is_focused(window),
                            contains = view.focus.contains_focused(window, cx),
                            ready = view.live.surface_ready(),
                            "drive: before typing"
                        );
                    }
                    for key in text.split_whitespace() {
                        if let Ok(keystroke) = Keystroke::parse_with_os(key, crate::keymap::HOST_OS)
                        {
                            let handled = window.dispatch_keystroke(keystroke, cx);
                            tracing::info!(key, handled, "drive: keystroke");
                        }
                    }
                }
                Drive::Key(text) => match Keystroke::parse_with_os(&text, crate::keymap::HOST_OS) {
                    Ok(keystroke) => {
                        let handled = window.dispatch_keystroke(keystroke, cx);
                        tracing::info!(text, handled, "drive: keystroke");
                    }
                    Err(error) => tracing::warn!(%error, "drive: bad keystroke"),
                },
            });
        })
        .detach();
}

#[cfg(test)]
mod tests;
