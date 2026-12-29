//! One pull request as a row of a list. The sidebar's pull requests section
//! and a chat's right pane prepare it, name it and mark its checks here, so
//! both say the same. `render` draws the parts they share.

mod render;
#[cfg(test)]
mod tests;

pub(crate) use render::{slot_color, text, tooltip};

use super::{Outcome, PullRequest as Read, State, Tone};
use crate::{
    SheprdWindow,
    notifications::safe_text,
    orchestrator::{CheckState, Item, PrStatus, Review, ReviewerState},
};
use gpui::App;
use sheprd_chat_protocol::PullRequest;
use std::collections::HashSet;

/// Characters kept of a title: display text.
const MAX_TITLE: usize = 200;

/// Where a pull request stands, as its one status icon shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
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
    pub(crate) standing: Standing,
    /// `None` when its checks are not known, or it has none.
    pub(crate) checks: Option<Checks>,
    /// The Pull requests page's key for it, when that page lists it.
    pub(crate) item: Option<String>,
}

impl Row {
    /// Whether it leads the list: not merged or closed, as far as anything
    /// knows.
    pub(crate) fn open(&self) -> bool {
        !matches!(self.standing, Standing::Merged | Standing::Closed)
    }

    /// The repository without its owner, and the number: `acme-api #142`.
    pub(crate) fn reference(&self) -> String {
        let name = self.repo.rsplit('/').next().unwrap_or(&self.repo);
        format!("{name} #{}", self.number)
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

pub(crate) fn read_checks(read: &Read) -> Option<Checks> {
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
fn row(pull: &PullRequest, listed: Option<(&Item, Option<&PrStatus>)>, read: Option<&Read>) -> Row {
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

impl SheprdWindow {
    /// A row for each of `pulls`, in their order. Reads only what the window
    /// holds.
    pub(crate) fn rows_of_pull_requests<'a>(
        &self,
        pulls: impl Iterator<Item = &'a PullRequest> + Clone,
        cx: &App,
    ) -> Vec<Row> {
        let wanted: HashSet<String> = pulls
            .clone()
            .map(|pull| pull.url.to_ascii_lowercase())
            .collect();
        let view = self.section_view();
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
