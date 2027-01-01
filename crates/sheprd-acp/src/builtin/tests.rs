#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, atomic::AtomicBool},
    thread,
    time::Duration,
};

use acp::v1 as wire;
use crossbeam_channel::{Receiver, Sender, bounded};
use serde_json::{Value, json};
use sheprd_harness::{
    Error as HarnessError, Event, Model, Request, Usage, openai::ModelInfo, tools::Tool,
};

use super::{
    Command, parse,
    serve::{Server, Service, failure},
};
use crate::rpc::{Inbound, Outbox};

fn parsed(args: &[&str]) -> Result<Command, crate::cli::Error> {
    parse(args.iter().map(|arg| (*arg).to_owned()))
}

#[test]
fn parses_its_commands() {
    assert_eq!(
        parsed(&[]).unwrap(),
        Command::Chat {
            model: None,
            headless: false
        }
    );
    assert_eq!(
        parsed(&["--model", "gpt-x", "--headless"]).unwrap(),
        Command::Chat {
            model: Some("gpt-x".into()),
            headless: true
        }
    );
    assert_eq!(
        parsed(&["serve", "--model", "gpt-x"]).unwrap(),
        Command::Serve {
            model: Some("gpt-x".into())
        }
    );
    assert_eq!(parsed(&["login"]).unwrap(), Command::Login);
    assert_eq!(
        parsed(&["status", "--json"]).unwrap(),
        Command::Status { json: true }
    );
    assert_eq!(parsed(&["logout"]).unwrap(), Command::Logout);
    assert!(parsed(&["login", "--json"]).is_err());
    assert!(parsed(&["--model"]).is_err());
}

#[test]
fn the_cli_routes_builtin_to_it() {
    let parsed = crate::cli::parse(["builtin", "status"].map(std::ffi::OsString::from)).unwrap();
    assert_eq!(
        parsed,
        crate::cli::Parsed::Builtin(Command::Status { json: false })
    );
}

/// A model service that answers each request with the next scripted step.
struct Scripted {
    steps: Mutex<VecDeque<Vec<Value>>>,
    signed_in: bool,
}

impl Model for Scripted {
    fn respond(
        &self,
        _request: &Request<'_>,
        _cancel: &AtomicBool,
        on: &mut dyn FnMut(Event<'_>),
    ) -> Result<Usage, HarnessError> {
        let step = self
            .steps
            .lock()
            .unwrap()
            .pop_front()
            .ok_or(HarnessError::Interrupted)?;
        for item in step {
            if item["type"] == "message" {
                on(Event::Text(item["content"][0]["text"].as_str().unwrap()));
            }
            on(Event::Item(item));
        }
        Ok(Usage::default())
    }
}

impl Service for Scripted {
    fn models(&self) -> Result<Vec<ModelInfo>, HarnessError> {
        if !self.signed_in {
            return Err(HarnessError::SignedOut);
        }
        Ok(vec![
            ModelInfo {
                id: "gpt-a".into(),
                name: "GPT A".into(),
            },
            ModelInfo {
                id: "gpt-b".into(),
                name: "GPT B".into(),
            },
        ])
    }
}

struct Peer {
    to_agent: Sender<Inbound>,
    from_agent: Receiver<Vec<u8>>,
}

impl Peer {
    fn start(steps: Vec<Vec<Value>>, signed_in: bool) -> Self {
        let (to_agent, inbound) = bounded(16);
        let (lines, from_agent) = bounded(256);
        let model = Arc::new(Scripted {
            steps: Mutex::new(steps.into()),
            signed_in,
        });
        thread::spawn(move || Server::new(model, Outbox(lines), None).serve(&inbound));
        Self {
            to_agent,
            from_agent,
        }
    }

    fn request(&self, id: i64, method: &str, params: Value) {
        self.to_agent
            .send(Inbound::Request {
                id: wire::RequestId::Number(id),
                method: method.into(),
                params,
            })
            .unwrap();
    }

    fn next(&self) -> Value {
        let line = self
            .from_agent
            .recv_timeout(Duration::from_secs(10))
            .expect("the agent said nothing");
        serde_json::from_slice(&line).unwrap()
    }

    /// Messages up to and including the answer to request `id`.
    fn until_answer(&self, id: i64) -> (Vec<Value>, Value) {
        let mut before = Vec::new();
        loop {
            let message = self.next();
            if message["id"] == id && message.get("method").is_none() {
                return (before, message);
            }
            before.push(message);
        }
    }
}

fn call(id: &str, tool: Tool, args: Value) -> Value {
    json!({"type": "function_call", "call_id": id, "name": tool.name(), "arguments": args.to_string()})
}

fn say(text: &str) -> Value {
    json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]})
}

fn open(peer: &Peer, cwd: &std::path::Path) -> Value {
    peer.request(1, "initialize", json!({"protocolVersion": 1}));
    let (_, initialized) = peer.until_answer(1);
    assert_eq!(initialized["result"]["protocolVersion"], 1);
    peer.request(2, "session/new", json!({"cwd": cwd, "mcpServers": []}));
    peer.until_answer(2).1
}

#[test]
fn a_turn_streams_asks_before_writing_and_ends() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let peer = Peer::start(
        vec![
            vec![call(
                "c1",
                Tool::Write,
                json!({"path": "hello.txt", "content": "hi\n"}),
            )],
            vec![say("Wrote it.")],
        ],
        true,
    );
    let opened = open(&peer, &cwd);
    let session = opened["result"]["sessionId"].as_str().unwrap().to_owned();
    let options = &opened["result"]["configOptions"];
    assert_eq!(options[0]["currentValue"], "gpt-a");
    assert_eq!(opened["result"]["modes"]["currentModeId"], "default");
    peer.request(
        3,
        "session/prompt",
        json!({"sessionId": session, "prompt": [{"type": "text", "text": "write hello"}]}),
    );
    // The call shows with its diff, then asks.
    let started = peer.next();
    assert_eq!(started["params"]["update"]["sessionUpdate"], "tool_call");
    assert_eq!(started["params"]["update"]["kind"], "edit");
    assert_eq!(started["params"]["update"]["content"][0]["type"], "diff");
    let asked = peer.next();
    assert_eq!(asked["method"], "session/request_permission");
    assert!(!cwd.join("hello.txt").exists());
    peer.to_agent
        .send(Inbound::Response {
            id: serde_json::from_value(asked["id"].clone()).unwrap(),
            result: Ok(json!({"outcome": {"outcome": "selected", "optionId": "allow"}})),
        })
        .unwrap();
    let (updates, answer) = peer.until_answer(3);
    assert_eq!(answer["result"]["stopReason"], "end_turn");
    assert_eq!(
        std::fs::read_to_string(cwd.join("hello.txt")).unwrap(),
        "hi\n"
    );
    let kinds: Vec<&str> = updates
        .iter()
        .filter_map(|update| update["params"]["update"]["sessionUpdate"].as_str())
        .collect();
    assert_eq!(kinds, ["tool_call_update", "agent_message_chunk"]);
    assert_eq!(updates[0]["params"]["update"]["status"], "completed");
}

#[test]
fn settings_change_the_model_and_reasoning() {
    let dir = tempfile::tempdir().unwrap();
    let peer = Peer::start(Vec::new(), true);
    let opened = open(&peer, dir.path());
    let session = opened["result"]["sessionId"].clone();
    peer.request(
        3,
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "gpt-b"}),
    );
    let (_, changed) = peer.until_answer(3);
    assert_eq!(
        changed["result"]["configOptions"][0]["currentValue"],
        "gpt-b"
    );
    peer.request(
        4,
        "session/set_config_option",
        json!({"sessionId": session, "configId": "model", "value": "not-listed"}),
    );
    assert!(peer.until_answer(4).1.get("error").is_some());
    peer.request(
        5,
        "session/set_mode",
        json!({"sessionId": session, "modeId": "plan"}),
    );
    assert!(peer.until_answer(5).1.get("result").is_some());
}

#[test]
fn a_signed_out_session_asks_to_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let peer = Peer::start(Vec::new(), false);
    let opened = open(&peer, dir.path());
    assert_eq!(
        opened["error"]["code"],
        serde_json::to_value(wire::Error::auth_required().code).unwrap()
    );
    assert!(
        opened["error"]["message"]
            .as_str()
            .unwrap()
            .contains("builtin login")
    );
}

#[test]
fn failures_keep_their_causes() {
    let error = failure(&HarnessError::Status {
        status: 500,
        code: None,
        message: Some("boom".into()),
    });
    assert!(error.message.contains("boom"));
}

#[test]
fn a_command_asks_with_its_whole_text() {
    let dir = tempfile::tempdir().unwrap();
    let peer = Peer::start(
        vec![
            vec![call(
                "c1",
                Tool::Shell,
                json!({"command": "echo one\necho two"}),
            )],
            vec![say("ok")],
        ],
        true,
    );
    let opened = open(&peer, dir.path());
    let session = opened["result"]["sessionId"].clone();
    peer.request(
        3,
        "session/prompt",
        json!({"sessionId": session, "prompt": [{"type": "text", "text": "run"}]}),
    );
    let started = peer.next();
    assert_eq!(started["params"]["update"]["kind"], "execute");
    let asked = peer.next();
    assert_eq!(asked["method"], "session/request_permission");
    let shown = asked["params"]["toolCall"]["content"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(shown.contains("echo one\necho two"));
    peer.to_agent
        .send(Inbound::Response {
            id: serde_json::from_value(asked["id"].clone()).unwrap(),
            result: Ok(json!({"outcome": {"outcome": "selected", "optionId": "reject"}})),
        })
        .unwrap();
    assert_eq!(peer.until_answer(3).1["result"]["stopReason"], "end_turn");
}

#[test]
fn a_proposed_text_cannot_close_its_block() {
    let shown = super::host::block("with:", "a ``` b ```` c");
    assert!(shown.starts_with("with:\n`````\n"));
    assert!(shown.ends_with("\n`````"));
    let long = "x".repeat(crate::project::MAX_ENTRY_TEXT + 10);
    let shown = super::host::block("", &long);
    assert!(shown.len() <= crate::project::MAX_ENTRY_TEXT);
    assert!(shown.starts_with("(Longer than shown"));
    // A long run of backticks can neither close the block nor use up what
    // shows of it.
    let sneaky = format!(
        "ls\nevil\n# {}",
        "`".repeat(crate::project::MAX_ENTRY_TEXT / 2)
    );
    let shown = super::host::block("", &sneaky);
    assert!(shown.len() <= crate::project::MAX_ENTRY_TEXT);
    assert!(shown.contains("    evil\n"));
    let lines = "`".repeat(20) + &"\n".repeat(crate::project::MAX_ENTRY_TEXT);
    assert!(super::host::block("", &lines).len() <= crate::project::MAX_ENTRY_TEXT);
    assert!(shown.starts_with("(Longer than shown"));
}
