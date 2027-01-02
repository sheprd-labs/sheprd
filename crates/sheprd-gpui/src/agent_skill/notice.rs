//! Says once where the app put its skills on its own, so an install nobody
//! asked for is never silent.
use crate::{
    SheprdWindow,
    i18n::fl,
    window::{Flash, Reminder},
};
use gpui::{App, Context, Global};

/// The computers that got skills they lacked, until the user closes the
/// message naming them.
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

/// The user closed the message naming `computers`. One added since stays.
pub(crate) fn seen(computers: &[String], cx: &mut App) {
    cx.default_global::<Added>()
        .0
        .retain(|computer| !computers.contains(computer));
}

impl SheprdWindow {
    /// Tells the user where skills were added and how to remove them, until
    /// they close it. Any other message goes first, and one that replaces
    /// this only delays it.
    pub(crate) fn tell_added_skills(&mut self, cx: &mut Context<Self>) {
        let Some(added) = cx.try_global::<Added>() else {
            return;
        };
        let shown = match &self.flash {
            None => None,
            Some((flash, _)) => match &flash.reminder {
                Some(Reminder::AddedSkills(computers)) => Some(computers),
                None => return,
            },
        };
        if shown.is_some_and(|shown| *shown == added.0) {
            return;
        }
        if added.0.is_empty() {
            // Closed in another window.
            if shown.is_some() {
                self.dismiss_flash(cx);
            }
            return;
        }
        if !self.active || self.menu.page.is_some() || self.tour.is_open() {
            return;
        }
        let computers = added.0.clone();
        let flash = Flash::success(fl!(
            "window-notices-skills-added",
            computers = computers.join(", ")
        ))
        .with_detail(fl!("window-notices-skills-added-remove"))
        .with_reminder(Reminder::AddedSkills(computers));
        self.show_flash(flash, cx);
    }
}

#[cfg(test)]
mod tests;
