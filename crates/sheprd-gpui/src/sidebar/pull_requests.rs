//! The sidebar's pull requests section: the open and draft pull requests
//! the chats of the selected workspace work on, lowest number first, each
//! with its number, title and where it stands. This file reads what the
//! window already holds and prepares rows; `render` draws them, in the look
//! every layout shares. What no page or lookup knows of a pull request, the
//! section reads from GitHub itself.

mod render;
#[cfg(test)]
mod tests;

use crate::chat::{
    Route,
    chats::ChatPane,
    rail_pulls::{RailPr, RailPulls, Reader},
};
use crate::{
    SheprdWindow, browser,
    notifications::safe_text,
    orchestrator::{Item, PrStatus, Review, ReviewerState},
    pull_request::{PullRequest as Read, State, Tone},
};
use gpui::App;
use gpui::Context;
use sheprd_chat_protocol::PullRequest;
use sheprd_github::pull_request::MergeState;
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    rc::Rc,
    time::Duration,
};

/// Rows drawn; the count in the heading still says how many there are.
pub(super) const MAX_ROWS: usize = 50;
/// Characters kept of a title: display text.
const MAX_TITLE: usize = 200;
/// How often the section reads an open pull request again. Slower than a
/// chat rail's reads, since only the title and the lifecycle show.
const READ_EVERY: Duration = Duration::from_secs(300);

/// The section's reader of pull requests.
pub(crate) fn reads() -> RailPulls {
    RailPulls::every(READ_EVERY)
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
    /// Sheprd has no status for it; the tone is what a lookup of its
    /// branch gave, as the chat rail colors it.
    Plain(Option<Tone>),
}

/// One row of the section, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) number: u64,
    pub(super) repo: String,
    pub(super) url: String,
    /// What a page, a lookup or a read knows as its title; the row shows
    /// the repository until one of them does.
    pub(super) title: Option<String>,
    pub(super) standing: Standing,
    /// The Pull requests page's key for it, when that page lists it.
    pub(super) item: Option<String>,
    /// Whether the row offers its merge button: the Pull requests page
    /// lists it, it is approved, and GitHub would merge it now (checks
    /// passed, no conflicts). The page checks a stack's lower layers
    /// before it shows the merge methods.
    pub(super) mergeable: bool,
}

impl Row {
    /// Whether the section lists it: open or a draft, or not known yet.
    pub(super) fn open(&self) -> bool {
        !matches!(self.standing, Standing::Merged | Standing::Closed)
    }
}

/// The pull requests of every chat, once each, by repository then number.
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

/// Whether a listed pull request may offer a merge from its row: approved,
/// and GitHub says it would merge it now. `Clean` also means that its checks
/// passed and that it has no conflicts. An open draft, a merged or a closed
/// one has another standing, so it never qualifies.
fn mergeable(standing: Standing, status: Option<&PrStatus>) -> bool {
    standing == Standing::Approved && status.is_some_and(|status| status.merge == MergeState::Clean)
}

/// Where a pull request read from GitHub stands: its lifecycle, else the
/// tone its checks and reviews give.
fn read_standing(read: &Read) -> Standing {
    match read.state {
        State::Merged => Standing::Merged,
        State::Closed => Standing::Closed,
        State::Open if read.is_draft => Standing::Draft,
        State::Open => Standing::Plain(Some(read.tone())),
        State::Unknown => Standing::Plain(None),
    }
}

/// The row for `pull`: what the Pull requests page lists of it, else what
/// a lookup of its branch or a read of it knows, else only its number and
/// repository.
pub(super) fn row(
    pull: &PullRequest,
    listed: Option<(&Item, Option<&PrStatus>)>,
    read: Option<&Read>,
) -> Row {
    let base = Row {
        number: pull.number,
        repo: safe_text(&pull.repo, MAX_TITLE),
        url: pull.url.clone(),
        title: None,
        standing: Standing::Plain(None),
        item: None,
        mergeable: false,
    };
    let title = |title: &str| Some(safe_text(title, MAX_TITLE)).filter(|title| !title.is_empty());
    if let Some((item, status)) = listed {
        let standing = standing(&item.state, status);
        return Row {
            title: title(&item.title),
            standing,
            mergeable: mergeable(standing, status),
            item: Some(item.key.canonical()),
            ..base
        };
    }
    match read {
        Some(read) => Row {
            title: title(&read.title),
            standing: read_standing(read),
            ..base
        },
        None => base,
    }
}

/// The section's pull requests in order, kept until what they come from
/// changes, so a tick does not copy, dedupe and sort them again.
#[derive(Default)]
pub(crate) struct List {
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

    /// Brings the cached list up to date with what the window holds, and
    /// rebuilds it only when what it comes from changed. This is the one
    /// place the list's key is worked out, once for each call.
    ///
    /// The key hashes in place, with no copy and no sort: the workspace in
    /// front, its branch's pull request, and for each of its chats the pane,
    /// the length of its list, and every field of its pull requests that a
    /// row reads.
    fn refresh_pull_request_list(&self) {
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
        let branch = selected
            .as_ref()
            .and_then(|(scope, workspace)| self.branch_pull_request(scope, workspace));
        let chats = || {
            selected.iter().flat_map(|(scope, workspace)| {
                self.workspace_chats(route.as_ref(), scope, workspace)
            })
        };
        let mut hasher = DefaultHasher::new();
        selected.hash(&mut hasher);
        branch.is_some().hash(&mut hasher);
        if let Some(pull) = &branch {
            hash_pull(pull, &mut hasher);
        }
        for chat in chats() {
            chat.target.pane_id.hash(&mut hasher);
            let pulls = &chat.session.transcript().pull_requests;
            pulls.len().hash(&mut hasher);
            for pull in pulls {
                hash_pull(pull, &mut hasher);
            }
        }
        let key = hasher.finish();
        let mut list = self.sidebar_pull_requests_list.borrow_mut();
        #[cfg(test)]
        {
            list.keys += 1;
        }
        if list.key == Some(key) {
            return;
        }
        // The pull request of the branch, then each chat's own list, which
        // the rail shows.
        let mut pulls: Vec<PullRequest> = branch.into_iter().collect();
        for chat in chats() {
            pulls.extend(chat.session.transcript().pull_requests.iter().cloned());
        }
        list.pulls = Rc::new(ordered(pulls));
        list.key = Some(key);
        #[cfg(test)]
        {
            list.rebuilds += 1;
        }
    }

    /// The cached list: the pull requests the chats of the workspace in
    /// front work on, once each, in order, as of the last
    /// [`Self::follow_pull_requests`]. Reads the cache as it is.
    fn pull_request_list(&self) -> Rc<Vec<PullRequest>> {
        Rc::clone(&self.sidebar_pull_requests_list.borrow().pulls)
    }

    /// Whether the section has pull requests to show for the workspace in
    /// front, even while the activity bar is off.
    pub(crate) fn sidebar_wants_pull_requests(&self) -> bool {
        !self.sidebar_pull_requests_list.borrow().pulls.is_empty()
    }

    /// Whether the section is on screen with rows showing: the native
    /// expanded sidebar, not replaced by another page, and the section not
    /// folded. What keeps the statuses it reads on the fast refresh.
    pub(crate) fn sidebar_shows_pull_requests(&self) -> bool {
        // `!self.hosted` repeats the list's own gate: a hosted window has no
        // rows, so `sidebar_wants_pull_requests` is already false for it.
        !self.hosted
            && matches!(self.sidebar_mode(), super::SidebarMode::Expanded)
            && self.activity_section().is_none()
            && self.mod_app().is_none()
            && !self.sidebar_pull_requests_folded
            && self.sidebar_wants_pull_requests()
    }

    /// What the section knows of the pull request at `url` apart from the
    /// Pull requests page: a checkout's live lookup, else its own read,
    /// else what the lookups remember.
    fn section_read(&self, url: &str) -> Option<RailPr<'_>> {
        let cache = &self.menu.pr_cache;
        if !cache.has_live(url)
            && let Some(pr) = self.sidebar_pulls.get(url)
        {
            return Some(RailPr::Read(pr));
        }
        cache.by_url(url).map(RailPr::Cached)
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
            // A title, and whether it is still open.
            if let Some(read) = self.section_read(&pull.url) {
                read.title.hash(&mut hasher);
                std::mem::discriminant(&read.state).hash(&mut hasher);
                read.is_draft.hash(&mut hasher);
                std::mem::discriminant(&read.tone()).hash(&mut hasher);
            }
        }
        for (id, view) in self.orchestrator_views() {
            (id, view.read(cx).revision()).hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Starts reading, newest first, the pull requests the section lists
    /// that neither the Pull requests page nor a lookup knows, while the
    /// section shows rows. Called once in each window tick.
    pub(crate) fn poll_sidebar_pulls(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar_shows_pull_requests() {
            return;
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
        let urls: Vec<String> = unknown.into_iter().map(|pull| pull.url.clone()).collect();
        self.read_pulls(Reader::Sidebar, urls, cx);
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
        self.refresh_pull_request_list();
        let signature = self.pull_requests_signature(cx);
        self.sidebar_view
            .update(cx, |view, cx| view.follow_pull_requests(signature, cx));
    }

    /// The section's rows, drawn at most [`MAX_ROWS`], and how many open
    /// and draft pull requests there are. A merged or closed one has no row.
    /// Reads only what the window holds.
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
                let read = self.section_read(&pull.url);
                row(pull, found, read.as_deref())
            })
            .filter(Row::open)
            .collect();
        let total = rows.len();
        rows.truncate(MAX_ROWS);
        (rows, total)
    }
}
