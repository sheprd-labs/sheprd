//! The sidebar's pull requests section: the list of the chat in front, as
//! its right pane draws it (`pull_request::list`). This file finds that chat,
//! tells the cached sidebar when its list changed, and reads from GitHub what
//! no page or lookup knows of the pull requests in it; `render` draws the
//! section.

mod render;

use crate::chat::{
    Route,
    chats::ChatPane,
    rail_pulls::{RailPulls, Reader},
};
use crate::{
    SheprdWindow,
    browser::{self, Shown},
    orchestrator::Listings,
    pull_request::list,
    shared_reads::Shared,
};
use gpui::App;
use gpui::Context;
use sheprd_chat_protocol::PullRequest;
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    rc::Rc,
    time::{Duration, Instant},
};

/// How often the section reads an open pull request again. Slower than a
/// chat rail's reads: a row shows only the title, the lifecycle and what the
/// checks add up to.
const READ_EVERY: Duration = Duration::from_secs(300);
/// Workspaces whose last chat in front is remembered before those whose
/// chat is gone are forgotten.
const MAX_FRONTS: usize = 128;

/// How long the section's rows stand while nothing they come from changed.
/// The store of what lookups and reads found counts its changes, but also
/// stops giving an answer some minutes after it came, which it does not count.
const ROWS_STAND: Duration = Duration::from_secs(30);

/// The section's reader of pull requests.
pub(crate) fn reads() -> Shared<RailPulls> {
    Shared::new(RailPulls::section(READ_EVERY))
}

/// The workspace in front and its chat in front, by its pane.
type Front = ((browser::Scope, String), String);

/// The chat in front and what its list names, kept until what they come
/// from changes, so a tick does not copy them again.
#[derive(Default)]
pub(crate) struct List {
    /// The chat last in front in each workspace, by its pane, for while the
    /// pane in use there runs none.
    fronts: HashMap<(browser::Scope, String), String>,
    front: Option<Front>,
    key: Option<u64>,
    /// In the list's order.
    pulls: Rc<Vec<PullRequest>>,
    drawn: Option<Drawn>,
    /// How many times the list was rebuilt, and how many times its key was
    /// worked out.
    #[cfg(test)]
    pub(crate) rebuilds: usize,
    #[cfg(test)]
    pub(crate) keys: usize,
}

/// The list the section draws, and what it was made from beyond what it says
/// of itself, so a tick makes it again only when some of that changed.
struct Drawn {
    list: Rc<list::List>,
    /// The key of the pull requests it names.
    key: Option<u64>,
    /// What the Pull requests page listed; `None` before there is one.
    page: Option<Listings>,
    /// The revision of what lookups and reads found.
    found: u64,
    at: Instant,
}

/// Hashes every field of a pull request that a row reads.
fn hash_pull(pull: &PullRequest, hasher: &mut DefaultHasher) {
    pull.number.hash(hasher);
    pull.repo.hash(hasher);
    pull.url.hash(hasher);
}

impl SheprdWindow {
    /// The chats of the workspace `workspace` of `scope`, resting ones
    /// included: chats set aside for room keep their transcripts, so they
    /// count. `route` is the selected host's, worked out once by the caller.
    fn workspace_chats<'a: 'b, 'b>(
        &'a self,
        route: Option<&'b Route>,
        scope: &'b browser::Scope,
        workspace: &'b str,
    ) -> impl Iterator<Item = &'a ChatPane> + 'b {
        self.chats.panes_and_resting().filter(move |chat| {
            self.chat_workspace_via(chat, route)
                .is_some_and(|(index, id)| {
                    id == workspace
                        && self
                            .endpoints
                            .get(index)
                            .is_some_and(|endpoint| browser::scope(endpoint) == *scope)
                })
        })
    }

    /// The key of the pane in use in the workspace in front, whether or not
    /// it runs a chat. This is the pane its tab types into, not the one that
    /// holds the keyboard, so a click in the sidebar does not change it.
    /// `None` while a page, such as a browser tab, is in front.
    fn pane_in_front(&self, cx: &App) -> Option<String> {
        match self.active_group().map(|group| self.group_shown(group, cx)) {
            Some(Shown::Page(tab)) => {
                let terminal = self.core_terminals.active_terminal(tab)?;
                Some(self.core_chat_key(tab, terminal))
            }
            Some(Shown::Terminal) | None => self.live.snapshot.as_ref()?.focused_pane_id.clone(),
            Some(_) => None,
        }
    }

    /// Brings the cached list up to date with what the window holds, and
    /// rebuilds it only when what it comes from changed. This is the one
    /// place the list's key is worked out, once for each call.
    ///
    /// The key hashes in place, with no copy and no sort: the workspace in
    /// front, its chat in front, its branch's pull request, the length of
    /// the chat's list, and every field of its pull requests that a row
    /// reads.
    fn refresh_pull_request_list(&self, cx: &App) {
        // No selected workspace, so no pull requests, where the section has
        // no place:
        // - The Devices layout lists devices and their agents, with no
        //   spaces list to sit under.
        // - A Moonframe window draws its own sidebar. Its host can still ask
        //   for `Region::Sidebar`, which reaches `render_sidebar`, so the
        //   section must not draw there either.
        let selected = (self.config.layout.mode.lists_workspaces() && !self.hosted)
            .then(|| self.browser_key())
            .flatten();
        let route = self.selected_chat_route();
        let mut list = self.sidebar_pull_requests_list.borrow_mut();
        let chat = selected.as_ref().and_then(|key| {
            let (scope, workspace) = key;
            let find = |pane: &str| {
                self.workspace_chats(route.as_ref(), scope, workspace)
                    .find(|chat| chat.target.pane_id == pane)
            };
            if let Some(chat) = self.pane_in_front(cx).and_then(|pane| find(&pane)) {
                let pane = &chat.target.pane_id;
                if list.fronts.get(key) != Some(pane) {
                    if list.fronts.len() >= MAX_FRONTS {
                        list.fronts.retain(|_, pane| {
                            self.chats
                                .panes_and_resting()
                                .any(|chat| chat.target.pane_id == *pane)
                        });
                    }
                    list.fronts.insert(key.clone(), pane.clone());
                }
                return Some(chat);
            }
            // Another kind of pane is in use: the chat last in front stays.
            list.fronts.get(key).and_then(|pane| find(pane))
        });
        let own = chat.and_then(|chat| self.chat_own_pull_request(chat));
        let named = chat
            .map(|chat| chat.session.transcript().pull_requests.as_slice())
            .unwrap_or_default();
        let mut hasher = DefaultHasher::new();
        selected.hash(&mut hasher);
        chat.map(|chat| &chat.target.pane_id).hash(&mut hasher);
        own.is_some().hash(&mut hasher);
        named.len().hash(&mut hasher);
        for pull in own.iter().chain(named) {
            hash_pull(pull, &mut hasher);
        }
        let key = hasher.finish();
        #[cfg(test)]
        {
            list.keys += 1;
        }
        if list.key == Some(key) {
            return;
        }
        let pulls = chat.map(|chat| self.pull_requests_named(chat).iter().cloned().collect());
        list.pulls = Rc::new(pulls.unwrap_or_default());
        let pane = chat.map(|chat| chat.target.pane_id.clone());
        list.front = selected.zip(pane);
        list.key = Some(key);
        #[cfg(test)]
        {
            list.rebuilds += 1;
        }
    }

    /// The chat whose list the section draws, as of the last
    /// [`Self::follow_pull_requests`].
    fn front_chat(&self) -> Option<&ChatPane> {
        let list = self.sidebar_pull_requests_list.borrow();
        let ((scope, workspace), pane) = list.front.as_ref()?;
        let route = self.selected_chat_route();
        let mut chats = self.workspace_chats(route.as_ref(), scope, workspace);
        chats.find(|chat| chat.target.pane_id == *pane)
    }

    /// The section's list, as of the last [`Self::follow_pull_requests`].
    /// The sidebar's view holds it too, but cannot be read while it draws.
    fn followed_pull_requests(&self) -> Option<Rc<list::List>> {
        let list = self.sidebar_pull_requests_list.borrow();
        list.drawn.as_ref().map(|drawn| drawn.list.clone())
    }

    /// The section's list, the one the right pane of the chat in front
    /// draws, as the sidebar was last told; `None` when there is nothing to
    /// list.
    #[cfg(test)]
    pub(crate) fn front_pull_request_list(&self, cx: &App) -> Option<list::List> {
        self.sidebar_view.read(cx).pull_requests.as_deref().cloned()
    }

    /// Whether `drawn` still says of `chat` what [`Self::pull_request_list`]
    /// would, by what that reads.
    fn still_drawn(&self, drawn: &Drawn, chat: &ChatPane, cx: &App) -> bool {
        let list = &drawn.list;
        drawn.key == self.sidebar_pull_requests_list.borrow().key
            && drawn.found == self.menu.pr_cache.revision()
            && drawn.at.elapsed() < ROWS_STAND
            && list.signed_out == self.github_signed_out()
            && list.uncommitted == (list.own && self.chat_uncommitted(chat, cx))
            && match (self.section_view(), &drawn.page) {
                (Some(view), Some(page)) => view.read(cx).still_lists(page),
                (None, None) => true,
                (Some(_), None) | (None, Some(_)) => false,
            }
    }

    /// Makes the section's list again when something it comes from changed.
    fn refresh_drawn_pull_requests(&self, cx: &App) {
        // Out of the cell while it is made: making it reads the cell.
        let drawn = self.sidebar_pull_requests_list.borrow_mut().drawn.take();
        let chat = self
            .front_chat()
            .filter(|_| self.sidebar_wants_pull_requests());
        let drawn = chat.map(|chat| match drawn {
            Some(drawn) if self.still_drawn(&drawn, chat, cx) => drawn,
            _ => Drawn {
                list: Rc::new(self.pull_request_list(chat, cx)),
                key: self.sidebar_pull_requests_list.borrow().key,
                page: self.section_view().map(|view| view.read(cx).listings()),
                found: self.menu.pr_cache.revision(),
                at: Instant::now(),
            },
        });
        self.sidebar_pull_requests_list.borrow_mut().drawn = drawn;
    }

    /// Whether the chat in front has pull requests for the section, even
    /// while the activity bar is off.
    pub(crate) fn sidebar_wants_pull_requests(&self) -> bool {
        !self.sidebar_pull_requests_list.borrow().pulls.is_empty()
    }

    /// Whether the section is unfolded and its list has a place on screen:
    /// the native expanded sidebar, not replaced by another page. What keeps
    /// the statuses it reads on the fast refresh.
    pub(crate) fn sidebar_shows_pull_requests(&self) -> bool {
        // `!self.hosted` repeats the list's own gate: a hosted window has no
        // list, so `sidebar_wants_pull_requests` is already false for it.
        !self.hosted
            && !self.sidebar_pull_requests_folded
            && matches!(self.sidebar_mode(), super::SidebarMode::Expanded)
            && self.activity_section().is_none()
            && self.mod_app().is_none()
            && self.sidebar_wants_pull_requests()
    }

    /// Starts reading the pull requests [`Self::sidebar_pulls_to_read`]
    /// names that are due. Called once in each window tick.
    pub(crate) fn poll_sidebar_pulls(&mut self, cx: &mut Context<Self>) {
        let urls = self.sidebar_pulls_to_read(cx);
        self.read_pulls(Reader::Sidebar, urls, cx);
    }

    /// The addresses, in the list's order, of the pull requests the section
    /// reads from GitHub itself while it shows its rows: those it draws that
    /// the Pull requests page does not list, as of the last
    /// [`Self::follow_pull_requests`].
    pub(in crate::sidebar) fn sidebar_pulls_to_read(&self, cx: &App) -> Vec<String> {
        if !self.sidebar_shows_pull_requests() {
            return Vec::new();
        }
        let list = self.sidebar_view.read(cx).pull_requests.as_ref();
        list.into_iter()
            .flat_map(|list| &list.rows)
            .filter(|row| row.item.is_none())
            .map(|row| row.url.clone())
            .collect()
    }

    /// Refreshes the cached list, then redraws the cached sidebar when its
    /// pull requests section changed. A chat's update redraws only the
    /// terminal, so without this a new pull request shows only once
    /// something else redraws the sidebar.
    ///
    /// What is compared is the very list the section draws, so nothing it
    /// draws can change without a redraw. Making it is one pass over what the
    /// Pull requests page lists, so it is made only when something it comes
    /// from changed, and never while the chat in front names no pull request.
    ///
    /// Called once in each window tick, after the chats are polled. Every
    /// reader takes the list as this left it, so one tick works out the key
    /// once. A reader that runs earlier in the tick, such as the
    /// Orchestrator poll, sees the list of the tick before.
    pub(crate) fn follow_pull_requests(&self, cx: &mut Context<Self>) {
        self.refresh_pull_request_list(cx);
        self.refresh_drawn_pull_requests(cx);
        let list = self.followed_pull_requests();
        self.sidebar_view
            .update(cx, |view, cx| view.follow_pull_requests(list, cx));
    }
}
