use super::store;
use crate::{
    SheprdWindow,
    browser::{GroupId, Location, Pick, Shown, WebUrl},
    config::chat::LinkCommand,
    i18n::fl,
    window::Flash,
};
use gpui::{App, Context, Window};

impl SheprdWindow {
    /// Runs a web-link binding using the clicked link and the chat that owns it.
    pub(crate) fn run_chat_link_commands(
        &mut self,
        pane: &str,
        url: WebUrl,
        commands: &[LinkCommand],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !crate::browser::embedded() {
            self.show_flash(Flash::warning(fl!("browser-unsupported")), cx);
            return;
        }
        self.ensure_layout();
        let mut group = self.chat_link_group(pane, cx);
        // Reserve the tab before splitting so a full store leaves no empty split.
        let Some(id) = self.add_browser_tab(Some(url), cx) else {
            return;
        };
        for command in commands {
            match command {
                LinkCommand::SplitIfNeeded => {
                    if let Some(source) = group {
                        group = self.browser_group_beside(source, cx);
                        if group.is_none() {
                            self.split_group(source, window, cx);
                            group = self.active_group();
                        }
                    }
                }
                LinkCommand::NewBrowserTab => self.show_browser_tab_in(group, id, window, cx),
            }
        }
    }

    fn chat_link_group(&self, pane: &str, cx: &App) -> Option<GroupId> {
        self.group_slots()
            .into_iter()
            .find_map(|slot| {
                let Shown::Page(tab) = self.group_shown(slot.id, cx) else {
                    return None;
                };
                self.core_terminals
                    .visible_chat_panes(tab)
                    .into_iter()
                    .any(|terminal| self.core_chat_key(tab, terminal) == pane)
                    .then_some(slot.id)
            })
            .or_else(|| self.primary_group())
    }

    /// Prefer a group that already has browser tabs, then the closest group.
    /// When two groups are the same distance away, prefer the one on the right.
    fn browser_group_beside(&self, source: GroupId, cx: &App) -> Option<GroupId> {
        let slots = self.group_slots();
        let origin = slots.iter().find(|slot| slot.id == source)?.index;
        slots
            .into_iter()
            .filter(|slot| slot.id != source)
            .min_by_key(|slot| {
                let has_browser = self.group_tabs(slot.id, cx).iter().any(|pick| {
                    let Pick::Page(id) = pick else {
                        return false;
                    };
                    store(cx)
                        .and_then(|store| store.get(*id))
                        .is_some_and(|tab| {
                            !tab.place.is_editor()
                                && tab.location.as_ref().is_none_or(Location::is_page)
                        })
                });
                (
                    !has_browser,
                    slot.index.abs_diff(origin),
                    slot.index < origin,
                )
            })
            .map(|slot| slot.id)
    }
}
