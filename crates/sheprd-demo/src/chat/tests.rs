use super::*;

/// Plays the turn under way to its end, and returns how many activities
/// ran at once.
fn play(chat: &mut Chat) -> usize {
    let mut most = 0;
    for _ in 0..200 {
        chat.tick();
        let running = chat.transcript.activities.iter();
        most = most.max(running.filter(|activity| activity.is_running()).count());
        if chat.turn_started == 0 {
            break;
        }
    }
    assert_eq!(chat.turn_started, 0, "the turn ends");
    most
}

fn assert_nothing_runs(chat: &Chat) {
    let transcript = &chat.transcript;
    assert!(transcript.activities.iter().all(|one| !one.is_running()));
    assert!(transcript.entries.iter().all(|entry| {
        !matches!(&entry.kind, EntryKind::Tool(tool) if tool.status == ToolStatus::InProgress)
    }));
}

fn rate_limits() -> Chat {
    Chat::new(
        "demo-studio",
        "t1",
        Journal::default(),
        Story::RateLimits,
        true,
    )
}

#[test]
fn the_rate_limits_turn_fills_the_side_rail_and_leaves_nothing_running() {
    let mut chat = rate_limits();
    assert_eq!(play(&mut chat), 3, "two sub-agents and a shell run at once");
    assert_nothing_runs(&chat);
    assert_eq!(chat.transcript.activities.len(), 3);
    assert_eq!(chat.transcript.pull_requests.len(), 3);
    assert_eq!(chat.transcript.rail_panels.len(), 1);
}

#[test]
fn a_chat_opens_naming_pull_requests_whose_checks_github_knows() {
    let custom = Story::Custom {
        agent: "Claude".into(),
        app: "claude".into(),
        project: "acme-api".into(),
        title: "Diagnose the failing check".into(),
    };
    let github = crate::github::DemoGitHub::new("demo-studio", Journal::default(), false);
    for story in [Story::RateLimits, custom] {
        let chat = Chat::new("demo-studio", "t1", Journal::default(), story, false);
        let states: Vec<_> = chat
            .transcript
            .pull_requests
            .iter()
            .map(|pull| {
                let (owner, repo) = pull.repo.split_once('/').unwrap_or_default();
                let body = serde_json::json!({
                    "query": "query { repository { pullRequest(number: $number) } }",
                    "variables": {"owner": owner, "repo": repo, "number": pull.number},
                });
                let crate::github::Reply::Json(200, answer) =
                    github.handle("POST", "/graphql", Some(&body))
                else {
                    panic!("GitHub did not answer");
                };
                let found = &answer["data"]["repository"]["pullRequest"];
                let commit = &found["commits"]["nodes"][0]["commit"];
                let checks = commit["statusCheckRollup"]["state"].as_str();
                (pull.number, checks.unwrap_or_default().to_owned())
            })
            .collect();
        for expected in [(139, "FAILURE"), (142, "SUCCESS")] {
            let expected = (expected.0, expected.1.to_owned());
            assert!(states.contains(&expected), "{states:?}");
        }
    }
}

#[test]
fn a_replayed_turn_ends_its_own_cards() {
    let mut chat = rate_limits();
    play(&mut chat);
    chat.set_state(crate::spec::AgentState::Working);
    assert_eq!(play(&mut chat), 3, "the replay starts its own activities");
    assert_nothing_runs(&chat);
    assert_eq!(chat.transcript.activities.len(), 6);
}

#[test]
fn a_picked_role_shows_in_the_chat() {
    let mut chat = rate_limits();
    let name = "Auditor".to_owned();
    let role = sheprd_chat_protocol::RoleBrief {
        role: sheprd_chat_protocol::Role {
            id: "auditor".into(),
            name: name.clone(),
            icon: sheprd_chat_protocol::RoleIcon::Shield,
            color: sheprd_chat_protocol::RoleColor::Teal,
        },
        instructions: "Look for abuse.".into(),
        model: None,
        modes: Vec::new(),
    };
    let current = |chat: &Chat| {
        let roles = chat.transcript.roles.as_ref();
        roles
            .and_then(|roles| roles.current())
            .map(|role| role.name.clone())
    };
    assert_eq!(current(&chat), None);
    chat.command(
        CommandId::random(),
        Command::SetRole {
            role: Some(Box::new(role)),
        },
    );
    assert_eq!(current(&chat), Some(name));
    chat.command(CommandId::random(), Command::SetRole { role: None });
    assert_eq!(current(&chat), None);
}
