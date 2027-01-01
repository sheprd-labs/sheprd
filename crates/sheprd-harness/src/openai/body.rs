//! A Responses API request body.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::{Input, Item, Request};

/// Fields the request works without, dropped when the service refuses them.
pub(super) const OPTIONAL: &[&str] = &["include", "reasoning", "parallel_tool_calls"];

pub(super) fn optional(field: &str) -> bool {
    OPTIONAL.contains(&field)
}

pub(super) fn build(request: &Request<'_>, dropped: &BTreeSet<String>) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), request.model.into());
    body.insert("instructions".into(), request.instructions.into());
    body.insert(
        "input".into(),
        request.items.iter().map(item).collect::<Vec<_>>().into(),
    );
    body.insert("store".into(), false.into());
    body.insert("stream".into(), true.into());
    if !request.tools.is_empty() {
        let tools: Vec<Value> = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                    "strict": false,
                })
            })
            .collect();
        body.insert("tools".into(), tools.into());
        body.insert("tool_choice".into(), "auto".into());
        body.insert("parallel_tool_calls".into(), true.into());
    }
    if let Some(effort) = request.effort {
        body.insert(
            "reasoning".into(),
            json!({"effort": effort.as_str(), "summary": "auto"}),
        );
        // Nothing is stored, so reasoning comes back encrypted to be sent
        // again with the next request.
        body.insert("include".into(), json!(["reasoning.encrypted_content"]));
    }
    for field in dropped {
        body.remove(field);
    }
    Value::Object(body)
}

fn item(item: &Item) -> Value {
    match item {
        Item::User(inputs) => {
            let content: Vec<Value> = inputs
                .iter()
                .map(|input| match input {
                    Input::Text(text) => json!({"type": "input_text", "text": text}),
                    Input::Image { media_type, data } => json!({
                        "type": "input_image",
                        "image_url": format!("data:{media_type};base64,{data}"),
                    }),
                })
                .collect();
            json!({"type": "message", "role": "user", "content": content})
        }
        Item::Output(value) => replayed(value),
        Item::ToolOutput { call_id, output } => json!({
            "type": "function_call_output",
            "call_id": call_id,
            "output": output,
        }),
    }
}

/// An output item as sent back: without its `id`, which names a stored item
/// and nothing is stored, and without the `status` a request does not take.
fn replayed(value: &Value) -> Value {
    let mut value = value.clone();
    if let Value::Object(fields) = &mut value {
        fields.remove("id");
        fields.remove("status");
    }
    value
}
