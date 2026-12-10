use super::*;
use crate::http::settle_errors;
use chrono::DateTime;
use serde_json::json;

fn settle(errors: Value, cooldown: &mut Option<Duration>) -> Result<()> {
    let now = DateTime::from_timestamp(1_000, 0).unwrap();
    settle_errors(
        &errors,
        &["reviewTeams"],
        None,
        "github_app_user",
        None,
        now,
        cooldown,
    )
}

#[test]
fn an_optional_error_alone_keeps_the_request_and_starts_no_cooldown() {
    let mut cooldown = None;
    let errors =
        json!([{ "type": "FORBIDDEN", "path": ["repository", "reviewTeams", "nodes", 0] }]);
    assert!(settle(errors, &mut cooldown).is_ok());
    assert!(cooldown.is_none());
}

#[test]
fn another_error_beside_an_optional_one_fails_as_before() {
    let mut cooldown = None;
    let errors = json!([
        { "type": "FORBIDDEN", "path": ["repository", "reviewTeams"] },
        { "type": "FORBIDDEN", "path": ["repository", "other"], "message": "no" },
    ]);
    assert!(settle(errors, &mut cooldown).is_err());
    assert!(cooldown.is_some());
    let mut cooldown = None;
    assert!(
        settle(
            json!([{ "type": "FORBIDDEN", "path": ["repository"] }]),
            &mut cooldown
        )
        .is_err()
    );
    assert!(cooldown.is_some());
}

#[test]
fn a_rate_limit_is_never_optional() {
    let mut cooldown = None;
    let errors = json!([{ "type": "RATE_LIMITED", "path": ["repository", "reviewTeams"] }]);
    assert!(matches!(
        settle(errors, &mut cooldown),
        Err(Error::RateLimit { .. })
    ));
    assert!(cooldown.is_some());
}

#[test]
fn no_optional_names_leave_every_error_failing() {
    let mut cooldown = None;
    let errors = json!([{ "type": "FORBIDDEN", "path": ["reviewTeams"] }]);
    let now = DateTime::from_timestamp(1_000, 0).unwrap();
    assert!(settle_errors(&errors, &[], None, "oauth_app", None, now, &mut cooldown).is_err());
    assert!(cooldown.is_some());
}
