//! The status read accepts a partial answer: GitHub may refuse the teams of
//! a review and still send everything else.
#![allow(clippy::unwrap_used)]

use super::{
    super::{Request, Service, Timing},
    *,
};
use crate::{Provider, ReviewerState};
use serde_json::{Value, json};
use sheprd_client::ConnectTarget;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};

/// Serves `reply` to every request on loopback, and routes `token` to it.
fn serve(token: &str, reply: Value) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    sheprd_github::fake_graphql(
        token,
        format!("http://{}/graphql", listener.local_addr().unwrap()),
    );
    let reply = reply.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });
}

fn partial_answer() -> Value {
    json!({
        "data": { "repository": { "pullRequests": {
            "pageInfo": { "hasNextPage": false, "endCursor": null },
            "nodes": [{
                "number": 7,
                "reviewDecision": "APPROVED",
                "mergeStateStatus": "CLEAN",
                "reviewRequests": { "nodes": [
                    { "requestedReviewer": { "__typename": "User", "login": "penso" } }
                ] },
                "reviews": { "nodes": [
                    { "id": "a", "state": "APPROVED", "author": { "login": "ann" } }
                ] },
                "reviewTeams": { "nodes": [null] },
                "commits": { "nodes": [ { "commit": { "statusCheckRollup": { "contexts": { "nodes": [
                    { "__typename": "CheckRun", "name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS" }
                ] } } } } ] }
            }]
        } } },
        "errors": [{
            "type": "FORBIDDEN",
            "path": ["repository", "pullRequests", "nodes", 0, "reviewTeams", "nodes", 0, "onBehalfOf"],
            "message": "Resource not accessible by integration"
        }]
    })
}

#[test]
fn a_refused_team_read_still_stores_the_statuses_and_starts_no_cooldown() {
    let token = "partial-review-teams-token";
    serve(token, partial_answer());
    let (_service, mut worker, _receiver) = Service::prepare(Request {
        target: ConnectTarget::Local,
        checkout: "/nowhere".into(),
        workspace_id: "w1".into(),
        token: None,
        data_root: None,
        azure_store: Default::default(),
        gitlab_store: Default::default(),
        timing: Timing::default(),
    });
    let key = SourceKey {
        provider: Provider::Github,
        host: "github.com".into(),
        repository: "sheprd-labs/sheprd".into(),
    };
    let token = ServerToken::github(Arc::new(token.into()));
    worker.read_checks(&key, &token, &[]).unwrap();
    let status = &worker.snapshot.pr_status[&(key.repository.clone(), 7)];
    assert_eq!(status.merge, sheprd_github::pull_request::MergeState::Clean);
    assert_eq!(status.checks.len(), 1);
    assert_eq!(status.requested, ["penso"]);
    assert_eq!(
        status.reviewers(),
        [
            crate::ReviewerStatus {
                name: "ann".into(),
                state: ReviewerState::Approved
            },
            crate::ReviewerStatus {
                name: "penso".into(),
                state: ReviewerState::Pending
            },
        ]
    );
    assert!(
        worker.cooldown.is_none(),
        "an optional error pauses nothing"
    );
}
