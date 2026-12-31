//! What the turn loop needs from a model service.

use std::sync::atomic::AtomicBool;

use serde_json::Value;

use crate::{Item, Result};

/// How hard a reasoning model thinks before it answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effort {
    Low,
    #[default]
    Medium,
    High,
}

impl Effort {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|effort| effort.as_str() == value)
    }
}

/// A tool as the model is told about it.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// The JSON Schema of its arguments.
    pub parameters: Value,
}

/// One request for the model's next step.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub model: &'a str,
    pub instructions: &'a str,
    pub items: &'a [Item],
    pub tools: &'a [ToolSpec],
    pub effort: Option<Effort>,
}

/// What the model streams while it answers.
#[derive(Debug, PartialEq)]
pub enum Event<'a> {
    /// More of its answer.
    Text(&'a str),
    /// More of its reasoning summary.
    Thought(&'a str),
    /// A finished output item: a message, reasoning, or a tool call. The loop
    /// keeps these as the conversation.
    Item(Value),
}

/// Tokens one response used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub reasoning: u64,
}

impl std::ops::AddAssign for Usage {
    fn add_assign(&mut self, other: Self) {
        self.input += other.input;
        self.cached += other.cached;
        self.output += other.output;
        self.reasoning += other.reasoning;
    }
}

/// A model service. The OpenAI Responses client is the real one; tests
/// script one, so the loop runs without a network.
pub trait Model {
    /// Streams the model's next step to `on` and returns what it used. Stops
    /// with [`crate::Error::Cancelled`] soon after `cancel` is set.
    fn respond(
        &self,
        request: &Request<'_>,
        cancel: &AtomicBool,
        on: &mut dyn FnMut(Event<'_>),
    ) -> Result<Usage>;
}
