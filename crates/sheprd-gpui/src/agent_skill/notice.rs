//! Says once where the app put its skills on its own, so an install nobody
//! asked for is never silent.
use crate::{SheprdWindow, i18n::fl, window::Flash};
use gpui::{App, Context, Global};

/// The computers that got skills they lacked, not told to the user yet.
#[derive(Default)]
struct Added(Vec<String>);

impl Global for Added {}

/// Queues `computer` for the next window ready to tell the user.
pub(crate) fn added(computer: String, cx: &mut App) {
    let places = &mut cx.default_global::<Added>().0;
    if !places.contains(&computer) {
        places.push(computer);
    }
}

impl SheprdWindow {
    /// Tells the user where skills were added and how to remove them, kept up
    /// until they close it. Waits for a message they have to act on.
    pub(crate) fn tell_added_skills(&mut self, cx: &mut Context<Self>) {
        let waiting = cx
            .try_global::<Added>()
            .is_some_and(|added| !added.0.is_empty());
        if !waiting
            || !self.active
            || self.menu.page.is_some()
            || self.tour.is_open()
            || self.flash.as_ref().is_some_and(|(flash, _)| flash.sticky)
        {
            return;
        }
        let places = std::mem::take(&mut cx.default_global::<Added>().0);
        let flash = Flash::success(fl!(
            "window-notices-skills-added",
            computers = places.join(", ")
        ))
        .with_detail(fl!("window-notices-skills-added-remove"))
        .sticky();
        self.show_flash(flash, cx);
    }
}

#[cfg(test)]
mod tests;
