//! One turn: ask the model, run the tools it calls, and ask again until it
//! answers without calling any.

use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicBool, Ordering},
};

use serde_json::Value;

use crate::{
    Conversation, Effort, Error, Event, Item, Model, Request, Result, Usage,
    tools::{self, Change, Outcome, Tool, Workspace},
};

/// The most model requests one turn makes.
const MAX_STEPS: usize = 200;

/// How freely tools run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Ask before every change and command.
    #[default]
    Default,
    /// Change files in the workspace without asking; ask before commands.
    AcceptEdits,
    /// Only read and search, and end with a plan.
    Plan,
    /// Never ask.
    Bypass,
}

impl Mode {
    pub const ALL: [Self; 4] = [Self::Default, Self::AcceptEdits, Self::Plan, Self::Bypass];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::Plan => "plan",
            Self::Bypass => "bypassPermissions",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::AcceptEdits => "Accept edits",
            Self::Plan => "Plan",
            Self::Bypass => "Bypass permissions",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.id() == id)
    }

    fn offers(self, tool: Tool) -> bool {
        self != Self::Plan || tool.reads_only()
    }
}

/// The person's answer to a permission request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permit {
    Once,
    /// This call, and every later one of the same tool in the session.
    Always,
    Reject,
    /// The turn was cancelled while asking.
    Cancelled,
}

/// A tool call as the turn runs it.
#[derive(Clone, Debug)]
pub struct ToolRun {
    pub call_id: String,
    /// The tool, `None` when the model named one that does not exist.
    pub tool: Option<Tool>,
    pub name: String,
    pub args: Value,
    pub title: String,
    /// The change a write or edit makes.
    pub change: Option<Change>,
}

/// Where a turn reports what happens and asks for permission.
pub trait Host {
    /// More of the model's answer or reasoning. Never an [`Event::Item`].
    fn stream(&mut self, event: Event<'_>);
    fn tool_started(&mut self, run: &ToolRun);
    /// Asks whether `run` may go ahead.
    fn permit(&mut self, run: &ToolRun) -> Permit;
    fn tool_finished(&mut self, run: &ToolRun, outcome: &Outcome);
    fn usage(&mut self, usage: Usage);
}

/// Why a turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    EndTurn,
    MaxSteps,
    Cancelled,
}

/// What a turn runs with.
pub struct Turn<'a, M> {
    pub model: &'a M,
    pub model_id: &'a str,
    pub effort: Option<Effort>,
    pub instructions: &'a str,
    pub workspace: &'a Workspace,
    pub mode: Mode,
    /// Tools the person allowed for the rest of the session.
    pub allowed: &'a mut BTreeSet<Tool>,
    pub cancel: &'a AtomicBool,
}

impl<M: Model> Turn<'_, M> {
    /// Runs the turn on `conversation`, whose last item is the prompt.
    pub fn run(mut self, conversation: &mut Conversation, host: &mut impl Host) -> Result<Stop> {
        let specs: Vec<_> = Tool::ALL
            .into_iter()
            .filter(|tool| self.mode.offers(*tool))
            .map(Tool::spec)
            .collect();
        for _ in 0..MAX_STEPS {
            let mut produced = Vec::new();
            let request = Request {
                model: self.model_id,
                instructions: self.instructions,
                items: conversation.items(),
                tools: &specs,
                effort: self.effort,
            };
            let usage = self
                .model
                .respond(&request, self.cancel, &mut |event| match event {
                    Event::Item(item) => produced.push(Item::Output(item)),
                    other => host.stream(other),
                });
            let usage = match usage {
                Ok(usage) => usage,
                Err(Error::Cancelled) => return Ok(Stop::Cancelled),
                Err(error) => return Err(error),
            };
            host.usage(usage);
            let calls: Vec<(String, String, String)> = produced
                .iter()
                .filter_map(Item::tool_call)
                .map(|(id, name, args)| (id.to_owned(), name.to_owned(), args.to_owned()))
                .collect();
            for item in produced {
                conversation.push(item);
            }
            if calls.is_empty() {
                return Ok(Stop::EndTurn);
            }
            for (call_id, name, args) in calls {
                if self.cancel.load(Ordering::Acquire) {
                    conversation.close_calls("Cancelled by the person.");
                    return Ok(Stop::Cancelled);
                }
                let output = self.call(call_id.clone(), name, &args, host);
                conversation.push(Item::ToolOutput { call_id, output });
            }
        }
        Ok(Stop::MaxSteps)
    }

    /// Runs one call, asking first when it must, and returns what the model
    /// reads.
    fn call(&mut self, call_id: String, name: String, args: &str, host: &mut impl Host) -> String {
        let tool = Tool::parse(&name).filter(|tool| self.mode.offers(*tool));
        let args: Value = serde_json::from_str(args).unwrap_or(Value::Null);
        let mut run = ToolRun {
            call_id,
            title: tool.map_or_else(|| name.clone(), |t| tools::title(t, self.workspace, &args)),
            tool,
            name,
            args,
            change: None,
        };
        let Some(tool) = tool else {
            let outcome = Outcome::failed(format!("There is no tool named {}.", run.name));
            host.tool_started(&run);
            host.tool_finished(&run, &outcome);
            return outcome.output;
        };
        if !run.args.is_object() {
            let outcome = Outcome::failed("The arguments were not a JSON object.");
            host.tool_started(&run);
            host.tool_finished(&run, &outcome);
            return outcome.output;
        }
        match tools::plan_change(tool, self.workspace, &run.args) {
            Some(Ok(change)) => run.change = Some(change),
            Some(Err(outcome)) => {
                host.tool_started(&run);
                host.tool_finished(&run, &outcome);
                return outcome.output;
            }
            None => {}
        }
        host.tool_started(&run);
        if self.needs_permission(tool, &run) {
            match host.permit(&run) {
                Permit::Once => {}
                Permit::Always => {
                    self.allowed.insert(tool);
                }
                Permit::Reject => {
                    let outcome = Outcome::failed("The person declined this call.");
                    host.tool_finished(&run, &outcome);
                    return outcome.output;
                }
                Permit::Cancelled => {
                    let outcome = Outcome::failed("Cancelled by the person.");
                    host.tool_finished(&run, &outcome);
                    return outcome.output;
                }
            }
        }
        let outcome = tools::run(
            tool,
            self.workspace,
            &run.args,
            run.change.clone(),
            self.cancel,
        );
        host.tool_finished(&run, &outcome);
        outcome.output
    }

    fn needs_permission(&self, tool: Tool, run: &ToolRun) -> bool {
        if self.mode == Mode::Bypass {
            return false;
        }
        let outside = match &run.change {
            Some(change) => !change.inside,
            None => tools::path_of(self.workspace, &run.args)
                .is_some_and(|path| !self.workspace.contains(&path)),
        };
        if outside {
            // Anything outside the workspace, even a read, always asks,
            // whatever was allowed.
            return true;
        }
        if tool.reads_only() || self.allowed.contains(&tool) {
            return false;
        }
        !(self.mode == Mode::AcceptEdits && run.change.is_some())
    }
}

#[cfg(test)]
mod tests;
