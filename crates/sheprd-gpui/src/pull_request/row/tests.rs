//! What a row says of a pull request.

#![allow(clippy::unwrap_used)]

use super::*;
use crate::orchestrator::{ItemKey, Provider, SourceKey};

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

#[test]
fn the_text_leaves_the_owner_out_and_the_tooltip_keeps_it() {
    let mut read = crate::pull_request::fixture().unwrap();
    read.title = "Paging".into();
    let titled = row(&pull("pawio-com/RagAI", 25), None, Some(&read));
    assert_eq!((titled.name(), titled.numbered()), ("RagAI", " #25".into()));
    assert_eq!(titled.full(), "pawio-com/RagAI #25: Paging");
    let bare = row(&pull("pawio-com/RagAI", 25), None, None);
    assert_eq!((bare.name(), bare.numbered()), ("RagAI", " #25".into()));
    assert_eq!(bare.full(), "pawio-com/RagAI #25");
    // A fork of the same name shows alike, and is told apart by the rest.
    let fork = row(&pull("other/RagAI", 25), None, None);
    assert_eq!((fork.name(), fork.number), (bare.name(), bare.number));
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
fn one_nothing_knows_has_a_plain_row() {
    let bare = row(&pull("acme/private-repo", 4), None, None);
    assert_eq!((bare.lifecycle, bare.tone), (None, None));
    assert_eq!((bare.title.as_deref(), bare.checks), (None, None));
    assert_eq!(bare.item, None);
}

#[test]
fn a_read_gives_the_title_the_color_and_the_lifecycle() {
    let mut read = crate::pull_request::fixture().unwrap();
    read.title = "Paging".into();
    let open = row(&pull("acme/app", 7), None, Some(&read));
    assert_eq!(open.title.as_deref(), Some("Paging"));
    assert_eq!((open.lifecycle, open.tone), (None, Some(read.tone())));
    read.is_draft = true;
    let draft = row(&pull("acme/app", 7), None, Some(&read));
    assert_eq!(draft.lifecycle, Some(Lifecycle::Draft));
    for (state, want) in [
        (State::Merged, Lifecycle::Merged),
        (State::Closed, Lifecycle::Closed),
    ] {
        read.state = state;
        let over = row(&pull("acme/app", 7), None, Some(&read));
        assert_eq!(over.lifecycle, Some(want));
    }
}

#[test]
fn the_pull_requests_page_wins_over_a_read_and_colors_one_nothing_read() {
    let mut read = crate::pull_request::fixture().unwrap();
    read.title = "Old title".into();
    let item = item("open", "Paging");
    let status: PrStatus = serde_json::from_value(serde_json::json!({
        "review": "ChangesRequested",
        "requested": [],
        "checks": [{"name": "test", "state": "Failed"}],
    }))
    .unwrap();
    let both = row(&pull("acme/app", 102), Some((&item, None)), Some(&read));
    assert_eq!(both.title.as_deref(), Some("Paging"));
    assert!(both.item.is_some());
    let listed = row(&pull("acme/app", 102), Some((&item, Some(&status))), None);
    assert_eq!(listed.tone, Some(Tone::Attention));
}

#[test]
fn the_color_and_the_spoken_state_are_of_one_lifecycle() {
    let pull = pull("acme/app", 102);
    let spoken = |row: &Row| row.spoken().replace(['\u{2068}', '\u{2069}'], "");
    // Checks fail, so an open one would take the color of attention.
    let mut read = crate::pull_request::fixture().unwrap();
    assert_eq!(read.state, State::Open);
    // The page saw the merge after the last read, or the read saw it first.
    let merged = item("merged", "Paging");
    let after = row(&pull, Some((&merged, None)), Some(&read));
    read.state = State::Merged;
    let open = item("open", "Paging");
    let before = row(&pull, Some((&open, None)), Some(&read));
    for row in [after, before] {
        assert_eq!(row.lifecycle, Some(Lifecycle::Merged));
        assert_eq!(row.tone, Some(Tone::Merged));
        assert!(spoken(&row).ends_with(", merged"), "{}", spoken(&row));
    }
    // A merge is final, whatever a page that lags says.
    let closed = item("closed", "Paging");
    let row_of = |item: &Item, read: Option<&Read>| {
        let row = row(&pull, Some((item, None)), read);
        (row.lifecycle, row.tone)
    };
    let merge = (Some(Lifecycle::Merged), Some(Tone::Merged));
    assert_eq!(row_of(&closed, Some(&read)), merge);
    let close = (Some(Lifecycle::Closed), Some(Tone::Attention));
    assert_eq!(row_of(&closed, None), close);
}

#[test]
fn the_later_record_tells_whether_one_is_open_but_a_merge_is_final() {
    const EARLY: &str = "2026-12-29T10:00:00Z";
    const LATE: &str = "2026-12-29T11:00:00Z";
    let pull = pull("acme/app", 102);
    let status = PrStatus {
        merge: crate::pull_request::MergeState::Clean,
        ..PrStatus::default()
    };
    // The state and the time the page gives, then those the read gives.
    let row_of = |(listed, at): (&str, &str), (state, read_at): (State, &str)| {
        let mut item = item(listed, "Paging");
        item.updated_at = at.parse().ok();
        let mut read = crate::pull_request::green_fixture().unwrap();
        read.state = state;
        read.updated_at = read_at.into();
        let row = row(&pull, Some((&item, Some(&status))), Some(&read));
        let spoken = row.spoken().replace(['\u{2068}', '\u{2069}'], "");
        let word = spoken.strip_prefix("Pull request acme/app #102: Paging");
        (row.tone.unwrap(), word.unwrap().to_owned())
    };
    let (merged, closed) = (
        (Tone::Merged, ", merged".to_owned()),
        (Tone::Attention, ", closed".to_owned()),
    );
    // An open one takes the color of how it stands: the read's while that
    // was open too, else the page's.
    let green = crate::pull_request::green_fixture().unwrap().tone();
    assert_ne!(green, status.tone());
    let (open, open_by_page) = ((green, String::new()), (status.tone(), String::new()));

    // Opened again: the older close does not hold, whichever saw it.
    assert_eq!(row_of(("closed", EARLY), (State::Open, LATE)), open);
    assert_eq!(row_of(("open", LATE), (State::Closed, EARLY)), open_by_page);
    // Closed since.
    assert_eq!(row_of(("open", EARLY), (State::Closed, LATE)), closed);
    assert_eq!(row_of(("closed", LATE), (State::Open, EARLY)), closed);
    // A merge is final, even in the older record.
    assert_eq!(row_of(("merged", EARLY), (State::Open, LATE)), merged);
    assert_eq!(row_of(("open", LATE), (State::Merged, EARLY)), merged);
    // Neither is later, or one has no time: the page tells.
    for (at, read_at) in [(LATE, LATE), ("", LATE), (EARLY, ""), ("", "")] {
        assert_eq!(row_of(("closed", at), (State::Open, read_at)), closed);
        assert_eq!(row_of(("open", at), (State::Closed, read_at)), open_by_page);
    }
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
