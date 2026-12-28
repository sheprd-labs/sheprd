//! `AskUserQuestion` calls with several questions, asked one at a time.

use super::{
    turns::{can_use_tool, chosen, permission_request},
    *,
};

fn names(params: &Value) -> Vec<&str> {
    params["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["name"].as_str().unwrap())
        .collect()
}

fn two_questions() -> Value {
    json!({"questions": [
        {
            "question": "Which database?",
            "header": "Database",
            "multiSelect": false,
            "options": [{"label": "Postgres"}, {"label": "SQLite"}],
        },
        {
            "question": "Which features?",
            "header": "Features",
            "multiSelect": true,
            "options": [{"label": "Search"}, {"label": "Sync"}],
        },
    ]})
}

#[test]
fn several_questions_are_asked_in_turn_and_answered_together() {
    let mut bridge = opened();
    prompt(&mut bridge, 2, "ask me");
    let outs = bridge.on_harness(&can_use_tool(
        "ctl_q",
        "AskUserQuestion",
        two_questions(),
        json!([]),
    ));
    let (first, params) = permission_request(&outs[0]);
    assert_eq!(params["toolCall"]["title"], "Which database? (1/2)");
    assert_eq!(names(params), ["Postgres", "SQLite", "Answer in the chat"]);

    // Answering the first question asks the second; Claude hears nothing yet.
    let outs = bridge.on_session(chosen(first, "answer-0"));
    let (second, params) = permission_request(&outs[0]);
    assert_ne!(second, first);
    assert_eq!(params["toolCall"]["toolCallId"], "toolu_1");
    assert_eq!(params["toolCall"]["title"], "Which features? (2/2)");
    assert_eq!(names(params), ["Search", "Sync", "Answer in the chat"]);

    let answer = bridge.on_session(chosen(second, "answer-1"));
    let decision = &claude(&answer[0])["response"]["response"];
    assert_eq!(claude(&answer[0])["response"]["request_id"], "ctl_q");
    assert_eq!(decision["behavior"], "allow");
    assert_eq!(
        decision["updatedInput"]["answers"],
        json!({"Which database?": "Postgres", "Which features?": "Sync"})
    );
    assert_eq!(
        decision["updatedInput"]["questions"][1]["header"],
        "Features"
    );
}

/// Asks `input` and picks each of `picks` in turn. Gives the title of every
/// question asked and Claude's decision.
fn decide(input: Value, picks: &[&str]) -> (Vec<String>, Value) {
    let mut bridge = opened();
    prompt(&mut bridge, 2, "ask me");
    let mut outs = bridge.on_harness(&can_use_tool("ctl_q", "AskUserQuestion", input, json!([])));
    let mut titles = Vec::new();
    for pick in picks {
        let (id, params) = permission_request(&outs[0]);
        titles.push(params["toolCall"]["title"].as_str().unwrap().to_owned());
        outs = bridge.on_session(chosen(id, pick));
    }
    let decision = claude(&outs[0])["response"]["response"].clone();
    (titles, decision)
}

#[test]
fn leaving_the_last_question_to_the_chat_keeps_the_earlier_answer() {
    let (_, decision) = decide(two_questions(), &["answer-1", "reject"]);
    assert_eq!(decision["behavior"], "allow");
    assert_eq!(
        decision["updatedInput"]["answers"],
        json!({
            "Which database?": "SQLite",
            "Which features?": "No answer. The user will answer this question in the chat.",
        })
    );
}

#[test]
fn leaving_the_first_question_to_the_chat_still_asks_the_next() {
    let (titles, decision) = decide(two_questions(), &["reject", "answer-0"]);
    assert_eq!(titles, ["Which database? (1/2)", "Which features? (2/2)"]);
    assert_eq!(decision["behavior"], "allow");
    assert_eq!(
        decision["updatedInput"]["answers"],
        json!({
            "Which database?": "No answer. The user will answer this question in the chat.",
            "Which features?": "Search",
        })
    );
}

#[test]
fn leaving_every_question_to_the_chat_refuses_the_call() {
    let (titles, decision) = decide(two_questions(), &["reject", "reject"]);
    assert_eq!(titles.len(), 2);
    assert_eq!(
        decision,
        json!({"behavior": "deny", "message": "The user chose not to answer."})
    );
}

#[test]
fn leaving_the_only_question_to_the_chat_refuses_the_call() {
    let with_options = json!({"questions": [
        {"question": "Which database?", "options": [{"label": "Postgres"}]},
    ]});
    let (_, decision) = decide(with_options, &["reject"]);
    assert_eq!(
        decision,
        json!({"behavior": "deny", "message": "The user chose not to answer."})
    );

    let without_options = json!({"questions": [{"question": "Which database?"}]});
    let (_, decision) = decide(without_options, &["reject"]);
    assert_eq!(
        decision,
        json!({
            "behavior": "deny",
            "message": "Ask this question in your reply instead; the user will answer there.",
        })
    );
}

#[test]
fn dropping_a_later_question_stops_the_turn() {
    let mut bridge = opened();
    prompt(&mut bridge, 2, "ask me");
    let outs = bridge.on_harness(&can_use_tool(
        "ctl_q",
        "AskUserQuestion",
        two_questions(),
        json!([]),
    ));
    let (first, _) = permission_request(&outs[0]);
    let outs = bridge.on_session(chosen(first, "answer-0"));
    let (second, _) = permission_request(&outs[0]);
    let answer = bridge.on_session(Inbound::Response {
        id: wire::RequestId::Number(second),
        result: Ok(json!({"outcome": {"outcome": "cancelled"}})),
    });
    let decision = &claude(&answer[0])["response"]["response"];
    assert_eq!(decision["behavior"], "deny");
    assert_eq!(decision["interrupt"], true);
}

#[test]
fn a_call_with_no_questions_is_left_to_the_chat() {
    let mut bridge = opened();
    prompt(&mut bridge, 2, "ask me");
    let outs = bridge.on_harness(&can_use_tool(
        "ctl_q",
        "AskUserQuestion",
        json!({"questions": []}),
        json!([]),
    ));
    let (_, params) = permission_request(&outs[0]);
    assert_eq!(names(params), ["Answer in the chat"]);
}
