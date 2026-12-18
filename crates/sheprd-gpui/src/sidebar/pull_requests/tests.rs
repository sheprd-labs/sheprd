//! Which pull requests the section lists, in which order, and what a row
//! says of each.

#![allow(clippy::unwrap_used)]

use super::*;
use crate::orchestrator::{ItemKey, Provider, ReviewerStatus, SourceKey};

fn pull(repo: &str, number: u64) -> PullRequest {
    PullRequest::new(repo, number, Vec::new()).unwrap()
}

fn item(state: &str, title: &str) -> Item {
    Item {
        key: ItemKey {
            source: SourceKey {
                provider: Provider::Github,
                host: "github.com".into(),
                repository: "acme/app".into(),
            },
            native_id: "pr/102".into(),
        },
        identifier: "#102".into(),
        title: title.into(),
        description: None,
        acceptance: None,
        state: state.into(),
        url: Some("https://github.com/acme/app/pull/102".into()),
        author: None,
        assignee: None,
        labels: Vec::new(),
        parent_id: None,
        blocked_by: Vec::new(),
        priority: None,
        created_at: None,
        updated_at: None,
        pull_request: None,
        activity: None,
    }
}

fn asked(name: &str, state: ReviewerState) -> ReviewerStatus {
    ReviewerStatus {
        name: name.into(),
        state,
    }
}

#[test]
fn pull_requests_sort_by_number_and_show_once() {
    let all = ordered([
        pull("acme/app", 103),
        pull("acme/app", 101),
        pull("ACME/app", 103),
        pull("acme/app", 102),
    ]);
    let numbers: Vec<u64> = all.iter().map(|pull| pull.number).collect();
    assert_eq!(numbers, [101, 102, 103]);
}

#[test]
fn two_repositories_sort_by_repository_name_first() {
    let all = ordered([
        pull("zeta/app", 1),
        pull("acme/lib", 9),
        pull("acme/lib", 2),
    ]);
    let seen: Vec<(String, u64)> = all
        .into_iter()
        .map(|pull| (pull.repo, pull.number))
        .collect();
    assert_eq!(
        seen,
        [
            ("acme/lib".to_owned(), 2),
            ("acme/lib".to_owned(), 9),
            ("zeta/app".to_owned(), 1)
        ]
    );
}

#[test]
fn a_pull_request_nothing_knows_shows_its_number_and_repository_only() {
    let row = row(&pull("acme/app", 7), None, None);
    assert_eq!(row.title, None);
    assert_eq!(row.standing, Standing::Plain(None));
    assert!(row.item.is_none());
    assert_eq!(row.repo, "acme/app");
    assert!(row.open(), "listed until a read says it is over");
}

#[test]
fn a_read_gives_the_title_and_the_lifecycle() {
    let mut read = crate::pull_request::fixture().unwrap();
    read.title = "Paging".into();
    let open = row(&pull("acme/app", 7), None, Some(&read));
    assert_eq!(open.title.as_deref(), Some("Paging"));
    assert_eq!(open.standing, Standing::Plain(Some(read.tone())));
    assert!(open.open());
    read.is_draft = true;
    let draft = row(&pull("acme/app", 7), None, Some(&read));
    assert_eq!(draft.standing, Standing::Draft);
    assert!(draft.open());
    for (state, want) in [
        (State::Merged, Standing::Merged),
        (State::Closed, Standing::Closed),
    ] {
        read.state = state;
        let over = row(&pull("acme/app", 7), None, Some(&read));
        assert_eq!(over.standing, want);
        assert!(!over.open(), "{want:?} has no row");
    }
}

#[test]
fn the_pull_requests_page_wins_over_a_read() {
    let mut read = crate::pull_request::fixture().unwrap();
    read.state = State::Merged;
    let item = item("open", "Paging");
    let row = row(&pull("acme/app", 102), Some((&item, None)), Some(&read));
    assert_eq!(row.title.as_deref(), Some("Paging"));
    assert_eq!(row.standing, Standing::Plain(None));
    assert!(row.item.is_some() && row.open());
}

#[test]
fn a_changes_request_shows_as_the_status() {
    let status: PrStatus = serde_json::from_value(serde_json::json!({
        "review": "ChangesRequested",
        "requested": ["team/ui"],
        "reviewed": [
            {"name": "iam", "state": "Approved"},
            {"name": "sam", "state": "ChangesRequested"},
        ],
        "checks": [
            {"name": "build", "state": "Passed"},
            {"name": "test", "state": "Failed"},
        ],
    }))
    .unwrap();
    let item = item("open", "Paging");
    let row = row(&pull("acme/app", 102), Some((&item, Some(&status))), None);
    assert_eq!(row.title.as_deref(), Some("Paging"));
    assert_eq!(row.standing, Standing::ChangesRequested);
    assert!(row.item.is_some());
}

#[test]
fn the_lifecycle_beats_the_review() {
    let approved = PrStatus {
        review: Some(Review::Approved),
        ..PrStatus::default()
    };
    for (state, want) in [
        ("merged", Standing::Merged),
        ("closed", Standing::Closed),
        ("draft", Standing::Draft),
        ("open", Standing::Approved),
    ] {
        assert_eq!(standing(state, Some(&approved)), want, "{state}");
    }
    assert_eq!(standing("open", None), Standing::Plain(None));
    assert_eq!(standing("merged", None), Standing::Merged);
}

#[test]
fn with_no_verdict_the_reviewers_decide() {
    let with = |reviewed: Vec<ReviewerStatus>, requested: Vec<String>| PrStatus {
        reviewed,
        requested,
        ..PrStatus::default()
    };
    let approved = with(vec![asked("a", ReviewerState::Approved)], Vec::new());
    assert_eq!(standing("open", Some(&approved)), Standing::Approved);
    let waiting = with(vec![asked("a", ReviewerState::Approved)], vec!["b".into()]);
    assert_eq!(standing("open", Some(&waiting)), Standing::Pending);
    let changes = with(
        vec![asked("a", ReviewerState::ChangesRequested)],
        Vec::new(),
    );
    assert_eq!(standing("open", Some(&changes)), Standing::ChangesRequested);
    assert_eq!(
        standing("open", Some(&PrStatus::default())),
        Standing::Pending
    );
}

#[test]
fn titles_are_cut_and_cleaned() {
    let long = "x".repeat(1000);
    let item = item("open", &format!("a\u{1b}[31mb{long}"));
    let row = row(&pull("acme/app", 102), Some((&item, None)), None);
    let title = row.title.unwrap();
    assert!(title.chars().count() <= MAX_TITLE + 1);
    assert!(!title.contains('\u{1b}'));
}
#[test]
fn only_an_approved_pull_request_github_would_merge_offers_the_button() {
    let status = |review, merge| PrStatus {
        review: Some(review),
        merge,
        ..PrStatus::default()
    };
    let offers = |state: &str, status: Option<&PrStatus>| {
        let item = item(state, "Paging");
        row(&pull("acme/app", 102), Some((&item, status)), None).mergeable
    };
    let ready = status(Review::Approved, MergeState::Clean);
    assert!(offers("open", Some(&ready)));
    // Approved, but GitHub holds it back: checks need attention, conflicts,
    // a rule blocks it, or GitHub has not said yet.
    for merge in [
        MergeState::Unstable,
        MergeState::Dirty,
        MergeState::Blocked,
        MergeState::Behind,
        MergeState::Unknown,
    ] {
        assert!(
            !offers("open", Some(&status(Review::Approved, merge))),
            "{merge:?}"
        );
    }
    // GitHub would merge it, but nobody approved it, or changes are asked.
    assert!(!offers(
        "open",
        Some(&status(Review::Required, MergeState::Clean))
    ));
    assert!(!offers(
        "open",
        Some(&status(Review::ChangesRequested, MergeState::Clean))
    ));
    // A draft, a merged and a closed pull request never offer it.
    for state in ["draft", "merged", "closed"] {
        assert!(!offers(state, Some(&ready)), "{state}");
    }
    // Without a status, or unlisted, there is nothing to go on.
    assert!(!offers("open", None));
    let read = crate::pull_request::fixture().unwrap();
    assert!(!row(&pull("acme/app", 102), None, Some(&read)).mergeable);
}
