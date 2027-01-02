//! An agent another chat's agent runs lists under that chat, as on the
//! phones' Home, instead of in a row of its own.

use super::*;

/// What a row says, by field.
type Fields = Vec<(&'static str, Data)>;

/// The fixture's agents, then those of `workers`: each a pane, a title, its
/// caller's pane, and what its row says besides.
fn with_workers(workers: Vec<(&str, &str, &str, Fields)>) -> Vec<Data> {
    let mut listed = agents();
    for (index, agent) in listed.iter_mut().enumerate() {
        set_row(agent, "pane", format!("p{}", index + 1).as_str().into());
    }
    for (pane, title, caller, row) in workers {
        let mut worker = agent(pane, title, "", 2., row);
        set_row(&mut worker, "pane", pane.into());
        set_row(&mut worker, "caller", caller.into());
        listed.push(worker);
    }
    listed
}

fn set_row(agent: &mut Data, field: &str, value: Data) {
    let Data::Map(agent) = agent else {
        panic!("an agent is a map");
    };
    let Some(Data::Map(row)) = agent.get_mut("row") else {
        panic!("an agent has a row");
    };
    row.insert(field.into(), value);
}

fn row(state: &str, status: &str, clock: &str) -> Fields {
    vec![
        ("state", state.into()),
        ("status", status.into()),
        ("clock", clock.into()),
    ]
}

/// What the Agent View says, drawn without an error.
fn listed(workspace: &Workspace) -> Vec<String> {
    let problems = workspace
        .problems()
        .into_iter()
        .filter(|(name, _)| *name == "settled_agents")
        .collect::<Vec<_>>();
    assert!(problems.is_empty(), "{problems:?}");
    slot_texts(workspace, "settled_agents")
}

fn at(texts: &[String], wanted: &str) -> usize {
    texts
        .iter()
        .position(|text| text == wanted)
        .unwrap_or_else(|| panic!("no `{wanted}` in {texts:?}"))
}

#[test]
fn reported_agents_fold_under_their_caller() {
    let mut workspace = settled_stream_of(
        with_workers(vec![
            ("w1", "Windows support", "p1", row("idle", "done", "9h ago")),
            (
                "w2",
                "Goose integration",
                "p1",
                row("idle", "done", "8h ago"),
            ),
            // One a worker started lists beside it.
            ("w3", "Goose tests", "w2", row("idle", "idle", "8h ago")),
        ]),
        false,
    );
    let texts = listed(&workspace);
    let fold = at(&texts, "3 subagents");
    assert!(at(&texts, "Continue all three tracks") < fold, "{texts:?}");
    assert!(
        fold < at(&texts, "Look at the Android listing"),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|text| text == "Windows support"));
    // The heading counts chats, not what their agents run.
    assert_eq!(texts[at(&texts, "Done") + 1], "1", "{texts:?}");

    tell(
        &mut workspace,
        Data::map([("toggle_workers", "ssh:m4max/p1".into())]),
    );
    let texts = listed(&workspace);
    let fold = at(&texts, "3 subagents");
    for title in ["Windows support", "Goose integration", "Goose tests"] {
        assert!(fold < at(&texts, title), "{texts:?}");
        assert!(at(&texts, title) < at(&texts, "Look at the Android listing"));
    }
    let marks = parts(&workspace, "mf-worker-mark");
    assert_eq!(marks.len(), 3, "an open fold has no mark of its own");
}

#[test]
fn a_caller_at_rest_waits_on_the_agents_it_runs() {
    let workspace = settled_stream_of(
        with_workers(vec![(
            "w1",
            "Windows support",
            "p1",
            row("working", "working", "4m"),
        )]),
        false,
    );
    let texts = listed(&workspace);
    assert!(texts.iter().any(|text| text == "Waiting on 1 agent"));
    assert!(at(&texts, "Working") < at(&texts, "Continue all three tracks"));
    assert!(at(&texts, "Continue all three tracks") < at(&texts, "Windows support"));
    assert!(!texts.iter().any(|text| text == "1 subagent"), "{texts:?}");
}

#[test]
fn a_question_shows_in_full_and_lifts_the_caller() {
    let mut workspace = settled_stream_of(
        with_workers(vec![(
            "w1",
            "Windows support",
            "p1",
            row("asking", "blocked", ""),
        )]),
        false,
    );
    let in_order = |texts: &[String]| {
        assert!(at(texts, "Needs you") < at(texts, "Continue all three tracks"));
        assert!(at(texts, "Continue all three tracks") < at(texts, "Windows support"));
    };
    let texts = listed(&workspace);
    in_order(&texts);
    assert!(at(&texts, "Windows support") < at(&texts, "Favorites"));
    let questions = texts
        .iter()
        .filter(|text| *text == "Question · needs an answer");
    assert_eq!(questions.count(), 2, "its own and the fixture's");
    tell(&mut workspace, Data::map([("toggle_unread", true.into())]));
    in_order(&listed(&workspace));
}

#[test]
fn an_agent_without_a_listed_caller_keeps_its_own_row() {
    let workspace = settled_stream_of(
        with_workers(vec![
            (
                "w1",
                "Caller is gone",
                "closed",
                row("idle", "done", "1h ago"),
            ),
            // `agent` stars the panes that start with p4.
            ("p4-star", "Starred", "p1", row("idle", "done", "1h ago")),
            ("w2", "One", "w3", row("idle", "done", "1h ago")),
            ("w3", "Other", "w2", row("idle", "done", "1h ago")),
        ]),
        false,
    );
    let texts = listed(&workspace);
    assert!(!texts.iter().any(|text| text.ends_with("subagents")));
    for title in ["Caller is gone", "Starred", "One", "Other"] {
        at(&texts, title);
    }
}

#[test]
fn the_reported_agent_on_screen_shows_while_the_rest_fold() {
    let mut agents = with_workers(vec![
        ("w1", "Windows support", "p1", row("idle", "done", "9h ago")),
        (
            "w2",
            "Goose integration",
            "p1",
            row("idle", "done", "8h ago"),
        ),
    ]);
    let Some(Data::Map(shown)) = agents.last_mut() else {
        panic!("an agent is a map");
    };
    shown.insert("focused".into(), true.into());
    let texts = listed(&settled_stream_of(agents, false));
    assert!(at(&texts, "2 subagents") < at(&texts, "Goose integration"));
    assert!(!texts.iter().any(|text| text == "Windows support"));
}

#[test]
fn agents_at_rest_settle_with_their_caller() {
    let mut workspace = settled_stream_of(
        with_workers(vec![(
            "w1",
            "Windows support",
            "p1",
            row("idle", "done", "9h ago"),
        )]),
        false,
    );
    tell(
        &mut workspace,
        Data::map([("settle", "ssh:m4max/p1".into())]),
    );
    let texts = listed(&workspace);
    assert!(
        !texts
            .iter()
            .any(|text| text == "Windows support" || text == "1 subagent")
    );
    assert_eq!(
        texts.iter().filter(|text| *text == "2 ▾").count(),
        1,
        "{texts:?}"
    );
}
