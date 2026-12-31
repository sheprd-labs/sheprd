//! Pull requests a chat rail names that no checkout's lookup follows, such
//! as a spawned agent's or one an agent's button acts on, read by number in
//! the background so their CI, conditions, and merge buttons know their
//! state, and the Pull requests section colors each number by it. Read
//! from a window tick for on-screen chats only: at most [`MAX_IN_FLIGHT`] at
//! once, each again every [`EVERY`] while shown, or [`SETTLED`] once merged
//! or closed. What a read finds goes to the shared pull request store, so
//! the sidebar badge and the rail always show one status; this only
//! schedules the reads. The sidebar's pull requests section reads the same
//! way, on its own slower schedule.

use crate::{
    SheprdWindow,
    chat::chats::ChatPane,
    github::{Server, ServerToken},
    nudges::Pending,
    pull_request::{MergeState, PullRequest, State},
    shared_reads::Shared,
};
use gpui::Context;
use sheprd_chat_protocol::{
    RailAction, RailComponent, RailPanel,
    github_calls::{self, Pace},
    nudge::{self, Nudge},
};
use std::{
    cell::Ref,
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

/// How often a shown pull request is read again.
const EVERY: Duration = Duration::from_secs(60);
/// The same while nudges say when it changes. Shorter than the shared store
/// lets another device's report, which carries no checks, replace a read.
const COVERED: Duration = Duration::from_secs(4 * 60);
/// How often a merged or closed one, which rarely changes again, is read.
const SETTLED: Duration = Duration::from_secs(15 * 60);
/// How soon one the shared store dropped is read again: soon enough to
/// show its details back, slow enough that windows showing more pull
/// requests than the store keeps do not take turns evicting each other's.
const DROPPED: Duration = Duration::from_secs(15);
/// How long one that could not be read waits before it is tried again.
const RETRY: Duration = Duration::from_secs(120);
/// Reads at once, across every chat and window.
const MAX_IN_FLIGHT: usize = 2;
/// Addresses whose last read is remembered; the oldest read goes first.
const MAX_KEPT: usize = 64;
/// The same for the sidebar's section, whose list one chat does not bound:
/// forgetting a merged one would read it again, over and over.
const MAX_LISTED: usize = 512;
/// Addresses one chat has read, newest pull requests first.
const MAX_PER_CHAT: usize = 16;
/// The chat's pull requests, newest first, whose CI the rail shows.
pub(crate) const CI_PULL_REQUESTS: usize = 4;

/// Windows share scheduled reads and retries only for the same account.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Key {
    pub(super) url: String,
    account: String,
}

impl Key {
    pub(crate) fn new(url: &str, account: &str) -> Self {
        Self {
            url: url.to_ascii_lowercase(),
            account: account.to_ascii_lowercase(),
        }
    }
}

/// When each was read, and how often each is read again.
pub(crate) struct RailPulls {
    read: HashMap<Key, Read>,
    in_flight: HashMap<Key, Pending>,
    /// Repositories nudges report on now.
    covered: BTreeSet<String>,
    /// The last nudge taken, as every window passes on each.
    nudged: u64,
    /// How often a pull request still open is read again.
    every: Duration,
    /// How often a merged one is; `None` never reads it again.
    merged: Option<Duration>,
    /// Addresses remembered.
    kept: usize,
}

impl Default for RailPulls {
    fn default() -> Self {
        Self {
            read: HashMap::new(),
            in_flight: HashMap::new(),
            covered: BTreeSet::new(),
            nudged: 0,
            every: EVERY,
            merged: Some(SETTLED),
            kept: MAX_KEPT,
        }
    }
}

struct Read {
    /// How the last read found the pull request, `None` when it failed.
    found: Option<State>,
    /// The commit the last read that found it saw at its head, which a nudge
    /// may name it by.
    head: String,
    at: Instant,
    /// A nudge says it changed since the last read began.
    nudged: bool,
    /// GitHub had yet to work out whether it can merge, or a commit status
    /// was to come: nudges may not report either.
    undecided: bool,
}

impl RailPulls {
    /// The sidebar section's reads: again every `every` while a pull request
    /// is open, and never once it merged, unless the shared store dropped it.
    pub(crate) fn section(every: Duration) -> Self {
        Self {
            every,
            merged: None,
            kept: MAX_LISTED,
            ..Self::default()
        }
    }

    /// Sets the repositories (`owner/name`, lowercase) nudges report on now.
    pub(crate) fn cover(&mut self, repos: &BTreeSet<String>) {
        if self.covered != *repos {
            self.covered.clone_from(repos);
        }
    }

    /// Whether `key` should be read at `now`. One a read found but the
    /// shared store no longer `answered` for, as after a sign-out or an
    /// eviction, is read again after [`DROPPED`] rather than its timer.
    fn due(&self, key: &Key, answered: bool, now: Instant) -> bool {
        self.due_at(key, answered, Pace::default(), now)
    }

    /// [`Self::due`] at the pace the allowance of the account that reads
    /// `key` lets its timer go.
    fn due_at(&self, key: &Key, answered: bool, pace: Pace, now: Instant) -> bool {
        if self.in_flight.contains_key(key)
            || self.in_flight.len() >= MAX_IN_FLIGHT
            || pace.refused.is_some()
        {
            return false;
        }
        self.read.get(key).is_none_or(|read| {
            let wait = match read.found {
                Some(_) if !answered => DROPPED,
                Some(State::Merged) if self.merged.is_none() => return false,
                None => RETRY,
                Some(_) if read.nudged => nudge::FLOOR,
                Some(State::Merged) => self.merged.unwrap_or(SETTLED).mul_f32(pace.stretch),
                Some(State::Closed) => SETTLED.mul_f32(pace.stretch),
                Some(State::Open | State::Unknown) => {
                    let covered = !read.undecided && nudge::covers_pull(&self.covered, &key.url);
                    let wait = self.every.mul_f32(pace.stretch);
                    // A reader slower than nudges make the rail's keeps to
                    // its own timer.
                    match self.every < COVERED {
                        true if covered => COVERED,
                        true => wait.min(COVERED),
                        false => wait,
                    }
                }
            };
            now.saturating_duration_since(read.at) >= wait
        })
    }

    fn start(&mut self, key: &Key) {
        if let Some(read) = self.read.get_mut(key) {
            read.nudged = false;
        }
        self.in_flight.insert(key.clone(), Pending::default());
    }

    /// Reads the pull request nudge number `seq` is about again soon.
    pub(crate) fn nudge(&mut self, seq: u64, nudge: &Nudge) {
        if seq <= self.nudged {
            return;
        }
        self.nudged = seq;
        for (key, read) in &mut self.read {
            read.nudged |= nudge.about_pull(&key.url, &read.head);
        }
        // The first read has no cached head, and a refresh may return a new one.
        if !matches!(nudge.target(), nudge::Target::Branch(_)) {
            for pending in self.in_flight.values_mut() {
                pending.remember(nudge);
            }
        }
    }

    /// Notes that a read of `key` ended and what it `found`, which the
    /// caller keeps in the shared store. A failed read leaves what an
    /// earlier one found there, so it does not blink out.
    fn finish(&mut self, key: Key, found: Option<&PullRequest>, now: Instant) {
        let head = found.map(|pr| pr.head_ref_oid.clone());
        let undecided = found
            .is_some_and(|pr| pr.merge_state_status == MergeState::Unknown || pr.awaits_status());
        let found = found.map(|pr| pr.state);
        let nudged = self.in_flight.remove(&key).is_some_and(|pending| {
            pending.any(|event| event.about_pull(&key.url, head.as_deref().unwrap_or_default()))
        });
        if !self.read.contains_key(&key)
            && self.read.len() >= self.kept
            && let Some(oldest) = self
                .read
                .iter()
                .min_by_key(|(_, read)| read.at)
                .map(|(key, _)| key.clone())
        {
            self.read.remove(&oldest);
        }
        let read = self.read.entry(key).or_insert_with(|| Read {
            found,
            head: String::new(),
            at: now,
            nudged: false,
            undecided,
        });
        read.nudged |= nudged;
        read.at = now;
        // A failed read waits to retry, so a dropped answer it cannot
        // restore is not asked for on every tick.
        read.found = found;
        read.undecided = undecided;
        if let Some(head) = head {
            read.head = head;
        }
    }
}

/// Whose reads a read of a pull request is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reader {
    /// The chat rails'.
    Rail,
    /// The sidebar's pull requests section's.
    Sidebar,
}

/// The owner, repository, and number `url` names, when it is a GitHub pull
/// request.
pub(crate) fn parts(url: &str) -> Option<(String, String, u64)> {
    let pull = sheprd_chat_protocol::PullRequest::parse(url)?;
    let (owner, repo) = pull.repo.split_once('/')?;
    Some((owner.to_owned(), repo.to_owned(), pull.number))
}

/// Reads the pull request at `url` with `token`. Blocking.
pub(crate) fn read(url: &str, token: &ServerToken) -> crate::Result<Option<PullRequest>> {
    let (owner, repo, number) = parts(url).ok_or(sheprd_github::Error::Status(404))?;
    Ok(sheprd_github::pull_request::by_number(
        &owner,
        &repo,
        number,
        token,
        || false,
        &mut None,
    )?)
}

/// The pull requests a panel's buttons act on or wait for.
fn panel_urls(panel: &RailPanel) -> impl Iterator<Item = &str> {
    panel.body.iter().flat_map(|component| {
        let buttons = match component {
            RailComponent::Actions { buttons } => buttons.as_slice(),
            _ => &[],
        };
        buttons.iter().flat_map(|button| {
            let merge = match &button.action {
                RailAction::MergePullRequest { url } => Some(url.as_str()),
                _ => None,
            };
            merge
                .into_iter()
                .chain(button.when.iter().map(|when| when.url()))
        })
    })
}

/// The pull requests `chat`'s rail shows state for: its newest ones, whose
/// CI shows, those its agents' buttons name, then older listed ones, whose
/// numbers the Pull requests section colors.
pub(crate) fn chat_urls(chat: &ChatPane) -> Vec<String> {
    let transcript = chat.session.transcript();
    let mut urls: Vec<String> = Vec::new();
    let listed = || {
        transcript
            .pull_requests
            .iter()
            .rev()
            .map(|pull| pull.url.as_str())
    };
    let named = transcript
        .rail_panels
        .iter()
        .chain(
            transcript
                .worktree_rail_panels
                .iter()
                .map(|shared| &shared.panel),
        )
        .flat_map(panel_urls);
    let older = listed().skip(CI_PULL_REQUESTS);
    for url in listed().take(CI_PULL_REQUESTS).chain(named).chain(older) {
        if urls.len() == MAX_PER_CHAT {
            break;
        }
        if !urls.iter().any(|known| known.eq_ignore_ascii_case(url)) {
            urls.push(url.to_owned());
        }
    }
    urls
}

impl SheprdWindow {
    /// The pull request at `url` as the rail shows it: the shared store's
    /// one answer, which the sidebar's badge for the same pull request
    /// gives too.
    pub(crate) fn rail_pull_request(&self, url: &str) -> Option<Ref<'_, PullRequest>> {
        self.menu.pr_cache.by_url(url)
    }

    /// Ends the rail's read of `key`, keeping what it found in the shared
    /// store.
    pub(super) fn finish_rail_read(&mut self, key: Key, found: Option<PullRequest>) {
        self.finish_read(Reader::Rail, key, found);
    }

    /// [`Self::finish_rail_read`] for a read of `reader`'s.
    pub(crate) fn finish_read(&mut self, reader: Reader, key: Key, found: Option<PullRequest>) {
        let now = Instant::now();
        self.reader(reader)
            .borrow_mut()
            .finish(key, found.as_ref(), now);
        if let Some(pr) = found {
            self.menu.pr_cache.record_read(pr, now);
        }
    }

    /// Starts reading the pull requests `pane_id`'s rail shows state for
    /// that no checkout's lookup holds and that are due.
    pub(crate) fn poll_chat_rail_pulls(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.pane(pane_id).filter(|chat| chat.rail) else {
            return;
        };
        let urls = chat_urls(chat);
        self.read_pulls(Reader::Rail, urls, cx);
    }

    fn reader(&self, reader: Reader) -> &Shared<RailPulls> {
        match reader {
            Reader::Rail => &self.rail_pulls,
            Reader::Sidebar => &self.sidebar_pulls,
        }
    }

    /// Starts reading those of `urls` that no checkout's lookup holds and
    /// that `reader` has due, in order, as many as it reads at once.
    pub(crate) fn read_pulls(
        &mut self,
        reader: Reader,
        urls: impl IntoIterator<Item = String>,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let reads = self.reader(reader).clone();
        // Built once, and only when something may be read.
        let mut tokens = None;
        for url in urls {
            if self.menu.pr_cache.has_live(&url) {
                continue;
            }
            let Some((owner, ..)) = parts(&url) else {
                continue;
            };
            let tokens = tokens.get_or_insert_with(|| self.pr_tokens());
            let Some((token, account)) = tokens
                .as_ref()
                .and_then(|tokens| tokens.reader(&Server::GitHub, &owner))
            else {
                continue;
            };
            let key = Key::new(&url, account);
            let answered = self.menu.pr_cache.by_url(&url).is_some();
            if !reads.borrow().due(&key, answered, now) {
                continue;
            }
            let pace = github_calls::glance(Some(account));
            if !reads.borrow().due_at(&key, answered, pace, now) {
                continue;
            }
            let token = token.clone();
            reads.borrow_mut().start(&key);
            let reads = reads.clone();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { read(&url, &token) })
                    .await;
                let found = result
                    .map_err(|error| tracing::debug!(%error, "Cannot read a pull request"))
                    .ok()
                    .flatten();
                if this.upgrade().is_none() {
                    // Its window closed: another may read it.
                    reads
                        .borrow_mut()
                        .finish(key, found.as_ref(), Instant::now());
                    return;
                }
                let _ = this.update(cx, |this, cx| {
                    this.finish_read(reader, key, found);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}
