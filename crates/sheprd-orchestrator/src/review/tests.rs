#![allow(clippy::unwrap_used)]
use super::*;

fn response(next: Option<&str>) -> Value {
    json!({ "data": { "repository": { "pullRequests": {
        "pageInfo": { "hasNextPage": next.is_some(), "endCursor": next },
        "nodes": [
            {
                "number": 601,
                "reviewDecision": "CHANGES_REQUESTED",
                "mergeStateStatus": "DIRTY",
                "reviewRequests": { "nodes": [
                    { "requestedReviewer": { "__typename": "User", "login": "penso" } },
                    { "requestedReviewer": { "__typename": "Team", "slug": "core" } },
                    { "requestedReviewer": { "__typename": "Mannequin" } },
                    null
                ] },
                "commits": { "nodes": [ { "commit": { "statusCheckRollup": { "contexts": { "nodes": [
                    { "__typename": "CheckRun", "name": "macos", "status": "COMPLETED", "conclusion": "SUCCESS" },
                    { "__typename": "CheckRun", "name": "windows", "status": "COMPLETED", "conclusion": "FAILURE" },
                    { "__typename": "CheckRun", "name": "lint", "status": "IN_PROGRESS", "conclusion": null },
                    { "__typename": "CheckRun", "name": "docs", "status": "COMPLETED", "conclusion": "SKIPPED" },
                    { "__typename": "StatusContext", "context": "ci/legacy", "state": "PENDING" }
                ] } } } } ] }
            },
            {
                "number": 602,
                "reviewDecision": null,
                "reviewRequests": { "nodes": [] },
                "commits": { "nodes": [ { "commit": { "statusCheckRollup": null } } ] }
            }
        ]
    } } } })
}

#[test]
fn a_page_reads_reviews_reviewers_and_checks() {
    let page = parse(response(Some("cursor"))).unwrap();
    assert_eq!(page.next.as_deref(), Some("cursor"));
    let first = &page.statuses[&601];
    assert_eq!(first.review, Some(Review::ChangesRequested));
    assert_eq!(first.requested, ["penso", "team/core"]);
    assert!(first.requests("PENSO"));
    let states: Vec<_> = first.checks.iter().map(|check| check.state).collect();
    assert_eq!(
        states,
        [
            CheckState::Passed,
            CheckState::Failed,
            CheckState::Pending,
            CheckState::Skipped,
            CheckState::Pending,
        ]
    );
    // Any failure wins over what is still running.
    assert_eq!(first.checks_state(), Some(CheckState::Failed));
    // No checks and no verdict yet: nothing to say.
    let second = &page.statuses[&602];
    assert_eq!(second.review, None);
    assert_eq!(second.checks_state(), None);
    assert!(parse(response(None)).unwrap().next.is_none());
}

#[test]
fn a_page_reads_the_merge_state_and_a_missing_or_new_one_is_unknown() {
    let page = parse(response(None)).unwrap();
    assert_eq!(page.statuses[&601].merge, MergeState::Dirty);
    assert_eq!(page.statuses[&602].merge, MergeState::Unknown);
    let mut future = response(None);
    future["data"]["repository"]["pullRequests"]["nodes"][1]["mergeStateStatus"] = json!("NEW");
    assert_eq!(
        parse(future).unwrap().statuses[&602].merge,
        MergeState::Unknown
    );
}

#[test]
fn a_kept_status_round_trips_and_one_kept_before_the_merge_state_decodes() {
    let status = PrStatus {
        merge: MergeState::HasHooks,
        ..PrStatus::default()
    };
    let json = serde_json::to_string(&status).unwrap();
    assert_eq!(serde_json::from_str::<PrStatus>(&json).unwrap(), status);
    let old = r#"{"review":null,"requested":[],"checks":[]}"#;
    let old: PrStatus = serde_json::from_str(old).unwrap();
    assert_eq!(old.merge, MergeState::Unknown);
}

fn standing(review: Option<Review>, merge: MergeState, checks: &[CheckState]) -> PrStatus {
    PrStatus {
        review,
        merge,
        checks: checks
            .iter()
            .map(|state| Check {
                name: "ci".into(),
                state: *state,
            })
            .collect(),
        ..PrStatus::default()
    }
}

#[test]
fn a_status_takes_the_tone_of_the_badge_rule() {
    use CheckState::{Failed, Passed, Pending, Skipped};
    let tone = |review, merge, checks| standing(review, merge, checks).tone();
    assert_eq!(
        tone(None, MergeState::Clean, &[Passed, Skipped]),
        Tone::Ready
    );
    assert_eq!(
        tone(Some(Review::Approved), MergeState::Clean, &[Passed]),
        Tone::Ready
    );
    assert_eq!(tone(None, MergeState::Clean, &[Pending]), Tone::Waiting);
    assert_eq!(
        tone(Some(Review::Required), MergeState::Clean, &[Passed]),
        Tone::Waiting
    );
    // GitHub has not decided: never ready on that alone.
    assert_eq!(tone(None, MergeState::Unknown, &[Passed]), Tone::Waiting);
    assert_eq!(tone(None, MergeState::Behind, &[Passed]), Tone::Held);
    assert_eq!(tone(None, MergeState::Blocked, &[Passed]), Tone::Held);
    assert_eq!(tone(None, MergeState::Dirty, &[Passed]), Tone::Attention);
    assert_eq!(tone(None, MergeState::Clean, &[Failed]), Tone::Attention);
    assert_eq!(
        tone(Some(Review::ChangesRequested), MergeState::Clean, &[Passed]),
        Tone::Attention
    );
    // UNSTABLE while checks run is only checks running.
    assert_eq!(tone(None, MergeState::Unstable, &[Pending]), Tone::Waiting);
    assert_eq!(tone(None, MergeState::Unstable, &[Passed]), Tone::Attention);
}

#[test]
fn skipped_checks_count_as_fine_and_running_or_failed_ones_do_not() {
    use CheckState::{Failed, Passed, Pending, Skipped};
    let status = standing(None, MergeState::Clean, &[Passed, Skipped, Pending, Failed]);
    assert_eq!(status.checks_ok(), 2);
}

#[test]
fn reading_stops_at_the_last_page_or_the_page_limit() {
    let mut calls = 0;
    let statuses = fetch("sheprd-labs/sheprd", |_, variables| {
        calls += 1;
        // The second page is asked for with the first one's cursor.
        if calls == 2 {
            assert_eq!(variables["after"], "cursor");
        }
        Ok(response(Some("cursor")))
    })
    .unwrap();
    assert_eq!(calls, PAGES);
    assert_eq!(statuses.len(), 2);
    let mut calls = 0;
    fetch("sheprd-labs/sheprd", |_, _| {
        calls += 1;
        Ok(response(None))
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert!(matches!(
        fetch("not-a-repository", |_, _| Ok(response(None))),
        Err(Error::RemoteUrl(_))
    ));
}

/// A page whose second pull request has `nodes` as its reviews, each given
/// as one object with an optional `onBehalfOf`, split into the query's two
/// aliases and joined by an id made from the position.
fn reviews(nodes: Value) -> Value {
    let (mut own, mut teams) = (Vec::new(), Vec::new());
    for (index, node) in nodes.as_array().unwrap().iter().enumerate() {
        let id = format!("r{index}");
        let Some(node) = node.as_object() else {
            own.push(Value::Null);
            continue;
        };
        let mut review = node.clone();
        let on_behalf_of = review.remove("onBehalfOf");
        review.insert("id".into(), json!(id));
        own.push(Value::Object(review));
        if let Some(on_behalf_of) = on_behalf_of {
            teams.push(json!({ "id": id, "onBehalfOf": on_behalf_of }));
        }
    }
    with_aliases(json!({ "nodes": own }), json!({ "nodes": teams }))
}

fn with_aliases(own: Value, teams: Value) -> Value {
    let mut value = response(None);
    let node = &mut value["data"]["repository"]["pullRequests"]["nodes"][1];
    node["reviews"] = own;
    node["reviewTeams"] = teams;
    value
}

fn status(name: &str, state: ReviewerState) -> ReviewerStatus {
    ReviewerStatus {
        name: name.into(),
        state,
    }
}

#[test]
fn a_person_approves_and_a_team_review_shows_under_the_team() {
    let page = parse(reviews(json!([
        { "state": "APPROVED", "author": { "login": "ann" }, "onBehalfOf": { "nodes": [] } },
        { "state": "CHANGES_REQUESTED", "author": { "login": "sam" },
          "onBehalfOf": { "nodes": [ { "slug": "iam" }, { "slug": "ui" } ] } },
        { "state": "DISMISSED", "author": { "login": "bob" }, "onBehalfOf": { "nodes": [] } },
        { "state": "APPROVED", "author": null, "onBehalfOf": { "nodes": [] } },
        null
    ])))
    .unwrap();
    assert_eq!(
        page.statuses[&602].reviewers(),
        [
            status("ann", ReviewerState::Approved),
            status("team/iam", ReviewerState::ChangesRequested),
            status("team/ui", ReviewerState::ChangesRequested),
        ]
    );
    // A page without the field reads as no reviews.
    assert!(
        parse(response(None)).unwrap().statuses[&602]
            .reviewed
            .is_empty()
    );
}

#[test]
fn a_re_requested_reviewer_shows_pending_only_and_after_the_reviewed_ones() {
    let mut value = reviews(json!([
        { "state": "APPROVED", "author": { "login": "Penso" }, "onBehalfOf": { "nodes": [] } },
        { "state": "APPROVED", "author": { "login": "ann" }, "onBehalfOf": { "nodes": [] } }
    ]));
    value["data"]["repository"]["pullRequests"]["nodes"][1]["reviewRequests"] = json!({ "nodes": [
        { "requestedReviewer": { "__typename": "User", "login": "penso" } },
        { "requestedReviewer": { "__typename": "Team", "slug": "core" } }
    ] });
    let page = parse(value).unwrap();
    assert_eq!(
        page.statuses[&602].reviewers(),
        [
            status("ann", ReviewerState::Approved),
            status("penso", ReviewerState::Pending),
            status("team/core", ReviewerState::Pending),
        ]
    );
}

#[test]
fn reviewers_are_bounded_and_their_names_are_cleaned() {
    let many: Vec<Value> = (0..MAX_REVIEWERS + 5)
        .map(|n| json!({ "state": "APPROVED", "author": { "login": format!("user{n}") } }))
        .collect();
    let page = parse(reviews(json!(many))).unwrap();
    assert_eq!(page.statuses[&602].reviewed.len(), MAX_REVIEWERS);
    let long = "a".repeat(MAX_NAME * 3);
    let page = parse(reviews(json!([
        { "state": "APPROVED", "author": { "login": long } }
    ])))
    .unwrap();
    assert!(page.statuses[&602].reviewed[0].name.chars().count() <= MAX_NAME);
}

#[test]
fn a_status_kept_before_reviewers_were_read_decodes_with_none() {
    let old = r#"{"review":null,"requested":["penso"],"checks":[]}"#;
    let old: PrStatus = serde_json::from_str(old).unwrap();
    assert!(old.reviewed.is_empty());
    assert_eq!(old.reviewers(), [status("penso", ReviewerState::Pending)]);
    let kept = PrStatus {
        reviewed: vec![status("ann", ReviewerState::Approved)],
        ..PrStatus::default()
    };
    let json = serde_json::to_string(&kept).unwrap();
    assert_eq!(serde_json::from_str::<PrStatus>(&json).unwrap(), kept);
}

#[test]
fn changes_requested_wins_for_a_team_whatever_the_order() {
    let review = |state, login| {
        json!({ "state": state, "author": { "login": login },
                "onBehalfOf": { "nodes": [ { "slug": "ui" } ] } })
    };
    for nodes in [
        json!([
            review("APPROVED", "alice"),
            review("CHANGES_REQUESTED", "bob")
        ]),
        json!([
            review("CHANGES_REQUESTED", "bob"),
            review("APPROVED", "alice")
        ]),
    ] {
        let page = parse(reviews(nodes)).unwrap();
        assert_eq!(
            page.statuses[&602].reviewed,
            [status("team/ui", ReviewerState::ChangesRequested)]
        );
    }
}

#[test]
fn a_refused_team_alias_leaves_the_rest_of_the_status_and_shows_the_person() {
    let mut value = with_aliases(
        json!({ "nodes": [
            { "id": "a", "state": "APPROVED", "author": { "login": "ann" } }
        ] }),
        Value::Null,
    );
    let node = &mut value["data"]["repository"]["pullRequests"]["nodes"][0];
    node["reviews"] = json!({ "nodes": [] });
    node["reviewTeams"] = Value::Null;
    let page = parse(value).unwrap();
    let first = &page.statuses[&601];
    assert_eq!(first.merge, MergeState::Dirty);
    assert_eq!(first.checks.len(), 5);
    assert_eq!(first.requested, ["penso", "team/core"]);
    assert_eq!(
        page.statuses[&602].reviewers(),
        [status("ann", ReviewerState::Approved)]
    );
}

#[test]
fn a_null_team_node_or_a_different_order_joins_by_id() {
    let value = with_aliases(
        json!({ "nodes": [
            { "id": "a", "state": "APPROVED", "author": { "login": "ann" } },
            { "id": "b", "state": "APPROVED", "author": { "login": "bob" } },
            { "id": "c", "state": "CHANGES_REQUESTED", "author": { "login": "cat" } }
        ] }),
        json!({ "nodes": [
            { "id": "c", "onBehalfOf": { "nodes": [ { "slug": "ui" } ] } },
            null,
            { "id": "a", "onBehalfOf": null }
        ] }),
    );
    assert_eq!(
        parse(value).unwrap().statuses[&602].reviewed,
        [
            status("ann", ReviewerState::Approved),
            status("bob", ReviewerState::Approved),
            status("team/ui", ReviewerState::ChangesRequested),
        ]
    );
}

#[test]
fn a_review_without_an_author_keeps_its_team_and_one_without_both_is_skipped() {
    let page = parse(reviews(json!([
        { "state": "APPROVED", "author": null,
          "onBehalfOf": { "nodes": [ { "slug": "ui" } ] } },
        { "state": "APPROVED", "author": null, "onBehalfOf": { "nodes": [] } }
    ])))
    .unwrap();
    assert_eq!(
        page.statuses[&602].reviewed,
        [status("team/ui", ReviewerState::Approved)]
    );
}

#[test]
fn reviews_past_the_team_list_show_under_the_person() {
    let own: Vec<Value> = (0..12)
        .map(|n| {
            json!({ "id": format!("r{n}"), "state": "APPROVED",
                          "author": { "login": format!("user{n}") } })
        })
        .collect();
    let teams: Vec<Value> = (0..10)
        .map(|n| {
            json!({ "id": format!("r{n}"),
                          "onBehalfOf": { "nodes": [ { "slug": format!("t{n}") } ] } })
        })
        .collect();
    let page = parse(with_aliases(
        json!({ "nodes": own }),
        json!({ "nodes": teams }),
    ))
    .unwrap();
    let names: Vec<_> = page.statuses[&602]
        .reviewed
        .iter()
        .map(|reviewer| reviewer.name.clone())
        .collect();
    let mut want: Vec<String> = (0..10).map(|n| format!("team/t{n}")).collect();
    want.extend(["user10".to_owned(), "user11".to_owned()]);
    assert_eq!(names, want);
}
