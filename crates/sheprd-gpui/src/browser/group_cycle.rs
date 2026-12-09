//! Cycles the tabs of the group that holds the keyboard.

use super::{Location, Pick, Shown, groups_view::stepped, view::store};
use crate::{SheprdWindow, controls::Command};
use gpui::{App, Context, Window};

impl SheprdWindow {
    pub(crate) fn step_tab_in_group(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.activation_deadline.is_some() {
            return;
        }
        let keyboard = self.browser.pages.keyboard_page().and_then(|id| {
            self.group_slots()
                .into_iter()
                .find(|slot| self.group_shown(slot.id, cx) == Shown::Page(id))
                .map(|slot| slot.id)
        });
        let Some(group) = keyboard.or_else(|| self.ensure_layout().map(|layout| layout.active()))
        else {
            return;
        };
        let current = match self.group_shown(group, cx) {
            Shown::Page(id) => Pick::Page(id),
            Shown::Terminal => {
                let Some(pick) = self.group_pick(group).or_else(|| {
                    self.focused_herdr_tab()
                        .map(|tab| Pick::Herdr(tab.to_owned()))
                }) else {
                    return;
                };
                pick
            }
            Shown::Elsewhere(tab) => Pick::Herdr(tab),
            Shown::Empty => return,
        };
        let browser = is_browser(&current, cx);
        let tabs: Vec<_> = self
            .group_tabs(group, cx)
            .into_iter()
            .filter(|pick| is_browser(pick, cx) == browser)
            .collect();
        let direction = if command == Command::NextTabInGroup {
            Command::NextTab
        } else {
            Command::PreviousTab
        };
        if let Some(target) = stepped(&tabs, Some(&current), direction)
            && target != &current
        {
            self.show_group_tab(group, target.clone(), window, cx);
        }
    }
}

fn is_browser(pick: &Pick, cx: &App) -> bool {
    let Pick::Page(id) = pick else {
        return false;
    };
    store(cx)
        .and_then(|store| store.get(*id))
        .is_some_and(|tab| {
            !tab.place.is_editor()
                && matches!(
                    tab.location,
                    None | Some(Location::Web { .. } | Location::Local { .. })
                )
        })
}
