//! What tells the window to redraw beyond its own state: its own notices,
//! and globals that a script or another window changes.

use crate::{SheprdWindow, sidebar};
use gpui::*;

impl SheprdWindow {
    /// A window-wide change also invalidates both cached regions.
    pub(crate) fn invalidate_sidebar(cx: &mut Context<Self>) -> Subscription {
        cx.observe_self(|this, cx| {
            crate::redraw::count(cx, "request.window");
            if this.hosted {
                this.redraw_terminal(cx);
            }
            let indicators = sidebar::Indicators::new(
                this.settings.shared.as_ref(),
                this.config.status_icons,
                this.config.edge_rail,
                matches!(
                    cx.window_appearance(),
                    WindowAppearance::Light | WindowAppearance::VibrantLight
                ),
                &this.theme,
            );
            this.sidebar_view.update(cx, |view, cx| {
                view.set_indicators(indicators, cx);
                cx.notify();
            });
        })
    }

    /// Another window may edit a note: redraw the sidebar, and rebuild an
    /// open palette's rows without waiting for the next tick.
    pub(crate) fn observe_worktree_notes(window: &Window, cx: &mut Context<Self>) -> Subscription {
        cx.observe_global_in::<crate::worktree_notes::Notes>(window, |this, window, cx| {
            this.refresh_palette(window, cx);
            cx.notify();
        })
    }

    /// Another window may mute or unmute a workspace or tab: redraw its
    /// marks, and re-count the Dock badge on the next tick.
    pub(crate) fn observe_notification_mutes(cx: &mut Context<Self>) -> Subscription {
        cx.observe_global::<crate::notification_mutes::Mutes>(|_, cx| cx.notify())
    }

    /// An agent reported progress on a space, or a report lapsed: redraw
    /// the sidebar rows that show it.
    pub(crate) fn observe_space_progress(cx: &mut Context<Self>) -> Subscription {
        cx.observe_global::<crate::space_progress::SpaceProgress>(|_, cx| cx.notify())
    }

    /// A worktree moved between groups, from a script or another window:
    /// redraw the sidebar's headings and the rows under them.
    pub(crate) fn observe_project_groups(cx: &mut Context<Self>) -> Subscription {
        cx.observe_global::<sidebar::hosted::project_groups::Groups>(|_, cx| cx.notify())
    }

    /// Theme and appearance changes all notify this view, so each one reaches
    /// the daemon without every place that sets a theme having to report it.
    pub(crate) fn observe_host_theme(cx: &mut Context<Self>) -> Subscription {
        cx.observe_self(|this, _| this.sync_host_theme())
    }
}
