//! What was said so far, in the order a model reads it back.

use serde_json::Value;

/// Part of what the person sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Text(String),
    /// A picture, base64-encoded.
    Image {
        media_type: String,
        data: String,
    },
}

/// One entry of a conversation.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A prompt from the person.
    User(Vec<Input>),
    /// Something the model produced (a message, its reasoning, a tool
    /// call), kept as the service sent it, so that reasoning and calls are
    /// replayed exactly on the next request.
    Output(Value),
    /// What a tool call returned.
    ToolOutput { call_id: String, output: String },
}

impl Item {
    /// A tool call this output item asks for: its call ID, tool name and
    /// arguments as JSON text.
    pub fn tool_call(&self) -> Option<(&str, &str, &str)> {
        let Self::Output(value) = self else {
            return None;
        };
        if value.get("type").and_then(Value::as_str) != Some("function_call") {
            return None;
        }
        Some((
            value.get("call_id")?.as_str()?,
            value.get("name")?.as_str()?,
            value
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or("{}"),
        ))
    }
}

/// A whole conversation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conversation {
    items: Vec<Item>,
}

impl Conversation {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn push(&mut self, item: Item) {
        self.items.push(item);
    }

    /// Drops everything after the first `len` items, such as a turn that
    /// was cancelled before its tool calls had answers.
    pub fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
    }

    /// Answers every tool call that has no output yet, so the next request is
    /// well formed after a turn stopped between a call and its result.
    pub fn close_calls(&mut self, output: &str) {
        let answered: Vec<String> = self
            .items
            .iter()
            .filter_map(|item| match item {
                Item::ToolOutput { call_id, .. } => Some(call_id.clone()),
                _ => None,
            })
            .collect();
        let missing: Vec<String> = self
            .items
            .iter()
            .filter_map(Item::tool_call)
            .map(|(id, _, _)| id.to_owned())
            .filter(|id| !answered.contains(id))
            .collect();
        for call_id in missing {
            self.items.push(Item::ToolOutput {
                call_id,
                output: output.to_owned(),
            });
        }
    }
}
