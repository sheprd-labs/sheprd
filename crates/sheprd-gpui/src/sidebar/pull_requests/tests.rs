//! Which pull requests the section lists, and in which order.

#![allow(clippy::unwrap_used)]

use super::*;

fn pull(repo: &str, number: u64) -> PullRequest {
    PullRequest::new(repo, number, Vec::new()).unwrap()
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
