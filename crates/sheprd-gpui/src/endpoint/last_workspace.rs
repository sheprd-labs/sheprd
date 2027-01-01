//! The workspace a window comes back to: brings it in front one time after
//! the start, and from then on records the one in front.
//!
//! Only this window moves. Herdr 1 keeps a focus for each connection, and the
//! front of a workspace the app keeps is the window's own.
use super::LOCAL;
use crate::{
    NavigationTarget, SheprdWindow,
    browser::{Store, scope},
    i18n::fl,
    palette::launch_root,
    window_state::Workspace,
};
use gpui::{App, Context};
use sheprd_client::protocol::ClientShellSnapshot;

/// What the shown device says about the awaited workspace.
enum Search {
    /// Its backend has not listed its workspaces yet.
    Waiting,
    Gone,
    Found(String),
}

impl SheprdWindow {
    /// Call it on each poll, after the window moved to its device and before
    /// a deferred navigation runs.
    pub(super) fn follow_workspace(&mut self, cx: &mut Context<Self>) {
        // Another device stands in for the window's own while that is offline.
        if self.catalog.window.is_none()
            || !self.catalog.initialized
            || self.catalog.restore_pending
            || self.endpoints[self.selected_endpoint].id
                != self.catalog.desired.as_deref().unwrap_or(LOCAL)
        {
            return;
        }
        // The user is on the way to a notification's place already.
        if self.pending_toast.is_some() {
            self.workspace_chosen();
        }
        if let Some(awaited) = &self.catalog.awaited_workspace {
            let found = self.search_workspace(&awaited.workspace, cx);
            if matches!(found, Search::Waiting) {
                return;
            }
            // One attempt: a failure leaves what the daemon shows.
            let kept = awaited.workspace.boot.is_none();
            self.catalog.awaited_workspace = None;
            if let Search::Found(id) = found {
                self.bring_back(&id, kept, cx);
            }
        }
        self.record_front(cx);
    }

    /// Ends the wait for the workspace of the last session, as the user chose
    /// one. Not when they did on a device that only stands in for the window's.
    pub(crate) fn workspace_chosen(&mut self) {
        let shown = &self.endpoints[self.selected_endpoint].id;
        let awaited = &mut self.catalog.awaited_workspace;
        awaited.take_if(|awaited| awaited.device == *shown);
    }

    /// Does `step`, which the app takes on its own on the device shown, such as
    /// going to the tab a layout was saved with: the user chose nothing, so
    /// the wait for the workspace of the last session goes on.
    pub(crate) fn without_choosing<T>(&mut self, step: impl FnOnce(&mut Self) -> T) -> T {
        let awaited = self.catalog.awaited_workspace.take();
        let done = step(self);
        self.catalog.awaited_workspace = awaited;
        done
    }

    /// Goes to `tab` as the user chose it, once the window can.
    pub(crate) fn choose_tab(&mut self, tab: String, cx: &mut Context<Self>) {
        self.workspace_chosen();
        if self.input_ready() && self.menu.page.is_none() {
            self.navigate(NavigationTarget::Tab(&tab), cx);
        } else {
            self.pending_navigation = Some(NavigationTarget::Tab(tab));
        }
    }

    fn search_workspace(&self, saved: &Workspace, cx: &App) -> Search {
        if saved.boot.is_none() {
            return self.search_kept(&saved.id, cx);
        }
        if !self.surface_activation_ready() {
            return Search::Waiting;
        }
        let Some(snapshot) = self.live.snapshot.as_deref() else {
            return Search::Waiting;
        };
        let workspaces = snapshot.workspaces.iter();
        let listed: Vec<_> = workspaces
            .filter_map(|workspace| herdr_workspace(snapshot, &workspace.workspace_id))
            .collect();
        saved
            .find(&listed)
            .map_or(Search::Gone, |found| Search::Found(found.id.clone()))
    }

    /// A workspace of the store is found by its ID alone: the ID is saved with
    /// it, or by the app that owns it, and stays the same. One missing was
    /// closed, unless it is not read yet.
    fn search_kept(&self, id: &str, cx: &App) -> Search {
        let scope = scope(&self.endpoints[self.selected_endpoint]);
        if self.is_kept_workspace(id) {
            return Search::Found(id.to_owned());
        }
        match cx.try_global::<Store>() {
            // This window's session takes it over on its next tick.
            Some(store) if store.kept_workspace(&scope, id).is_some() => Search::Waiting,
            Some(_) if self.owner_listed(id, &scope, cx) => Search::Gone,
            _ => Search::Waiting,
        }
    }

    fn bring_back(&mut self, id: &str, kept: bool, cx: &mut Context<Self>) {
        if kept {
            // A tab of the workspace that goes, as its layout came back first.
            // One of the user's would have ended the wait.
            self.pending_navigation = None;
            self.focus_kept_workspace(id, cx);
        } else if self.herdr_workspace_in_front() != Some(id) {
            self.pending_navigation = None;
            // Unlike a navigation of the user's it needs no surface of the
            // window's own size: another window on the same tab may hold that
            // at its size, and nothing is typed here.
            self.request_focus_change(
                &fl!("window-notices-navigate"),
                Some((&NavigationTarget::Workspace(id)).into()),
                |handle, boot| handle.focus_workspace(boot, id),
            );
        }
    }

    fn record_front(&self, cx: &mut Context<Self>) {
        let Some(shown) = self.workspace_in_front() else {
            return;
        };
        let recorded = self.recorded_workspace(cx);
        // With Herdr 1 away the first kept workspace stands in for its own.
        let stands_in = shown.boot.is_none()
            && !self.chose_kept_workspace()
            && recorded.is_some_and(|recorded| recorded.boot.is_some());
        if !stands_in && recorded != Some(&shown) {
            let device = &self.endpoints[self.selected_endpoint].id;
            self.record_workspace(device, shown, cx);
        }
    }

    fn workspace_in_front(&self) -> Option<Workspace> {
        if let Some(id) = self.kept_in_front() {
            let scope = scope(&self.endpoints[self.selected_endpoint]);
            let session = self.core_terminals.session_of(&scope)?;
            return session.workspace(id).map(kept_workspace);
        }
        // Not between a request for another focus and its answer.
        if !self.surface_activation_ready() {
            return None;
        }
        let snapshot = self.live.snapshot.as_deref()?;
        herdr_workspace(snapshot, snapshot.focused_workspace_id.as_deref()?)
    }
}

fn kept_workspace(workspace: &sheprd_session::Workspace) -> Workspace {
    Workspace {
        id: workspace.id.clone(),
        boot: None,
        folder: Some(workspace.cwd.clone()).filter(|folder| !folder.is_empty()),
        branch: workspace.branch.clone(),
        name: workspace.label.clone(),
    }
}

fn herdr_workspace(snapshot: &ClientShellSnapshot, id: &str) -> Option<Workspace> {
    let mut workspaces = snapshot.workspaces.iter();
    let workspace = workspaces.find(|workspace| workspace.workspace_id == id)?;
    Some(Workspace {
        id: id.to_owned(),
        boot: Some(snapshot.boot_id.clone()),
        folder: launch_root(snapshot, id).map(str::to_owned),
        branch: workspace.branch.clone(),
        name: workspace.label.clone(),
    })
}
