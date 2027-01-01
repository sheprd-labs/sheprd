//! A turn's events as ACP updates, and its permission questions as ACP
//! requests answered by the session.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};

use acp::v1 as wire;
use crossbeam_channel::{Sender, bounded};
use serde_json::{Value, json};
use sheprd_harness::{
    Event, Host, Permit, ToolRun, Usage,
    tools::{Kind, Outcome},
};

use crate::{
    harness::{Out, out},
    project::MAX_ENTRY_TEXT,
    rpc::{Inbound, Outbox},
};

const ALLOW: &str = "allow";
const ALWAYS: &str = "always";
const REJECT: &str = "reject";

/// Writes what [`out`] makes, as the agent's own message.
pub(super) fn emit(outbox: &Outbox, message: Out) {
    let value = match message {
        Out::Session(Inbound::Notification { method, params }) => {
            json!({"jsonrpc": "2.0", "method": method, "params": params})
        }
        Out::Session(Inbound::Request { id, method, params }) => {
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
        }
        Out::Session(Inbound::Response { id, result }) => match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        },
        Out::Session(Inbound::Closed(_)) | Out::Harness(_) => return,
    };
    // A session that stopped reading is gone; there is nobody to tell.
    let _ = outbox.send(&value);
}

/// Permission requests waiting for the session's answer.
#[derive(Clone, Default)]
pub(super) struct Pending {
    next: Arc<AtomicI64>,
    waiting: Arc<Mutex<HashMap<i64, Sender<Permit>>>>,
}

impl Pending {
    fn register(&self) -> (i64, crossbeam_channel::Receiver<Permit>) {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = bounded(1);
        self.lock().insert(id, sender);
        (id, receiver)
    }

    /// Hands the session's answer to the request it answers.
    pub(super) fn answer(&self, id: &wire::RequestId, result: &Result<Value, wire::Error>) {
        let wire::RequestId::Number(id) = id else {
            return;
        };
        let Some(sender) = self.lock().remove(id) else {
            return;
        };
        let permit = match out::selected(result).as_deref() {
            Some(ALLOW) => Permit::Once,
            Some(ALWAYS) => Permit::Always,
            Some(_) => Permit::Reject,
            None => Permit::Cancelled,
        };
        let _ = sender.send(permit);
    }

    pub(super) fn cancel_all(&self) {
        for (_, sender) in self.lock().drain() {
            let _ = sender.send(Permit::Cancelled);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<i64, Sender<Permit>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(super) struct AcpHost {
    outbox: Outbox,
    session: &'static str,
    pending: Pending,
    cancel: Arc<AtomicBool>,
}

impl AcpHost {
    pub(super) fn new(
        outbox: Outbox,
        session: &'static str,
        pending: Pending,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            outbox,
            session,
            pending,
            cancel,
        }
    }

    fn update(&self, update: wire::SessionUpdate) {
        // Nothing more shows once the person cancelled.
        if !self.cancel.load(Ordering::Acquire) {
            emit(&self.outbox, out::update(self.session, update));
        }
    }
}

impl Host for AcpHost {
    fn stream(&mut self, event: Event<'_>) {
        let (thought, text) = match event {
            Event::Text(text) => (false, text),
            Event::Thought(text) => (true, text),
            Event::Item(_) => return,
        };
        if !self.cancel.load(Ordering::Acquire) {
            emit(&self.outbox, out::chunk(self.session, thought, text, None));
        }
    }

    fn tool_started(&mut self, run: &ToolRun) {
        self.update(wire::SessionUpdate::ToolCall(started(run)));
    }

    fn permit(&mut self, run: &ToolRun) -> Permit {
        let (id, answer) = self.pending.register();
        let options = vec![
            wire::PermissionOption::new(ALLOW, "Allow", wire::PermissionOptionKind::AllowOnce),
            // A grant beyond this call is for a person to make.
            out::manual(wire::PermissionOption::new(
                ALWAYS,
                "Always allow",
                wire::PermissionOptionKind::AllowAlways,
            )),
            wire::PermissionOption::new(REJECT, "Reject", wire::PermissionOptionKind::RejectOnce),
        ];
        let mut fields = wire::ToolCallUpdateFields::new().title(Some(run.title.clone()));
        // The person sees all they allow: a whole command, or the text a
        // change outside the workspace proposes.
        if let Some(proposal) = proposal(run) {
            fields = fields.content(Some(proposal));
        }
        let request = wire::RequestPermissionRequest::new(
            self.session.to_owned(),
            wire::ToolCallUpdate::new(run.call_id.clone(), fields),
            options,
        );
        emit(
            &self.outbox,
            out::ask(id, "session/request_permission", &request),
        );
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Permit::Cancelled;
            }
            match answer.recv_timeout(Duration::from_millis(200)) {
                Ok(permit) => return permit,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    return Permit::Cancelled;
                }
            }
        }
    }

    fn tool_finished(&mut self, run: &ToolRun, outcome: &Outcome) {
        let status = if outcome.failed {
            wire::ToolCallStatus::Failed
        } else {
            wire::ToolCallStatus::Completed
        };
        let mut fields = wire::ToolCallUpdateFields::new().status(Some(status));
        // A change's diff already shows; other calls show what they returned.
        if run.change.is_none() || outcome.failed {
            fields = fields.content(Some(vec![out::text(&clip(&outcome.output))]));
        }
        self.update(wire::SessionUpdate::ToolCallUpdate(
            wire::ToolCallUpdate::new(run.call_id.clone(), fields),
        ));
    }

    fn usage(&mut self, _usage: Usage) {}
}

/// A call's card as it starts: its kind, input, and any change's diff.
pub(super) fn started(run: &ToolRun) -> wire::ToolCall {
    let kind = match run.tool.map(sheprd_harness::tools::Tool::kind) {
        Some(Kind::Read) => wire::ToolKind::Read,
        Some(Kind::Edit) => wire::ToolKind::Edit,
        Some(Kind::Search) => wire::ToolKind::Search,
        Some(Kind::Execute) => wire::ToolKind::Execute,
        None => wire::ToolKind::Other,
    };
    let mut call = wire::ToolCall::new(run.call_id.clone(), run.title.clone())
        .kind(kind)
        .status(wire::ToolCallStatus::InProgress)
        .raw_input(run.args.clone());
    if let Some(change) = &run.change {
        call = call
            .content(vec![wire::ToolCallContent::Diff(
                wire::Diff::new(change.path.clone(), change.new.clone())
                    .old_text(change.old.clone()),
            )])
            .locations(vec![wire::ToolCallLocation::new(change.path.clone())]);
    } else if let Some(proposal) = proposal(run) {
        call = call.content(proposal);
    } else if let Some(path) = run.args.get("path").and_then(Value::as_str) {
        call = call.locations(vec![wire::ToolCallLocation::new(path.to_owned())]);
    }
    call
}

/// What a call proposes, from its arguments alone: a shell call's whole
/// command, or the text of a change not yet worked out against its file,
/// as for one outside the workspace. Each text is a block of its own, so
/// none can crowd out another.
fn proposal(run: &ToolRun) -> Option<Vec<wire::ToolCallContent>> {
    use sheprd_harness::tools::Tool;
    let field = |key: &str| run.args.get(key).and_then(Value::as_str);
    let parts: Vec<(String, &str)> = match run.tool? {
        Tool::Shell => vec![(String::new(), field("command")?)],
        Tool::Write if run.change.is_none() => {
            vec![("Write this content:".to_owned(), field("content")?)]
        }
        Tool::Edit if run.change.is_none() => {
            let all = run.args.get("replace_all").and_then(Value::as_bool) == Some(true);
            let which = if all {
                "Replace every occurrence of:"
            } else {
                "Replace the only occurrence of:"
            };
            vec![
                (which.to_owned(), field("old_string")?),
                ("with:".to_owned(), field("new_string")?),
            ]
        }
        _ => return None,
    };
    Some(
        parts
            .into_iter()
            .map(|(label, text)| out::text(&block(&label, text)))
            .collect(),
    )
}

/// The largest character boundary of `text` at or below `limit`.
fn floor(text: &str, limit: usize) -> usize {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// The longest backtick run a fence is made longer than; past it the text
/// goes in an indented block, which nothing in it can close.
const FENCE_LIMIT: usize = 16;

/// `text` as a code block under `label`, which the text cannot close to pass
/// for more of the question. It is cut to a fixed budget first, so its
/// content never decides how much of it shows, and a note before the block
/// says when it was.
pub(super) fn block(label: &str, text: &str) -> String {
    // Indenting can make a text of only line breaks five times as long, so
    // a sixth leaves room for that, the label, the note, and the fences.
    let label = &label[..floor(label, MAX_ENTRY_TEXT / 8)];
    let room = MAX_ENTRY_TEXT / 6;
    let end = floor(text, room);
    let shown = &text[..end];
    let mut out = String::new();
    if !label.is_empty() {
        out.push_str(label);
        out.push('\n');
    }
    if end < text.len() {
        out.push_str("(Longer than shown: only the start is below.)\n");
    }
    let longest = shown.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    if longest < FENCE_LIMIT {
        let fence = "`".repeat(longest.max(2) + 1);
        out.push_str(&format!("{fence}\n{shown}\n{fence}"));
    } else {
        for line in shown.split('\n') {
            out.push_str("    ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn clip(text: &str) -> String {
    if text.len() <= MAX_ENTRY_TEXT {
        return text.to_owned();
    }
    let mut end = MAX_ENTRY_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}
