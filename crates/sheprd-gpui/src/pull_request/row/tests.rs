//! What a row says of a pull request.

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
fn the_text_leaves_the_owner_out_and_the_tooltip_keeps_it() {
    let mut read = crate::pull_request::fixture().unwrap();
    read.title = "Paging".into();
    let titled = row(&pull("pawio-com/RagAI", 25), None, Some(&read));
    assert_eq!(titled.reference(), "RagAI #25");
    assert_eq!(titled.full(), "pawio-com/RagAI #25: Paging");
    let bare = row(&pull("pawio-com/RagAI", 25), None, None);
    assert_eq!(bare.reference(), "RagAI #25");
    assert_eq!(bare.full(), "pawio-com/RagAI #25");
    // A fork of the same name shows alike, and is told apart by the rest.
    let fork = row(&pull("other/RagAI", 25), None, None);
    assert_eq!(fork.reference(), bare.reference());
    assert_ne!(fork.full(), bare.full());
}

#[test]
fn a_screen_reader_hears_the_owner_the_title_and_the_state() {
    let item = item("merged", "Paging");
    let spoken = |row: Row| row.spoken().replace(['\u{2068}', '\u{2069}'], "");
    let merged = spoken(row(&pull("acme/app", 102), Some((&item, None)), None));
    assert_eq!(merged, "Pull request acme/app #102: Paging, merged");
    let bare = spoken(row(&pull("acme/app", 102), None, None));
    assert_eq!(bare, "Pull request acme/app #102");
}

#[test]
fn a_pull_request_whose_state_nothing_knows_has_a_plain_row() {
    let private = pull("acme/private-repo", 4);
    let bare = row(&private, None, None);
    assert_eq!(bare.standing, Standing::Plain(None));
    assert_eq!((bare.title.as_deref(), bare.checks), (None, None));
    assert!(bare.open(), "it leads with the open ones");
    // A read that does not say how it stands still gives the title.
    let mut read = crate::pull_request::fixture().unwrap();
    read.state = State::Unknown;
    let unsaid = row(&private, None, Some(&read));
    assert_eq!(unsaid.standing, Standing::Plain(None));
    assert_eq!(unsaid.title.as_deref(), Some(read.title.as_str()));
}

#[test]
fn an_open_one_with_no_title_keeps_its_row_and_shows_the_repository() {
    let mut read = crate::pull_request::fixture().unwrap();
    read.title = String::new();
    let row = row(&pull("acme/app", 7), None, Some(&read));
    assert_eq!(row.title, None);
    assert_eq!(row.repo, "acme/app");
    assert!(row.item.is_none() && row.open());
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
        assert!(!over.open(), "{want:?} comes after the open ones");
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

/// The checks of a row whose page status or read reports `states`.
fn listed_checks(states: &[&str]) -> Option<Checks> {
    let checks: Vec<_> = states
        .iter()
        .map(|state| serde_json::json!({"name": "test", "state": state}))
        .collect();
    let status: PrStatus = serde_json::from_value(serde_json::json!({
        "review": null, "requested": [], "checks": checks,
    }))
    .unwrap();
    // The page's own status wins over a read, whose checks fail here.
    let read = crate::pull_request::fixture().unwrap();
    let item = item("open", "Paging");
    let listed = Some((&item, Some(&status)));
    row(&pull("acme/app", 102), listed, Some(&read)).checks
}

#[test]
fn the_checks_add_up_to_one_state_and_none_without_checks() {
    let checks = |state, failed, total| {
        Some(Checks {
            state,
            failed,
            total,
        })
    };
    assert_eq!(
        listed_checks(&["Failed", "Pending", "Passed"]),
        checks(CheckState::Failed, 1, 3)
    );
    assert_eq!(
        listed_checks(&["Pending", "Passed"]),
        checks(CheckState::Pending, 0, 2)
    );
    assert_eq!(
        listed_checks(&["Passed", "Skipped"]),
        checks(CheckState::Passed, 0, 2)
    );
    assert_eq!(listed_checks(&["Skipped"]), None);
    assert_eq!(listed_checks(&[]), None);
}

#[test]
fn a_read_gives_the_checks_until_the_page_has_its_own() {
    // One passed, one failed and one running.
    let read = crate::pull_request::fixture().unwrap();
    let failing = Some(Checks {
        state: CheckState::Failed,
        failed: 1,
        total: 3,
    });
    let pull = pull("acme/app", 102);
    assert_eq!(row(&pull, None, Some(&read)).checks, failing);
    let item = item("open", "Paging");
    let listed = Some((&item, None));
    assert_eq!(row(&pull, listed, Some(&read)).checks, failing);
    assert_eq!(row(&pull, listed, None).checks, None);
    // Another device's report says how it stands, but carries no checks.
    let report = Read::reported(&crate::pull_request::Reported {
        number: 102,
        url: &pull.url,
        title: "Paging",
        state: State::Open,
        tone: Tone::Attention,
        branch: "paging",
        head_oid: "",
        details: None,
    });
    assert_eq!(row(&pull, None, Some(&report)).checks, None);
}

#[test]
fn the_check_mark_is_named_by_its_result() {
    let theme = crate::config::Theme::default();
    let label = |state, failed| {
        let checks = Checks {
            state,
            failed,
            total: 4,
        };
        // Fluent wraps each number in marks that isolate its direction.
        render::checks_label(102, checks, &theme).replace(['\u{2068}', '\u{2069}'], "")
    };
    let failing = label(CheckState::Failed, 1);
    assert!(
        failing.contains("102") && failing.contains("1 of 4 checks failing"),
        "{failing}"
    );
    let passed = label(CheckState::Passed, 0);
    assert!(
        passed.contains("102") && passed.contains("passed"),
        "{passed}"
    );
    let running = label(CheckState::Pending, 0);
    assert!(running.contains("running"), "{running}");
}
