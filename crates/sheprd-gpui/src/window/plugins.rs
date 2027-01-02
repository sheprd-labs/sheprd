//! Where the plugins that add to this app's window are turned on and off, as
//! Herdr's own plugins are not.

use super::SheprdWindow;
use crate::settings_window::open_plugins;
use gpui::Context;

/// Moonframe's action that opens its Plugins window, by name: only a build
/// with the Moonframe window has it.
const SHOW: &str = "moonframe::ShowPlugins";

impl SheprdWindow {
    /// Opens the plugins of a Moonframe window. A build without Moonframe
    /// loads none, which its Settings say.
    pub(crate) fn open_plugins(&mut self, cx: &mut Context<Self>) {
        if !self.hosted {
            open_plugins(cx.weak_entity(), cx);
            return;
        }
        // The handler reads this window, so it waits until this update ends.
        cx.defer(|cx| match cx.build_action(SHOW, None) {
            Ok(show) => cx.dispatch_action(show.as_ref()),
            Err(error) => tracing::warn!(%error, "Cannot open the plugins"),
        });
    }
}
