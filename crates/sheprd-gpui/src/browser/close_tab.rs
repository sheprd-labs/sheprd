//! Closing a tab of the store, and reopening a closed herdr-core tab.
//!
//! A herdr-core tab's terminals end with it, so what Reopen Closed Tab can
//! bring back is a new shell where it stood: its workspace, the folder of
//! its pane in use, its name, and its backend, recorded as it closes (see
//! [`super::closed`]). A mirror only stopped watching and one of the Herdr
//! desktop app's tabs was only hidden, so neither is recorded, nor is a tab
//! a move emptied, whose terminal runs on in another tab. A chat tab is
//! recorded as its chat instead, which reopens with its conversation where
//! the agent can load it (`crate::chat::resume`).

use super::{
    ClosedCoreTab, Location, Scope, Tab, TabId,
    closed::ClosedTab,
    groups::{GroupId, Pick},
    groups_view::neighbour,
    view::store,
};
use crate::{
    SheprdWindow,
    config::TerminalBackend,
    core_terminals::{Host, Purpose},
};
use gpui::{Context, Window};
use sheprd_backend::Spawn;

impl SheprdWindow {
    /// Closes a browser tab. The group showing it moves to the tab after it
    /// in its strip, or before it; a group of a split left with none closes.
    pub(crate) fn close_browser_tab(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = store(cx).and_then(|store| store.get(id)).cloned() else {
            return;
        };
        let pick = Pick::Page(id);
        let key = (tab.scope.clone(), tab.workspace_id.clone());
        // Only the focused workspace's strips are known here; another
        // workspace's group is given a tab when it is next shown.
        let focused = self.browser_key().as_ref() == Some(&key);
        let group = self
            .browser
            .layouts
            .get(&key)
            .filter(|_| focused)
            .map(|layout| layout.owner(&pick));
        let before = group.map_or_else(Vec::new, |group| self.group_tabs(group, cx));
        let shown = self.drop_browser_tab(&tab, cx);
        if let (Some(group), Some(shown)) = (group, shown)
            && group == shown
        {
            // Alone, a group moves among its browser tabs and otherwise
            // follows the terminal again, wherever the daemon's focus is.
            let split = self.is_split();
            let near = |tab: &Pick| split || matches!(tab, Pick::Page(_));
            match neighbour(&before, &pick, near) {
                Some(next) => self.show_group_tab(group, next, window, cx),
                None if split => self.close_group(group, window, cx),
                None => {}
            }
        }
        cx.notify();
    }

    /// Takes `tab` out of the store and the window's strips, and records a
    /// herdr-core tab for Reopen Closed Tab. Returns the group that showed
    /// it. Moving a group on is left to the caller.
    pub(super) fn drop_browser_tab(
        &mut self,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> Option<GroupId> {
        self.keep_core_workspace_folders(&tab.scope, cx);
        let closed = self.closed_entry(tab);
        let key = (tab.scope.clone(), tab.workspace_id.clone());
        let focused = self.browser_key().as_ref() == Some(&key);
        let pick = Pick::Page(tab.id);
        let shown = (self.browser.layouts.get_mut(&key)).and_then(|layout| layout.forget(&pick));
        let id = tab.id;
        super::Store::update(cx, |store| {
            store.close(id);
            match closed {
                Some(ClosedTab::Core(closed)) => {
                    store.record_closed_core_tab(key.0.clone(), closed)
                }
                Some(ClosedTab::Chat(closed)) => {
                    store.record_closed_chat_tab(key.0.clone(), closed)
                }
                Some(ClosedTab::Page(_) | ClosedTab::Herdr(_)) | None => {}
            }
        });
        self.browser.hidden.show(&key, &pick);
        self.forget_browser_tabs(|tab| tab == id);
        if !focused {
            self.browser.emptied.extend(shown);
        }
        shown
    }

    /// What Reopen Closed Tab needs of `tab`, when it is a herdr-core tab
    /// whose terminals end as it closes: its chat when a pane holds one,
    /// the one in use first, else where its shell stood.
    fn closed_entry(&self, tab: &Tab) -> Option<ClosedTab> {
        let Some(Location::CoreTerminal { observe: false, .. }) = &tab.location else {
            return None;
        };
        if tab.is_herdr_app() {
            return None;
        }
        // A move takes the tab's views first: its terminal runs on elsewhere.
        if !self.core_terminals.types_into(tab.id) {
            return None;
        }
        let active = self.core_terminals.active_terminal(tab.id)?;
        let terminals = self.core_terminals.tab_terminals(tab.id);
        let folder = |terminal| self.core_terminals.info(tab.id, terminal)?.cwd.clone();
        let chat = std::iter::once(active)
            .chain(terminals.iter().copied())
            .map(|terminal| (terminal, self.core_chat_key(tab.id, terminal)))
            .find(|(_, key)| self.chats.pane(key).is_some());
        if let Some((terminal, key)) = chat {
            let local = self.core_terminals.host_of(tab.id) == Host::Local;
            return self
                .closed_chat_tab(&key, &tab.workspace_id, local, folder(terminal))
                .map(ClosedTab::Chat);
        }
        let cwd = std::iter::once(active).chain(terminals).find_map(folder);
        Some(ClosedTab::Core(ClosedCoreTab {
            workspace_id: tab.workspace_id.clone(),
            cwd,
            // The window's copy, which holds a rename not saved yet.
            name: self.core_terminals.tab_name(tab.id),
            backend: TerminalBackend::owner(active),
        }))
    }

    /// Opens a new shell tab in `scope` where `closed` stood, focused, as
    /// New Terminal would. False when the start could not be queued.
    pub(super) fn reopen_core_tab(
        &mut self,
        scope: &Scope,
        closed: &ClosedCoreTab,
        cx: &mut Context<Self>,
    ) -> bool {
        let purpose = Purpose::Tab {
            focus: true,
            group: None,
            scope: scope.clone(),
            workspace: closed.workspace_id.clone(),
        };
        let spawn = Spawn {
            cwd: closed.cwd.clone(),
            ..Spawn::default()
        };
        let queued =
            self.start_named_core_tab(purpose, spawn, closed.backend, closed.name.clone(), cx);
        cx.notify();
        queued
    }
}
