//! The sidebar's pull requests section: the pull requests of the chat in
//! front, the same ones its right pane lists, open ones and drafts before
//! merged and closed ones. This file reads what the window already holds and
//! prepares rows; `render` draws them, in the look every layout shares. What
//! no page or lookup knows of a pull request, the section reads from GitHub
//! itself; one whose state nothing knows, such as in a repository the
//! account cannot read, has a row all the same.

mod render;
#[cfg(test)]
mod tests;

use crate::chat::{
    Route,
    chats::ChatPane,
    rail_pulls::{RailPulls, Reader},
};
use crate::{
    SheprdWindow,
    browser::{self, Shown},
    notifications::safe_text,
    orchestrator::{CheckState, Item, PrStatus, Review, ReviewerState},
    pull_request::{Outcome, PullRequest as Read, State, Tone},
};
use gpui::App;
use gpui::Context;
use sheprd_chat_protocol::PullRequest;
use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    rc::Rc,
    time::Duration,
};

/// Rows drawn; the count in the heading still says how many there are.
pub(super) const MAX_ROWS: usize = 50;
/// Characters kept of a title: display text.
const MAX_TITLE: usize = 200;
/// How often the section reads an open pull request again. Slower than a
/// chat rail's reads: a row shows only the title, the lifecycle and what the
/// checks add up to.
const READ_EVERY: Duration = Duration::from_secs(300);
/// Workspaces whose last chat in front is remembered before those whose
/// chat is gone are forgotten.
const MAX_FRONTS: usize = 128;

/// The section's reader of pull requests.
pub(crate) fn reads() -> RailPulls {
    RailPulls::section(READ_EVERY)
}

/// Where a pull request stands, as its one status icon shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Standing {
    Approved,
    ChangesRequested,
    /// A review is still to come.
    Pending,
    Merged,
    Draft,
    Closed,
    /// Open, with no review status listed for it; the tone is what a lookup
    /// of its branch or a read of it gave, as the chat rail colors it.
    Plain(Option<Tone>),
}

/// What the checks of a pull request add up to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Checks {
    pub(super) state: CheckState,
    pub(super) failed: usize,
    pub(super) total: usize,
}

/// One row of the section, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) number: u64,
    pub(super) repo: String,
    pub(super) url: String,
    /// What a page, a lookup or a read knows as its title; the row shows
    /// the repository when that is empty.
    pub(super) title: Option<String>,
    pub(super) standing: Standing,
    /// `None` when its checks are not known, or it has none.
    pub(super) checks: Option<Checks>,
    /// The Pull requests page's key for it, when that page lists it.
    pub(super) item: Option<String>,
}

impl Row {
    /// Whether it leads the list: not merged or closed, as far as anything
    /// knows.
    pub(super) fn open(&self) -> bool {
        !matches!(self.standing, Standing::Merged | Standing::Closed)
    }
}

/// The pull requests, once each, by repository then number.
pub(super) fn ordered(pulls: impl IntoIterator<Item = PullRequest>) -> Vec<PullRequest> {
    let mut seen = HashSet::new();
    let mut all: Vec<PullRequest> = pulls
        .into_iter()
        .filter(|pull| seen.insert(pull.url.to_ascii_lowercase()))
        .collect();
    all.sort_by(|left, right| {
        left.repo
            .to_ascii_lowercase()
            .cmp(&right.repo.to_ascii_lowercase())
            .then(left.number.cmp(&right.number))
    });
    all
}

/// Where the pull request stands: its lifecycle when it is over or a draft,
/// else the forge's verdict on its reviews. With no verdict, any request for
/// changes counts, then approval nobody still waits on, else a review is due.
fn standing(state: &str, status: Option<&PrStatus>) -> Standing {
    match state {
        "merged" => return Standing::Merged,
        "closed" => return Standing::Closed,
        "draft" => return Standing::Draft,
        _ => {}
    }
    let Some(status) = status else {
        return Standing::Plain(None);
    };
    match status.review {
        Some(Review::Approved | Review::ApprovedWithSuggestions) => Standing::Approved,
        Some(Review::ChangesRequested | Review::Rejected | Review::WaitingForAuthor) => {
            Standing::ChangesRequested
        }
        Some(Review::Required) => Standing::Pending,
        None => {
            let reviewers = status.reviewers();
            let any = |wanted| reviewers.iter().any(|who| who.state == wanted);
            if any(ReviewerState::ChangesRequested) {
                Standing::ChangesRequested
            } else if any(ReviewerState::Approved) && !any(ReviewerState::Pending) {
                Standing::Approved
            } else {
                Standing::Pending
            }
        }
    }
}

/// Where a pull request read from GitHub stands: its lifecycle, else the
/// tone its checks and reviews give. `None` when the read does not say.
fn read_standing(read: &Read) -> Option<Standing> {
    Some(match read.state {
        State::Merged => Standing::Merged,
        State::Closed => Standing::Closed,
        State::Open if read.is_draft => Standing::Draft,
        State::Open => Standing::Plain(Some(read.tone())),
        State::Unknown => return None,
    })
}

/// The checks the Pull requests page lists, else, before that page has read
/// them, those a lookup or a read of the pull request found.
fn checks(status: Option<&PrStatus>, read: Option<&Read>) -> Option<Checks> {
    match (status, read) {
        (Some(status), _) => Some(Checks {
            state: status.checks_state()?,
            failed: status
                .checks
                .iter()
                .filter(|check| check.state == CheckState::Failed)
                .count(),
            total: status.checks.len(),
        }),
        (None, Some(read)) => read_checks(read),
        (None, None) => None,
    }
}

fn read_checks(read: &Read) -> Option<Checks> {
    Some(Checks {
        state: match read.checks_outcome()? {
            Outcome::Failed => CheckState::Failed,
            Outcome::Pending => CheckState::Pending,
            Outcome::Passed => CheckState::Passed,
            Outcome::Skipped => CheckState::Skipped,
        },
        failed: read
            .check_list()
            .filter(|(_, outcome)| *outcome == Outcome::Failed)
            .count(),
        total: read.check_list().count(),
    })
}

/// The row for `pull`: what the Pull requests page lists of it, else what
/// a lookup of its branch or a read of it knows. With nothing known, as for
/// one the account cannot read, it has the plain status and no title.
pub(super) fn row(
    pull: &PullRequest,
    listed: Option<(&Item, Option<&PrStatus>)>,
    read: Option<&Read>,
) -> Row {
    let (title, standing, item) = match listed {
        Some((item, status)) => (
            item.title.as_str(),
            standing(&item.state, status),
            Some(item.key.canonical()),
        ),
        None => (
            read.map_or("", |read| read.title.as_str()),
            read.and_then(read_standing)
                .unwrap_or(Standing::Plain(None)),
            None,
        ),
    };
    Row {
        number: pull.number,
        repo: safe_text(&pull.repo, MAX_TITLE),
        url: pull.url.clone(),
        title: Some(safe_text(title, MAX_TITLE)).filter(|title| !title.is_empty()),
        standing,
        checks: checks(listed.and_then(|(_, status)| status), read),
        item,
    }
}

/// The section's pull requests in order, kept until what they come from
/// changes, so a tick does not copy, dedupe and sort them again.
#[derive(Default)]
pub(crate) struct List {
    /// The chat last in front in each workspace, by its pane, for while the
    /// pane in use there runs none.
    fronts: HashMap<(browser::Scope, String), String>,
    key: Option<u64>,
    pulls: Rc<Vec<PullRequest>>,
    /// How many times the list was rebuilt, and how many times its key was
    /// worked out.
    #[cfg(test)]
    pub(crate) rebuilds: usize,
    #[cfg(test)]
    pub(crate) keys: usize,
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
    fn workspace_chats<'a>(
        &'a self,
        route: Option<&'a Route>,
        scope: &'a browser::Scope,
        workspace: &'a str,
    ) -> impl Iterator<Item = &'a ChatPane> + 'a {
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

    /// The pull request of the branch of workspace `workspace` of `scope`,
    /// whether or not a chat works on it.
    fn branch_pull_request(&self, scope: &browser::Scope, workspace: &str) -> Option<PullRequest> {
        let index = self
            .endpoints
            .iter()
            .position(|endpoint| browser::scope(endpoint) == *scope)?;
        self.workspace_own_pull_request(index, workspace)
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
        // What the chat's right pane lists: its branch's, then its own.
        let branch = selected
            .as_ref()
            .filter(|_| chat.is_some())
            .and_then(|(scope, workspace)| self.branch_pull_request(scope, workspace));
        let named = chat
            .map(|chat| chat.session.transcript().pull_requests.as_slice())
            .unwrap_or_default();
        let mut hasher = DefaultHasher::new();
        selected.hash(&mut hasher);
        chat.map(|chat| &chat.target.pane_id).hash(&mut hasher);
        branch.is_some().hash(&mut hasher);
        named.len().hash(&mut hasher);
        for pull in branch.iter().chain(named) {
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
        list.pulls = Rc::new(ordered(branch.into_iter().chain(named.iter().cloned())));
        list.key = Some(key);
        #[cfg(test)]
        {
            list.rebuilds += 1;
        }
    }

    /// The cached list: the pull requests of the chat in front, once each, in
    /// order, as of the last [`Self::follow_pull_requests`]. Reads the cache
    /// as it is.
    fn pull_request_list(&self) -> Rc<Vec<PullRequest>> {
        Rc::clone(&self.sidebar_pull_requests_list.borrow().pulls)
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

    /// Whether the section would draw other rows than it last did, as one
    /// number: its pull requests with what a lookup or a read knows of them,
    /// and every Orchestrator view's revision, which
    /// moves when statuses are read. Cheap enough for each tick.
    pub(in crate::sidebar) fn pull_requests_signature(&self, cx: &App) -> u64 {
        let pulls = self.pull_request_list();
        let mut hasher = DefaultHasher::new();
        pulls.len().hash(&mut hasher);
        for pull in pulls.iter() {
            pull.url.hash(&mut hasher);
            // A title, how it stands, and its checks.
            if let Some(read) = self.rail_pull_request(&pull.url) {
                read.title.hash(&mut hasher);
                std::mem::discriminant(&read.state).hash(&mut hasher);
                read.is_draft.hash(&mut hasher);
                std::mem::discriminant(&read.tone()).hash(&mut hasher);
                read_checks(&read)
                    .map(|checks| {
                        let state = std::mem::discriminant(&checks.state);
                        (state, checks.failed, checks.total)
                    })
                    .hash(&mut hasher);
            }
        }
        for (id, view) in self.orchestrator_views() {
            (id, view.read(cx).revision()).hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Starts reading the pull requests [`Self::sidebar_pulls_to_read`]
    /// names that are due. Called once in each window tick.
    pub(crate) fn poll_sidebar_pulls(&mut self, cx: &mut Context<Self>) {
        let urls = self.sidebar_pulls_to_read(cx);
        self.read_pulls(Reader::Sidebar, urls, cx);
    }

    /// The addresses, newest first, of the pull requests the section reads
    /// from GitHub itself while it shows its rows: those the Pull requests
    /// page does not list.
    pub(in crate::sidebar) fn sidebar_pulls_to_read(&self, cx: &App) -> Vec<String> {
        if !self.sidebar_shows_pull_requests() {
            return Vec::new();
        }
        let pulls = self.pull_request_list();
        let wanted: HashSet<String> = pulls
            .iter()
            .map(|pull| pull.url.to_ascii_lowercase())
            .collect();
        let listed: HashSet<String> = self
            .section_view()
            .map(|view| {
                view.read(cx)
                    .pull_requests_in(&wanted)
                    .into_keys()
                    .collect()
            })
            .unwrap_or_default();
        let mut unknown: Vec<&PullRequest> = pulls
            .iter()
            .filter(|pull| !listed.contains(&pull.url.to_ascii_lowercase()))
            .collect();
        unknown.sort_by_key(|pull| std::cmp::Reverse(pull.number));
        unknown.into_iter().map(|pull| pull.url.clone()).collect()
    }

    /// Refreshes the cached list, then redraws the cached sidebar when its
    /// pull requests section changed. A chat's update redraws only the
    /// terminal, so without this a new pull request shows only once
    /// something else redraws the sidebar.
    ///
    /// Called once in each window tick, after the chats are polled. Every
    /// reader takes the list as this left it, so one tick works out the key
    /// once. A reader that runs earlier in the tick, such as the
    /// Orchestrator poll, sees the list of the tick before.
    pub(crate) fn follow_pull_requests(&self, cx: &mut Context<Self>) {
        self.refresh_pull_request_list(cx);
        let signature = self.pull_requests_signature(cx);
        self.sidebar_view
            .update(cx, |view, cx| view.follow_pull_requests(signature, cx));
    }

    /// The section's rows, drawn at most [`MAX_ROWS`], and how many pull
    /// requests there are. Merged and closed ones follow the others, each
    /// group in the list's order. Reads only what the window holds.
    pub(in crate::sidebar) fn pull_request_rows(&self, cx: &App) -> (Vec<Row>, usize) {
        let pulls = self.pull_request_list();
        if pulls.is_empty() {
            return (Vec::new(), 0);
        }
        let wanted: HashSet<String> = pulls
            .iter()
            .map(|pull| pull.url.to_ascii_lowercase())
            .collect();
        let view = self.section_view();
        let view = view.as_ref().map(|view| view.read(cx));
        let listed = view.map(|view| view.pull_requests_in(&wanted));
        let mut rows: Vec<Row> = pulls
            .iter()
            .map(|pull| {
                let found = listed
                    .as_ref()
                    .and_then(|listed| listed.get(&pull.url.to_ascii_lowercase()))
                    .copied();
                let read = self.rail_pull_request(&pull.url);
                row(pull, found, read.as_deref())
            })
            .collect();
        rows.sort_by_key(|row| !row.open());
        let total = rows.len();
        rows.truncate(MAX_ROWS);
        (rows, total)
    }
}
