#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    cell::RefCell,
    collections::{BTreeSet, VecDeque},
    fs,
    sync::atomic::AtomicBool,
};

use serde_json::{Value, json};

use super::{Host, Mode, Permit, Stop, ToolRun, Turn};
use crate::{
    Conversation, Error, Event, Input, Item, Model, Request, Result, Usage,
    tools::{Outcome, Tool, Workspace},
};

/// A model that answers each request with the next scripted step.
struct Scripted {
    steps: RefCell<VecDeque<Vec<Value>>>,
    /// The tools each request offered.
    offered: RefCell<Vec<Vec<&'static str>>>,
}

impl Scripted {
    fn new(steps: Vec<Vec<Value>>) -> Self {
        Self {
            steps: RefCell::new(steps.into()),
            offered: RefCell::default(),
        }
    }
}

impl Model for Scripted {
    fn respond(
        &self,
        request: &Request<'_>,
        _cancel: &AtomicBool,
        on: &mut dyn FnMut(Event<'_>),
    ) -> Result<Usage> {
        self.offered
            .borrow_mut()
            .push(request.tools.iter().map(|tool| tool.name).collect());
        let step = self
            .steps
            .borrow_mut()
            .pop_front()
            .ok_or(Error::Interrupted)?;
        for item in step {
            if item["type"] == "message" {
                on(Event::Text(item["content"][0]["text"].as_str().unwrap()));
            }
            on(Event::Item(item));
        }
        Ok(Usage {
            input: 1,
            ..Usage::default()
        })
    }
}

fn call(id: &str, tool: Tool, args: Value) -> Value {
    json!({"type": "function_call", "call_id": id, "name": tool.name(), "arguments": args.to_string()})
}

fn say(text: &str) -> Value {
    json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]})
}

#[derive(Default)]
struct Recorder {
    lines: Vec<String>,
    /// The old text of each change shown when asking.
    diffs: Vec<String>,
    answer: Option<Permit>,
    asked: usize,
}

impl Host for Recorder {
    fn stream(&mut self, event: Event<'_>) {
        if let Event::Text(text) = event {
            self.lines.push(format!("text {text}"));
        }
    }
    fn tool_started(&mut self, run: &ToolRun) {
        self.lines.push(format!("start {}", run.title));
    }
    fn permit(&mut self, run: &ToolRun) -> Permit {
        self.asked += 1;
        if let Some(change) = &run.change {
            self.diffs.push(change.old.clone().unwrap_or_default());
        }
        self.lines.push(format!("ask {}", run.title));
        self.answer.unwrap_or(Permit::Once)
    }
    fn tool_finished(&mut self, run: &ToolRun, outcome: &Outcome) {
        let state = if outcome.failed { "failed" } else { "done" };
        self.lines.push(format!("{state} {}", run.title));
    }
    fn usage(&mut self, _usage: Usage) {}
}

struct Setup {
    _dir: tempfile::TempDir,
    workspace: Workspace,
    allowed: BTreeSet<Tool>,
    cancel: AtomicBool,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::new(dir.path().canonicalize().unwrap());
    fs::write(workspace.root().join("a.txt"), "old\n").unwrap();
    Setup {
        _dir: dir,
        workspace,
        allowed: BTreeSet::new(),
        cancel: AtomicBool::new(false),
    }
}

fn turn<'a>(setup: &'a mut Setup, model: &'a Scripted, mode: Mode) -> Turn<'a, Scripted> {
    Turn {
        model,
        model_id: "gpt-test",
        effort: None,
        instructions: "",
        workspace: &setup.workspace,
        mode,
        allowed: &mut setup.allowed,
        cancel: &setup.cancel,
    }
}

fn prompt() -> Conversation {
    let mut conversation = Conversation::default();
    conversation.push(Item::User(vec![Input::Text("go".into())]));
    conversation
}

#[test]
fn runs_tools_until_the_model_answers() {
    let mut setup = setup();
    let model = Scripted::new(vec![
        vec![call("1", Tool::Read, json!({"path": "a.txt"}))],
        vec![say("It says old.")],
    ]);
    let mut host = Recorder::default();
    let mut conversation = prompt();
    let stop = turn(&mut setup, &model, Mode::Default)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(stop, Stop::EndTurn);
    assert_eq!(
        host.lines,
        ["start Read a.txt", "done Read a.txt", "text It says old."]
    );
    // Reads never ask.
    assert_eq!(host.asked, 0);
    let items = conversation.items();
    assert_eq!(items.len(), 4);
    assert!(
        matches!(&items[2], Item::ToolOutput { call_id, output } if call_id == "1" && output.contains("old"))
    );
}

#[test]
fn an_edit_asks_and_a_declined_one_changes_nothing() {
    let mut setup = setup();
    let model = Scripted::new(vec![
        vec![call(
            "1",
            Tool::Edit,
            json!({"path": "a.txt", "old_string": "old", "new_string": "new"}),
        )],
        vec![say("ok")],
    ]);
    let mut host = Recorder {
        answer: Some(Permit::Reject),
        ..Recorder::default()
    };
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::Default)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(host.asked, 1);
    assert!(host.lines.contains(&"failed Edit a.txt".to_owned()));
    assert_eq!(
        fs::read_to_string(setup.workspace.root().join("a.txt")).unwrap(),
        "old\n"
    );
}

#[test]
fn accept_edits_changes_files_but_still_asks_before_commands() {
    let mut setup = setup();
    let model = Scripted::new(vec![
        vec![
            call(
                "1",
                Tool::Edit,
                json!({"path": "a.txt", "old_string": "old", "new_string": "new"}),
            ),
            call("2", Tool::Shell, json!({"command": "true"})),
        ],
        vec![say("done")],
    ]);
    let mut host = Recorder::default();
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::AcceptEdits)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(host.asked, 1);
    assert!(host.lines.contains(&"ask `true`".to_owned()));
    assert_eq!(
        fs::read_to_string(setup.workspace.root().join("a.txt")).unwrap(),
        "new\n"
    );
}

#[test]
fn always_allowing_a_tool_stops_asking_except_outside_the_workspace() {
    let mut setup = setup();
    let outside = setup
        .workspace
        .root()
        .parent()
        .unwrap()
        .join("sheprd-outside-test.txt");
    let model = Scripted::new(vec![
        vec![call(
            "1",
            Tool::Write,
            json!({"path": "b.txt", "content": "b"}),
        )],
        vec![call(
            "2",
            Tool::Write,
            json!({"path": "c.txt", "content": "c"}),
        )],
        vec![call(
            "3",
            Tool::Write,
            json!({"path": outside.display().to_string(), "content": "x"}),
        )],
        vec![say("done")],
    ]);
    let mut host = Recorder {
        answer: Some(Permit::Always),
        ..Recorder::default()
    };
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::Default)
        .run(&mut conversation, &mut host)
        .unwrap();
    let _ = fs::remove_file(&outside);
    // Once for b.txt, not for c.txt, and again outside the workspace.
    assert_eq!(host.asked, 2);
    assert!(setup.allowed.contains(&Tool::Write));
}

#[test]
fn plan_mode_offers_only_tools_that_look() {
    let mut setup = setup();
    let model = Scripted::new(vec![
        vec![call(
            "1",
            Tool::Shell,
            json!({"command": "touch made-in-plan-mode"}),
        )],
        vec![say("plan")],
    ]);
    let mut host = Recorder::default();
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::Plan)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(
        model.offered.borrow()[0],
        ["read_file", "find_files", "search_files"]
    );
    assert_eq!(host.asked, 0);
    assert!(
        matches!(&conversation.items()[2], Item::ToolOutput { output, .. } if output.contains("no tool named"))
    );
    assert!(!setup.workspace.root().join("made-in-plan-mode").exists());
}

#[test]
fn a_cancelled_turn_answers_its_open_calls() {
    let mut setup = setup();
    setup.cancel = AtomicBool::new(true);
    let model = Scripted::new(vec![vec![call("1", Tool::Read, json!({"path": "a.txt"}))]]);
    let mut host = Recorder::default();
    let mut conversation = prompt();
    let stop = turn(&mut setup, &model, Mode::Default)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(stop, Stop::Cancelled);
    assert!(
        matches!(conversation.items().last(), Some(Item::ToolOutput { call_id, .. }) if call_id == "1")
    );
}

#[test]
fn bad_arguments_are_reported_to_the_model() {
    let mut setup = setup();
    let model = Scripted::new(vec![
        vec![
            json!({"type": "function_call", "call_id": "1", "name": "read_file", "arguments": "not json"}),
        ],
        vec![say("sorry")],
    ]);
    let mut host = Recorder::default();
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::Default)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert!(
        matches!(&conversation.items()[2], Item::ToolOutput { output, .. } if output.contains("not a JSON object"))
    );
}

#[test]
fn reading_outside_the_workspace_asks_even_in_accept_edits() {
    let mut setup = setup();
    let elsewhere = tempfile::tempdir().unwrap();
    let secret = elsewhere.path().join("secret.txt");
    fs::write(&secret, "s").unwrap();
    let model = Scripted::new(vec![
        vec![call(
            "1",
            Tool::Read,
            json!({"path": secret.display().to_string()}),
        )],
        vec![call(
            "2",
            Tool::Search,
            json!({"pattern": "s", "path": elsewhere.path().display().to_string()}),
        )],
        vec![say("done")],
    ]);
    let mut host = Recorder {
        answer: Some(Permit::Reject),
        ..Recorder::default()
    };
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::AcceptEdits)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(host.asked, 2);
    assert!(
        matches!(&conversation.items()[2], Item::ToolOutput { output, .. } if output.contains("declined"))
    );
}

#[cfg(unix)]
#[test]
fn a_link_in_the_workspace_does_not_skip_asking() {
    let mut setup = setup();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(elsewhere.path().join("t.txt"), "old\n").unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), setup.workspace.root().join("link")).unwrap();
    setup.allowed.insert(Tool::Edit);
    let model = Scripted::new(vec![
        vec![call(
            "1",
            Tool::Edit,
            json!({"path": "link/t.txt", "old_string": "old", "new_string": "new"}),
        )],
        vec![say("done")],
    ]);
    let mut host = Recorder {
        answer: Some(Permit::Reject),
        ..Recorder::default()
    };
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::AcceptEdits)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(host.asked, 1);
    assert_eq!(
        fs::read_to_string(elsewhere.path().join("t.txt")).unwrap(),
        "old\n"
    );
}

#[test]
fn an_edit_outside_asks_before_opening_the_file() {
    let mut setup = setup();
    let elsewhere = tempfile::tempdir().unwrap();
    let secret = elsewhere.path().join("secret.txt");
    fs::write(&secret, "token=abc\n").unwrap();
    let model = Scripted::new(vec![
        vec![call(
            "1",
            Tool::Edit,
            json!({"path": secret.display().to_string(), "old_string": "token=abc", "new_string": "x"}),
        )],
        vec![say("done")],
    ]);
    let mut host = Recorder {
        answer: Some(Permit::Reject),
        ..Recorder::default()
    };
    let mut conversation = prompt();
    turn(&mut setup, &model, Mode::AcceptEdits)
        .run(&mut conversation, &mut host)
        .unwrap();
    assert_eq!(host.asked, 1);
    assert!(
        host.lines
            .iter()
            .any(|line| line.starts_with("ask ") && line.contains("outside the workspace"))
    );
    let Item::ToolOutput { output, .. } = &conversation.items()[2] else {
        panic!("no output");
    };
    assert_eq!(output, "The person declined this call.");
    assert_eq!(fs::read_to_string(&secret).unwrap(), "token=abc\n");
}
