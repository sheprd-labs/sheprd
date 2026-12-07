//! Codex's skills as slash commands, and a `/skill` prompt invoking one.

use super::*;

fn listed(bridge: &mut Bridge, skills: Value) -> Vec<Out> {
    let ask = bridge.list_skills(false);
    let id = harness(&ask)["id"].clone();
    bridge.on_harness(&answer(
        &id,
        json!({"data": [
            {"cwd": "/elsewhere", "skills": [], "errors": []},
            {"cwd": "/work", "skills": skills, "errors": []},
        ]}),
    ))
}

fn skill(name: &str, enabled: bool) -> Value {
    json!({
        "name": name,
        "description": format!("The {name} skill."),
        "path": format!("/work/.agents/skills/{name}/SKILL.md"),
        "scope": "repo",
        "enabled": enabled,
    })
}

fn names(out: &Out) -> Vec<String> {
    let update = update(out);
    assert_eq!(update["sessionUpdate"], "available_commands_update");
    update["availableCommands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| command["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn enabled_skills_of_the_threads_folder_become_slash_commands() {
    let mut bridge = opened();
    let mut short = skill("ship-stack", true);
    short["interface"] = json!({"displayName": "Ship", "shortDescription": "Ship a plan as PRs"});
    let outs = listed(
        &mut bridge,
        json!([
            skill("independent-review", true),
            short,
            skill("off", false),
            skill("two words", true),
            skill("independent-review", true),
            {"name": "no-path", "enabled": true},
        ]),
    );
    assert_eq!(outs.len(), 1);
    assert_eq!(names(&outs[0]), ["independent-review", "ship-stack"]);
    let commands = &update(&outs[0])["availableCommands"];
    assert_eq!(commands[0]["description"], "The independent-review skill.");
    // A skill's short description reads better in a one-line menu.
    assert_eq!(commands[1]["description"], "Ship a plan as PRs");
}

#[test]
fn a_prompt_naming_a_skill_invokes_it_with_room_for_more() {
    let mut bridge = opened();
    listed(&mut bridge, json!([skill("ship-stack", true)]));
    let send = |bridge: &mut Bridge, id: i64, text: &str| {
        let outs = bridge.on_session(request(
            id,
            "session/prompt",
            json!({"sessionId": THREAD, "prompt": [{"type": "text", "text": text}]}),
        ));
        let start = harness(&outs[0]).clone();
        assert_eq!(start["method"], "turn/start");
        // Each turn ends before the next prompt.
        bridge.on_harness(&answer(
            &start["id"],
            json!({"turn": {"id": format!("t{id}")}}),
        ));
        notify(
            bridge,
            "turn/completed",
            json!({"threadId": THREAD, "turn": {"id": format!("t{id}"), "status": "completed"}}),
        );
        start["params"]["input"].clone()
    };
    let input = send(&mut bridge, 2, "/ship-stack https://github.com/o/r/pull/7");
    assert_eq!(
        input[0]["text"],
        "$ship-stack https://github.com/o/r/pull/7"
    );
    assert_eq!(
        input[1],
        json!({"type": "skill", "name": "ship-stack",
            "path": "/work/.agents/skills/ship-stack/SKILL.md"})
    );
    let input = send(&mut bridge, 3, "/ship-stack");
    assert_eq!(input[0]["text"], "$ship-stack");
    assert_eq!(input.as_array().unwrap().len(), 2);
    // Neither another command nor a longer word is the skill.
    for text in [
        "/ship-stacks now",
        "/help",
        "ship-stack",
        "please /ship-stack",
    ] {
        let input = send(&mut bridge, 4, text);
        assert_eq!(input[0]["text"], text);
        assert_eq!(input.as_array().unwrap().len(), 1, "{text}");
    }
}

#[test]
fn a_changed_skill_file_lists_them_again_from_disk() {
    let mut bridge = opened();
    let outs = notify(&mut bridge, "skills/changed", json!({}));
    let ask = harness(&outs[0]);
    assert_eq!(ask["method"], "skills/list");
    assert_eq!(ask["params"]["forceReload"], true);
    let outs = bridge.on_harness(&answer(
        &ask["id"],
        json!({"data": [{"cwd": "/work", "skills": [skill("new-one", true)]}]}),
    ));
    assert_eq!(names(&outs[0]), ["new-one"]);
}

#[test]
fn a_codex_without_skills_keeps_the_menu_as_it_was() {
    let mut bridge = opened();
    let ask = bridge.list_skills(false);
    let id = harness(&ask)["id"].clone();
    let refused = json!({"id": id, "error": {"code": -32601, "message": "unknown method"}});
    assert!(bridge.on_harness(&refused).is_empty());
    assert!(
        listed(&mut bridge, json!(null)).len() == 1,
        "an empty list still clears it"
    );
}

#[test]
fn a_skill_after_sheprds_context_note_is_still_invoked() {
    let mut bridge = opened();
    listed(&mut bridge, json!([skill("ship-stack", true)]));
    let outs = bridge.on_session(request(
        2,
        "session/prompt",
        json!({"sessionId": THREAD, "prompt": [
            {"type": "text", "text": "<sheprd device=\"desktop\">A note.</sheprd>"},
            {"type": "text", "text": "/ship-stack the plan"},
        ]}),
    ));
    let input = harness(&outs[0])["params"]["input"].clone();
    assert_eq!(
        input[0]["text"],
        "<sheprd device=\"desktop\">A note.</sheprd>"
    );
    assert_eq!(input[1]["text"], "$ship-stack the plan");
    assert_eq!(input[2]["type"], "skill");
    assert_eq!(input[2]["name"], "ship-stack");
}

#[test]
fn a_steered_prompt_naming_a_skill_invokes_it() {
    let mut bridge = opened();
    listed(&mut bridge, json!([skill("ship-stack", true)]));
    prompt(&mut bridge, 2);
    let outs = bridge.on_session(request(
        3,
        steer::METHOD,
        json!({"sessionId": THREAD, "id": "6f0c1a52-6a43-4e0e-9d55-2a3b8f1c0d11",
            "prompt": [{"type": "text", "text": "/ship-stack now"}]}),
    ));
    let call = harness(&outs[0]);
    assert_eq!(call["method"], "turn/steer");
    assert_eq!(call["params"]["input"][0]["text"], "$ship-stack now");
    assert_eq!(call["params"]["input"][1]["type"], "skill");
}
