//! Undo for closing a terminal tab, Herdr 1's or herdr-core's, with
//! `[undo_close_tab]` on.
//!
//! Herdr ends a tab's programs as it closes it, and so does the app as a
//! herdr-core tab closes, so a tab can only come back as it was if it never
//! closed. A close therefore waits: the window moves
//! on to a neighbour and hides the tab, as tearing one off does (see
//! [`super::hidden`]), and Herdr is asked to close it only once the undo
//! window passes. Reopen Closed Tab within it lists the tab again, its
//! programs and scrollback as they were. After it, the tab is recorded like
//! any other close, so Reopen Closed Tab opens a new shell where it stood.
//!
//! A herdr-core tab waits the same way: hidden here, its terminals left
//! running, and taken out of the store once the undo window passes.
//!
//! Only this window hides the tab: Herdr's other clients, and the app's
//! other windows and computers for a herdr-core tab, list it until it
//! closes. One focused again in this window, as by Next Tab, is listed
//! again rather than closed under the user. A workspace's last tab closes at
//! once, since Herdr closes the workspace with it, and so does a tab alone
//! in its group, which has no neighbour to show in its place. As the app
//! quits or the window closes, waiting closes are queued at once, but only
//! queued: the connection drops queued work as it stops, so a close behind
//! another request, or on a connection already gone, leaves its tab open.
use super::{Location, Pick, Scope, Store, TabId, view::scope, view::store};
use crate::{SheprdWindow, browser::ClosedHerdrTab};
use gpui::{Context, Task, Window};
use serde_json::json;
use sheprd_client::Method;
use std::time::{Duration, Instant};

/// How soon a close that could not be queued is tried again, when no tick
/// comes first.
const RETRY: Duration = Duration::from_millis(100);

/// A tab whose close waits for the undo window to pass.
#[derive(Debug)]
struct Pending {
    scope: Scope,
    tab: Waiting,
    due: Instant,
}

/// The tab a close waits for.
#[derive(Debug)]
enum Waiting {
    /// A Herdr 1 tab, closed by the daemon of `boot`.
    Herdr {
        boot: String,
        closed: ClosedHerdrTab,
    },
    /// A herdr-core tab of the store, in workspace `workspace`.
    Core { id: TabId, workspace: String },
}

impl Waiting {
    /// Whether both wait for the same tab.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Herdr { closed, .. }, Self::Herdr { closed: other, .. }) => closed == other,
            (Self::Core { id, .. }, Self::Core { id: other, .. }) => id == other,
            _ => false,
        }
    }
}

impl Pending {
    fn pick(&self) -> Pick {
        match &self.tab {
            Waiting::Herdr { closed, .. } => Pick::Herdr(closed.tab_id.clone()),
            Waiting::Core { id, .. } => Pick::Page(*id),
        }
    }

    fn key(&self) -> (Scope, String) {
        let workspace = match &self.tab {
            Waiting::Herdr { closed, .. } => &closed.workspace_id,
            Waiting::Core { workspace, .. } => workspace,
        };
        (self.scope.clone(), workspace.clone())
    }

    /// The Herdr 1 tab it waits for, if it is one.
    fn herdr(&self) -> Option<&ClosedHerdrTab> {
        match &self.tab {
            Waiting::Herdr { closed, .. } => Some(closed),
            Waiting::Core { .. } => None,
        }
    }
}

/// The window's waiting closes, oldest first, and the wake for the next,
/// with the time it is for.
#[derive(Default)]
pub(crate) struct UndoClose {
    pending: Vec<Pending>,
    wake: Option<(Instant, Task<()>)>,
}

impl UndoClose {
    /// Whether the close of Herdr tab `tab` on the host `scope` is waiting,
    /// so it counts as closed. Hosts number their tabs alike.
    pub(crate) fn waits(&self, scope: &Scope, tab: &str) -> bool {
        self.pending.iter().any(|pending| {
            pending.scope == *scope && pending.herdr().is_some_and(|closed| closed.tab_id == tab)
        })
    }
}

#[cfg(test)]
impl UndoClose {
    /// Whether no close waits.
    pub(crate) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

/// What became of a waiting close on a poll.
enum Outcome {
    Wait,
    /// Herdr was asked to close it, or it is already gone.
    Done,
    /// Listed again: focused anew, its close could not be sent, or the
    /// daemon restarted under it.
    Restore,
}

impl SheprdWindow {
    /// Hides `closed` and closes it once the undo window passes, when
    /// `[undo_close_tab]` is on and the tab is not its workspace's last.
    /// Returns whether it did, so the caller sends no close of its own.
    pub(crate) fn defer_tab_close(
        &mut self,
        closed: &ClosedHerdrTab,
        cx: &mut Context<Self>,
    ) -> bool {
        let undo = self.config.undo_close_tab;
        let Some(snapshot) = self.live.snapshot.as_ref().filter(|_| undo.enabled) else {
            return false;
        };
        let host = scope(&self.endpoints[self.selected_endpoint]);
        let undo_close = &self.browser.undo;
        let others = snapshot.tabs.iter().any(|tab| {
            tab.workspace_id == closed.workspace_id
                && tab.tab_id != closed.tab_id
                && !undo_close.waits(&host, &tab.tab_id)
        });
        if !others {
            return false;
        }
        let pending = Pending {
            scope: host,
            tab: Waiting::Herdr {
                boot: snapshot.boot_id.clone(),
                closed: closed.clone(),
            },
            due: Instant::now() + undo.window,
        };
        self.wait_for_undo(pending, cx)
    }

    /// Closes the store's tab `id` as a user's Close Tab does: a herdr-core
    /// tab hides and closes once the undo window passes, when
    /// `[undo_close_tab]` is on; anything else closes at once.
    pub(crate) fn close_tab_with_undo(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.core_terminals.tab_holds_focus(id, window, cx);
        let group = (self.browser_key())
            .and_then(|key| self.browser.layouts.get(&key))
            .map(|layout| layout.owner(&Pick::Page(id)));
        if !self.defer_core_tab_close(id, cx) {
            self.close_browser_tab(id, window, cx);
            return;
        }
        // The keyboard goes to the tab shown in its place, as it does when a
        // tab closes at once, not to the hidden tab's pane.
        if focused
            && let Some(group) = group
            && let Some(shown) = self.group_pick(group)
        {
            self.show_group_tab(group, shown, window, cx);
        }
    }

    /// Hides herdr-core tab `id` of the focused workspace, its terminals
    /// running, to close it once the undo window passes. Returns whether it
    /// did. A mirror and the Herdr desktop app's tabs end nothing as they
    /// close, so they close at once.
    fn defer_core_tab_close(&mut self, id: TabId, cx: &mut Context<Self>) -> bool {
        let undo = self.config.undo_close_tab;
        let Some(tab) = store(cx)
            .and_then(|store| store.get(id))
            .filter(|_| undo.enabled)
        else {
            return false;
        };
        let driven = matches!(
            tab.location,
            Some(Location::CoreTerminal { observe: false, .. })
        ) && !tab.is_herdr_app()
            && self.core_terminals.types_into(id);
        let key = (tab.scope.clone(), tab.workspace_id.clone());
        if !driven || self.browser_key().as_ref() != Some(&key) {
            return false;
        }
        let pending = Pending {
            scope: key.0,
            tab: Waiting::Core {
                id,
                workspace: key.1,
            },
            due: Instant::now() + undo.window,
        };
        self.wait_for_undo(pending, cx)
    }

    /// Moves the window off `pending`'s tab and hides it until its close is
    /// due. Returns false, hiding nothing, when no other tab can show in its
    /// place.
    fn wait_for_undo(&mut self, pending: Pending, cx: &mut Context<Self>) -> bool {
        let pick = pending.pick();
        self.leave_tab(&pick, cx);
        // Alone in its group, the tab had no neighbour to show instead, and
        // hiding it would leave it on screen to close under the user.
        // From here no group shows it, so one that does later was moved to
        // it: by the user, or by another client's focus.
        if self.group_shows(&pick) {
            return false;
        }
        self.browser.hidden.hide(pending.key(), [pick]);
        self.browser
            .undo
            .pending
            .retain(|old| old.scope != pending.scope || !old.tab.same(&pending.tab));
        self.browser.undo.pending.push(pending);
        self.wake_undo_close(cx);
        cx.notify();
        true
    }

    /// Lists again the newest tab of the focused workspace whose close is
    /// waiting, and shows it. Returns whether there was one.
    pub(crate) fn undo_tab_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.browser_key() else {
            return false;
        };
        let Some(index) = self
            .browser
            .undo
            .pending
            .iter()
            .rposition(|pending| pending.key() == key)
        else {
            return false;
        };
        let pending = self.browser.undo.pending.remove(index);
        let pick = pending.pick();
        self.browser.hidden.show(&key, &pick);
        if let Some(group) = self.ensure_layout().map(|layout| layout.owner(&pick)) {
            self.move_tab_to_group(pick, group, window, cx);
        }
        self.wake_undo_close(cx);
        cx.notify();
        true
    }

    /// Sends the closes that are due and drops those settled, on every tick
    /// and when a wake fires.
    pub(crate) fn poll_undo_close(&mut self, cx: &mut Context<Self>) {
        if self.browser.undo.pending.is_empty() {
            return;
        }
        let now = Instant::now();
        let pending = std::mem::take(&mut self.browser.undo.pending);
        let mut kept = Vec::with_capacity(pending.len());
        for entry in pending {
            match self.settle_undo_close(&entry, now, cx) {
                Outcome::Wait => kept.push(entry),
                Outcome::Done => {}
                Outcome::Restore => self.browser.hidden.show(&entry.key(), &entry.pick()),
            }
        }
        self.browser.undo.pending = kept;
        self.wake_undo_close(cx);
    }

    /// Whether the close of `tab` on the shown host waits, for tests.
    #[cfg(test)]
    pub(crate) fn undo_waits(&self, tab: &str) -> bool {
        let host = scope(&self.endpoints[self.selected_endpoint]);
        self.browser.undo.waits(&host, tab)
    }

    /// Sends every waiting close now, as the app quits or the window goes:
    /// a tab the user closed must not outlive the window that hid it. Only
    /// queued: a close the connection drops as it stops leaves its tab open.
    /// A herdr-core tab leaves the store, and its terminals are asked to end
    /// through the cores this window reaches.
    pub(crate) fn flush_undo_close(&mut self, cx: &mut gpui::App) {
        self.browser.undo.wake = None;
        for entry in std::mem::take(&mut self.browser.undo.pending) {
            match entry.tab {
                Waiting::Herdr { boot, closed } => {
                    let handle = self
                        .endpoints
                        .iter()
                        .find(|endpoint| scope(endpoint) == entry.scope)
                        .and_then(|endpoint| endpoint.connection.handle.as_ref());
                    if let Some(handle) = handle {
                        let params = json!({ "tab_id": closed.tab_id });
                        let _ = handle.request(&boot, Method::TabClose, params);
                    }
                }
                Waiting::Core { id, workspace } => {
                    self.flush_core_close(&entry.scope, id, &workspace, cx);
                }
            }
        }
    }

    fn settle_undo_close(
        &mut self,
        entry: &Pending,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Outcome {
        let (boot, closed) = match &entry.tab {
            Waiting::Herdr { boot, closed } => (boot, closed),
            Waiting::Core { id, workspace } => {
                return self.settle_core_close(entry, *id, workspace, now, cx);
            }
        };
        let Some(index) = self
            .endpoints
            .iter()
            .position(|endpoint| scope(endpoint) == entry.scope)
        else {
            // The host is gone from the window, and its tab with it.
            return Outcome::Done;
        };
        let live = if index == self.selected_endpoint {
            &self.live
        } else {
            &self.endpoints[index].live
        };
        let Some(snapshot) = live.snapshot.as_ref() else {
            return Outcome::Wait;
        };
        // The daemon restarted: the tab it hid ended with the old boot, and
        // one listed now under its id is another tab, which must show.
        if snapshot.boot_id != *boot {
            return Outcome::Restore;
        }
        let tab = closed.tab_id.as_str();
        if !snapshot.tabs.iter().any(|open| open.tab_id == tab) {
            return Outcome::Done;
        }
        if index == self.selected_endpoint
            && self.browser_key() == Some(entry.key())
            && self.group_shows(&entry.pick())
        {
            return Outcome::Restore;
        }
        if now < entry.due {
            return Outcome::Wait;
        }
        let Some(handle) = &self.endpoints[index].connection.handle else {
            return Outcome::Wait;
        };
        match handle.request(boot, Method::TabClose, json!({ "tab_id": tab })) {
            Ok(_) => {
                let (scope, boot, closed) = (entry.scope.clone(), boot.clone(), closed.clone());
                Store::update(cx, |store| {
                    store.unmark_archiving_herdr_tab(
                        &scope,
                        &boot,
                        &closed.workspace_id,
                        &closed.tab_id,
                    );
                });
                if index == self.selected_endpoint {
                    self.record_closed_herdr_tab(closed, cx);
                } else {
                    Store::update(cx, |store| store.record_closed_herdr_tab(scope, closed));
                }
                Outcome::Done
            }
            // The queue is momentarily full: the next tick tries again.
            Err(sheprd_client::Error::Full) => Outcome::Wait,
            Err(error) => {
                tracing::warn!(%error, "Could not close a tab after its undo window");
                Outcome::Restore
            }
        }
    }

    /// Settles the waiting close of herdr-core tab `id`: closed once it is
    /// due, or listed again when it moved or was shown again.
    fn settle_core_close(
        &mut self,
        entry: &Pending,
        id: TabId,
        workspace: &str,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Outcome {
        let Some(tab) = store(cx).and_then(|store| store.get(id)).cloned() else {
            // Another window or computer closed it.
            return Outcome::Done;
        };
        if tab.scope != entry.scope || tab.workspace_id != workspace {
            return Outcome::Restore;
        }
        if self.browser_key() == Some(entry.key()) && self.group_shows(&entry.pick()) {
            return Outcome::Restore;
        }
        if now < entry.due {
            return Outcome::Wait;
        }
        self.drop_browser_tab(&tab, cx);
        Outcome::Done
    }

    /// Closes herdr-core tab `id` of `workspace` on `scope` at once as the
    /// window goes, and asks its terminals to end, as no later tick of this
    /// window will. A tab another window moved to another workspace is left
    /// open there. Only the terminals the store's copy of the tab lists, and
    /// no other tab holds, end: this window's copy may be stale.
    fn flush_core_close(&mut self, scope: &Scope, id: TabId, workspace: &str, cx: &mut gpui::App) {
        let ending = Store::update(cx, |store| {
            let tab = store.get(id)?;
            if tab.scope != *scope || tab.workspace_id != workspace {
                return None;
            }
            let tab = store.close(id)?;
            let Some(Location::CoreTerminal { panes, .. }) = &tab.location else {
                return None;
            };
            let host = crate::core_terminals::Host::of(&tab.scope);
            let unheld = store.pending_ending();
            let ending: Vec<_> = (panes.terminals().into_iter())
                .map(|terminal| (host.clone(), terminal.clone()))
                .filter(|queued| unheld.contains(queued))
                .collect();
            Some(ending)
        });
        for (host, terminal) in ending.into_iter().flatten() {
            self.end_core_terminal(&host, terminal);
        }
    }

    /// Wakes the window when the next close is due, which no tick may come
    /// for while the window is idle.
    fn wake_undo_close(&mut self, cx: &mut Context<Self>) {
        let Some(due) = self
            .browser
            .undo
            .pending
            .iter()
            .map(|entry| entry.due)
            .min()
        else {
            self.browser.undo.wake = None;
            return;
        };
        let now = Instant::now();
        if self
            .browser
            .undo
            .wake
            .as_ref()
            .is_some_and(|(set, _)| *set == due && due > now)
        {
            return;
        }
        // Past due, a close is retrying; the wake comes back for it shortly.
        let wait = due.saturating_duration_since(now).max(RETRY);
        let wake = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.poll_undo_close(cx));
        });
        self.browser.undo.wake = Some((due, wake));
    }
}

#[cfg(test)]
mod tests;
