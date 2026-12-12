//! Where each open pull request stands on GitHub: its review decision, who
//! is asked to review it, its checks, and whether it can merge, read with one
//! GraphQL query per page after each sync. The last answer is kept in the
//! database beside the items, so a restart shows it until the first sync
//! reads it again.

use super::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sheprd_github::pull_request::{MergeState, ReviewDecision, Standing, Tone};
use std::{collections::HashMap, time::Duration};

const QUERY: &str = r#"query($owner: String!, $repo: String!, $after: String) {
  repository(owner: $owner, name: $repo) {
    pullRequests(first: 50, after: $after, states: OPEN, orderBy: {field: UPDATED_AT, direction: DESC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number
        reviewDecision
        mergeStateStatus
        reviewRequests(first: 20) {
          nodes { requestedReviewer { __typename ... on User { login } ... on Team { slug } } }
        }
        reviews: latestOpinionatedReviews(first: 20) {
          nodes { id state author { login } }
        }
        reviewTeams: latestOpinionatedReviews(first: 10) {
          nodes { id onBehalfOf(first: 10) { nodes { slug } } }
        }
        commits(last: 1) {
          nodes { commit { statusCheckRollup { contexts(first: 50) {
            nodes {
              __typename
              ... on CheckRun { name status conclusion }
              ... on StatusContext { context state }
            }
          } } } }
        }
      }
    }
  }
}"#;

/// Aliases of [`QUERY`] whose errors do not fail the read. The teams of a
/// review sit in their own alias because GitHub may refuse them (an App
/// token without the organization's Members permission), and a refused
/// field nulls its whole review node.
/// Each requested team slot costs rate-limit points for every pull request on
/// the page, so the team list is shorter (10) than the review list (20).
pub(crate) const OPTIONAL: &[&str] = &["reviewTeams"];

/// Pages of fifty read per sync: the most recently updated two hundred open
/// pull requests carry a status, older ones show none.
const PAGES: usize = 4;
/// Checks kept per pull request, and reviewers asked.
const MAX_CHECKS: usize = 50;
const MAX_REVIEWERS: usize = 20;
/// Characters kept of a check's or reviewer's name: display text.
const MAX_NAME: usize = 100;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where one reviewer or team stands on a pull request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewerState {
    Approved,
    ChangesRequested,
    /// A review is asked for and not given yet.
    Pending,
}

/// One reviewer or team, as a login or `team/slug`, and where it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewerStatus {
    pub name: String,
    pub state: ReviewerState,
}

/// A forge's verdict on a pull request's reviews. GitHub gives the first
/// three; Azure DevOps's reviewer votes also give the others, which are
/// only ever held in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Review {
    Approved,
    ChangesRequested,
    Required,
    ApprovedWithSuggestions,
    WaitingForAuthor,
    Rejected,
}

impl From<Review> for ReviewDecision {
    fn from(review: Review) -> Self {
        match review {
            Review::Approved | Review::ApprovedWithSuggestions => Self::Approved,
            Review::ChangesRequested | Review::Rejected | Review::WaitingForAuthor => {
                Self::ChangesRequested
            }
            Review::Required => Self::ReviewRequired,
        }
    }
}

/// Where one check stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CheckState {
    Failed,
    Pending,
    Passed,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
}

/// One open pull request's review and checks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrStatus {
    pub review: Option<Review>,
    /// Logins of the users asked to review, and `team/slug` for teams.
    pub requested: Vec<String>,
    /// Who gave the latest approving or changes-requesting review, in the
    /// order GitHub gave them, where changes requested wins over approved
    /// for one name: a team name as `team/slug` when the review
    /// came on its behalf, else the login. Never pending. Statuses kept
    /// before this was read have none; Azure DevOps leaves it empty.
    #[serde(default)]
    pub reviewed: Vec<ReviewerStatus>,
    pub checks: Vec<Check>,
    /// Whether GitHub would merge it. Statuses kept before this was read
    /// have none, and read as unknown until the first sync.
    #[serde(default)]
    pub merge: MergeState,
}

impl PrStatus {
    /// The tone an open, non-draft pull request's badge takes: the same
    /// rule as [`sheprd_github::pull_request::PullRequest::tone`].
    pub fn tone(&self) -> Tone {
        let has = |state| self.checks.iter().any(|check| check.state == state);
        Standing {
            merge: self.merge,
            review: self.review.map_or(ReviewDecision::None, Into::into),
            failed: has(CheckState::Failed),
            running: has(CheckState::Pending),
        }
        .tone()
    }

    /// Checks that finished without a problem, as GitHub counts them: a
    /// skipped one holds nothing back.
    pub fn checks_ok(&self) -> usize {
        self.checks
            .iter()
            .filter(|check| matches!(check.state, CheckState::Passed | CheckState::Skipped))
            .count()
    }

    /// What the checks add up to: any failure, else anything still running,
    /// else passed. None when nothing but skipped checks reported.
    pub fn checks_state(&self) -> Option<CheckState> {
        [CheckState::Failed, CheckState::Pending, CheckState::Passed]
            .into_iter()
            .find(|wanted| self.checks.iter().any(|check| check.state == *wanted))
    }

    /// Every reviewer and team once: those who reviewed first, in GitHub's
    /// order, then those still asked. One asked again shows as pending only.
    pub fn reviewers(&self) -> Vec<ReviewerStatus> {
        let same = |left: &str, right: &str| left.eq_ignore_ascii_case(right);
        let mut all: Vec<ReviewerStatus> = Vec::new();
        for reviewer in &self.reviewed {
            let asked = self.requested.iter().any(|name| same(name, &reviewer.name));
            if !asked && !all.iter().any(|seen| same(&seen.name, &reviewer.name)) {
                all.push(reviewer.clone());
            }
        }
        for name in &self.requested {
            if !all.iter().any(|seen| same(&seen.name, name)) {
                all.push(ReviewerStatus {
                    name: name.clone(),
                    state: ReviewerState::Pending,
                });
            }
        }
        all
    }

    /// Whether `login` is asked to review it.
    pub fn requests(&self, login: &str) -> bool {
        self.requested
            .iter()
            .any(|asked| asked.eq_ignore_ascii_case(login))
    }
}

/// Every open pull request's status in `owner/repo`, by number.
pub fn fetch(
    repository: &str,
    mut fetch: impl FnMut(&str, Value) -> Result<Value>,
) -> Result<HashMap<u64, PrStatus>> {
    let (owner, repo) = repository
        .split_once('/')
        .ok_or_else(|| Error::RemoteUrl(repository.to_owned()))?;
    let mut statuses = HashMap::new();
    let mut after: Option<String> = None;
    for _ in 0..PAGES {
        let response = fetch(
            QUERY,
            json!({ "owner": owner, "repo": repo, "after": after }),
        )?;
        let page = parse(response)?;
        statuses.extend(page.statuses);
        match page.next {
            Some(cursor) => after = Some(cursor),
            None => break,
        }
    }
    Ok(statuses)
}

/// The GraphQL timeout a status read allows.
pub fn timeout() -> Duration {
    TIMEOUT
}

pub struct Page {
    pub statuses: HashMap<u64, PrStatus>,
    /// The cursor of the next page, when there is one.
    pub next: Option<String>,
}

pub fn parse(response: Value) -> Result<Page> {
    let value = response
        .get("data")
        .and_then(|data| data.get("repository"))
        .and_then(|repository| repository.get("pullRequests"))
        .cloned()
        .ok_or(Error::Output {
            operation: "Reading pull request checks",
        })?;
    let connection: Connection =
        serde_json::from_value(value).map_err(|source| Error::OutputJson {
            operation: "Reading pull request checks",
            source,
        })?;
    let statuses = connection
        .nodes
        .into_iter()
        .map(|node| (node.number, node.into_status()))
        .collect();
    let next = connection
        .page_info
        .has_next_page
        .then_some(connection.page_info.end_cursor)
        .flatten();
    Ok(Page { statuses, next })
}

fn name(text: &str) -> String {
    sheprd_client::text::safe_text(text, MAX_NAME)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    page_info: PageInfo,
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    number: u64,
    review_decision: Option<String>,
    #[serde(default)]
    merge_state_status: MergeState,
    review_requests: Option<Nodes<Request>>,
    reviews: Option<Nodes<Opinion>>,
    review_teams: Option<Nodes<Opinion>>,
    commits: Option<Nodes<CommitNode>>,
}

#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<Option<T>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    requested_reviewer: Option<Reviewer>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opinion {
    id: Option<String>,
    state: Option<String>,
    author: Option<Author>,
    on_behalf_of: Option<Nodes<TeamSlug>>,
}

#[derive(Deserialize)]
struct Author {
    login: String,
}

#[derive(Deserialize)]
struct TeamSlug {
    slug: String,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum Reviewer {
    User {
        login: String,
    },
    Team {
        slug: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct CommitNode {
    commit: Commit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    contexts: Nodes<Entry>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum Entry {
    CheckRun {
        name: String,
        status: Option<String>,
        conclusion: Option<String>,
    },
    StatusContext {
        context: String,
        state: Option<String>,
    },
    #[serde(other)]
    Other,
}

impl Node {
    fn into_status(self) -> PrStatus {
        let review = match self.review_decision.as_deref() {
            Some("APPROVED") => Some(Review::Approved),
            Some("CHANGES_REQUESTED") => Some(Review::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(Review::Required),
            _ => None,
        };
        let requested = self
            .review_requests
            .map(|requests| requests.nodes)
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .filter_map(|request| match request.requested_reviewer? {
                Reviewer::User { login } => Some(name(&login)),
                Reviewer::Team { slug } => Some(format!("team/{}", name(&slug))),
                Reviewer::Other => None,
            })
            .take(MAX_REVIEWERS)
            .collect();
        let reviewed = reviewed(self.reviews, self.review_teams);
        let checks = self
            .commits
            .map(|commits| commits.nodes)
            .unwrap_or_default()
            .into_iter()
            .flatten()
            .filter_map(|node| node.commit.status_check_rollup)
            .flat_map(|rollup| rollup.contexts.nodes)
            .flatten()
            .filter_map(|context| match context {
                Entry::CheckRun {
                    name: check,
                    status,
                    conclusion,
                } => Some(Check {
                    name: name(&check),
                    state: check_run(status.as_deref(), conclusion.as_deref()),
                }),
                Entry::StatusContext { context, state } => Some(Check {
                    name: name(&context),
                    state: status_context(state.as_deref()),
                }),
                Entry::Other => None,
            })
            .take(MAX_CHECKS)
            .collect();
        PrStatus {
            review,
            requested,
            reviewed,
            checks,
            merge: self.merge_state_status,
        }
    }
}

/// The latest approvals and change requests, one entry per reviewer or
/// team, from the reviews and their teams (joined by id, and missing when
/// GitHub refused them). A review given for teams counts for them, not for
/// the person, even when its author is gone. For one name, changes
/// requested wins over approved.
fn reviewed(reviews: Option<Nodes<Opinion>>, teams: Option<Nodes<Opinion>>) -> Vec<ReviewerStatus> {
    let teams: Vec<Opinion> = teams
        .map(|teams| teams.nodes)
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .collect();
    let mut all: Vec<ReviewerStatus> = Vec::new();
    for opinion in reviews
        .map(|reviews| reviews.nodes)
        .unwrap_or_default()
        .into_iter()
        .flatten()
    {
        let state = match opinion.state.as_deref() {
            Some("APPROVED") => ReviewerState::Approved,
            Some("CHANGES_REQUESTED") => ReviewerState::ChangesRequested,
            _ => continue,
        };
        let slugs: Vec<String> = teams
            .iter()
            .filter(|team| opinion.id.is_some() && team.id == opinion.id)
            .filter_map(|team| team.on_behalf_of.as_ref())
            .flat_map(|teams| teams.nodes.iter().flatten())
            .map(|team| format!("team/{}", name(&team.slug)))
            .collect();
        let names = if !slugs.is_empty() {
            slugs
        } else if let Some(author) = opinion.author {
            vec![name(&author.login)]
        } else {
            continue;
        };
        for name in names {
            match all
                .iter_mut()
                .find(|seen| seen.name.eq_ignore_ascii_case(&name))
            {
                Some(seen) => {
                    if state == ReviewerState::ChangesRequested {
                        seen.state = state;
                    }
                }
                None => all.push(ReviewerStatus { name, state }),
            }
        }
    }
    all.truncate(MAX_REVIEWERS);
    all
}

fn check_run(status: Option<&str>, conclusion: Option<&str>) -> CheckState {
    if status != Some("COMPLETED") {
        return CheckState::Pending;
    }
    match conclusion {
        Some("SUCCESS") => CheckState::Passed,
        Some("NEUTRAL" | "SKIPPED") => CheckState::Skipped,
        _ => CheckState::Failed,
    }
}

fn status_context(state: Option<&str>) -> CheckState {
    match state {
        Some("SUCCESS") => CheckState::Passed,
        Some("PENDING" | "EXPECTED") | None => CheckState::Pending,
        _ => CheckState::Failed,
    }
}

#[cfg(test)]
mod tests;
