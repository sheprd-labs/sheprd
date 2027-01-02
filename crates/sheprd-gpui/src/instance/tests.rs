use super::*;
use core::prelude::v1::test;

#[test]
fn only_the_flag_asks_for_a_new_app() {
    let args = |list: &[&str]| list.iter().map(Into::into).collect::<Vec<_>>();
    assert!(wants_new(&args(&["--new-instance"])));
    assert!(wants_new(&args(&["--classic", "--new-instance"])));
    assert!(!wants_new(&args(&[])));
    assert!(!wants_new(&args(&["--classic"])));
}

#[test]
fn the_moonframe_relaunch_changes_only_what_moonframe_cannot_read() {
    let args = |list: &[&str]| list.iter().map(Into::into).collect::<Vec<_>>();
    assert_eq!(for_moonframe(&args(&["--new-instance"])), Some(args(&[])));
    assert_eq!(
        for_moonframe(&args(&["--session", "work", "--dev", "--new-instance"])),
        Some(args(&["--session", "work", "--dev-session"]))
    );
    // Started again once, not over and over.
    assert_eq!(
        for_moonframe(&args(&["--session", "work", "--dev-session"])),
        None
    );
    assert_eq!(for_moonframe(&args(&[])), None);
    assert_eq!(for_moonframe(&args(&["--check"])), None);
}
