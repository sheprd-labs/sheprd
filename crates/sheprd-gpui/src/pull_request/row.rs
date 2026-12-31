//! One pull request as a row of a chat's list: what it says, and in `render`
//! its text and its check mark. `list` puts the rows together.

mod render;
#[cfg(test)]
mod tests;

pub(super) use render::{text, tooltip};

use super::{Outcome, PullRequest as Read, State, Tone};
use crate::{
    SheprdWindow,
    notifications::safe_text,
    orchestrator::{CheckState, Item, PrStatus},
};
use chrono::DateTime;
use gpui::App;
use sheprd_chat_protocol::PullRequest;
use std::collections::HashSet;

/// Characters kept of a title: display text.
const MAX_TITLE: usize = 200;

/// A lifecycle a screen reader says; an open one says none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lifecycle {
    Closed,
    Draft,
    Merged,
}

/// What the checks of a pull request add up to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Checks {
    pub(crate) state: CheckState,
    pub(crate) failed: usize,
    pub(crate) total: usize,
}

/// One pull request, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) number: u64,
    /// The owner and the repository.
    pub(crate) repo: String,
    pub(crate) url: String,
    /// What a page, a lookup or a read knows as its title; the row has no
    /// title text without one.
    pub(crate) title: Option<String>,
    pub(crate) lifecycle: Option<Lifecycle>,
    /// What its icon, name and number are colored by; `None` while nothing
    /// knows how it stands.
    pub(crate) tone: Option<Tone>,
    /// `None` when its checks are not known, or it has none.
    pub(crate) checks: Option<Checks>,
    /// The Pull requests page's key for it, when that page lists it.
    pub(crate) item: Option<String>,
}

impl Row {
    /// The repository without its owner: `acme-api`.
    pub(crate) fn name(&self) -> &str {
        self.repo.rsplit('/').next().unwrap_or(&self.repo)
    }

    /// The number as it follows the name, with the space between them.
    pub(crate) fn numbered(&self) -> String {
        format!(" #{}", self.number)
    }

    /// The whole name, which tells two repositories of one name apart, and
    /// the title: `acme/acme-api #142: Add rate limits`.
    pub(crate) fn full(&self) -> String {
        let (repo, number) = (&self.repo, self.number);
        match &self.title {
            Some(title) => format!("{repo} #{number}: {title}"),
            None => format!("{repo} #{number}"),
        }
    }
}

/// The lifecycle a listed item's state word names.
fn listed_lifecycle(state: &str) -> Option<Lifecycle> {
    match state.to_ascii_lowercase().as_str() {
        "merged" => Some(Lifecycle::Merged),
        "closed" => Some(Lifecycle::Closed),
        "draft" => Some(Lifecycle::Draft),
        _ => None,
    }
}

fn read_lifecycle(read: &Read) -> Option<Lifecycle> {
    match read.state {
        State::Merged => Some(Lifecycle::Merged),
        State::Closed => Some(Lifecycle::Closed),
        State::Open if read.is_draft => Some(Lifecycle::Draft),
        State::Open | State::Unknown => None,
    }
}

/// Whether `read` is of a later change of the pull request than `item`, by
/// the time GitHub gives each. Not when either has none, as a read another
/// device reported has not.
fn newer(read: &Read, item: &Item) -> bool {
    let read = DateTime::parse_from_rfc3339(&read.updated_at).ok();
    read.zip(item.updated_at)
        .is_some_and(|(read, item)| read > item)
}

/// Where a pull request stands in its life, for its color and its spoken
/// label alike. A merge that the page or the read saw is final. Of anything
/// else the later record tells, as one closed can be opened again; the page
/// does when neither is later.
fn lifecycle(listed: Option<&Item>, read: Option<&Read>) -> Option<Lifecycle> {
    let page = listed.and_then(|item| listed_lifecycle(&item.state));
    let read = read.filter(|read| read.state != State::Unknown);
    let found = read.and_then(read_lifecycle);
    if [page, found].contains(&Some(Lifecycle::Merged)) {
        return Some(Lifecycle::Merged);
    }
    match (listed, read) {
        (Some(item), Some(read)) if newer(read, item) => found,
        (Some(_), _) => page,
        (None, _) => found,
    }
}

/// The color of one in `lifecycle`: an ended one's own, else how the read,
/// or before one the page's status, says it stands. A read from while it was
/// closed does not say how an open one stands.
fn tone(
    lifecycle: Option<Lifecycle>,
    status: Option<&PrStatus>,
    read: Option<&Read>,
) -> Option<Tone> {
    match lifecycle {
        Some(Lifecycle::Merged) => Some(Tone::Merged),
        Some(Lifecycle::Closed) => Some(Tone::Attention),
        Some(Lifecycle::Draft) | None => read
            .filter(|read| !matches!(read.state, State::Closed | State::Merged))
            .map(Read::tone)
            .or_else(|| status.map(PrStatus::tone)),
    }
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
/// one the account cannot read, it has no title and no color.
fn row(pull: &PullRequest, listed: Option<(&Item, Option<&PrStatus>)>, read: Option<&Read>) -> Row {
    let status = listed.and_then(|(_, status)| status);
    let title = match (listed, read) {
        (Some((item, _)), _) => item.title.as_str(),
        (None, Some(read)) => read.title.as_str(),
        (None, None) => "",
    };
    let lifecycle = lifecycle(listed.map(|(item, _)| item), read);
    Row {
        number: pull.number,
        repo: safe_text(&pull.repo, MAX_TITLE),
        url: pull.url.clone(),
        title: Some(safe_text(title, MAX_TITLE)).filter(|title| !title.is_empty()),
        lifecycle,
        tone: tone(lifecycle, status, read),
        checks: checks(status, read),
        item: listed.map(|(item, _)| item.key.canonical()),
    }
}

impl SheprdWindow {
    /// A row for each of `pulls`, in their order. Reads only what the window
    /// holds, and after a sign-out nothing GitHub said before it: a chat
    /// still names its pull requests then, so each keeps a plain row.
    pub(super) fn rows_of_pull_requests<'a>(
        &self,
        pulls: impl Iterator<Item = &'a PullRequest> + Clone,
        cx: &App,
    ) -> Vec<Row> {
        if self.github_signed_out() {
            return pulls.map(|pull| row(pull, None, None)).collect();
        }
        let wanted: HashSet<String> = pulls
            .clone()
            .map(|pull| pull.url.to_ascii_lowercase())
            .collect();
        let view = self.section_view().filter(|_| !wanted.is_empty());
        let view = view.as_ref().map(|view| view.read(cx));
        let listed = view.map(|view| view.pull_requests_in(&wanted));
        pulls
            .map(|pull| {
                let found = listed
                    .as_ref()
                    .and_then(|listed| listed.get(&pull.url.to_ascii_lowercase()))
                    .copied();
                let read = self.rail_pull_request(&pull.url);
                row(pull, found, read.as_deref())
            })
            .collect()
    }
}
