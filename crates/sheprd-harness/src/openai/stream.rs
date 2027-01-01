//! A streamed response, as the loop's events.

use std::{
    io::BufRead,
    sync::atomic::{AtomicBool, Ordering},
};

use serde_json::Value;

use crate::{Error, Event, Result, Usage, sse::Events};

/// Reads the stream to its end. Only `response.completed` counts as
/// success; a stream that stops before it was interrupted.
pub(super) fn read(
    reader: impl BufRead,
    cancel: &AtomicBool,
    on: &mut dyn FnMut(Event<'_>),
) -> Result<Usage> {
    let mut events = Events::new(reader);
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        let Some(event) = events.next_event()? else {
            return Err(Error::Interrupted);
        };
        if event.data == "[DONE]" {
            return Err(Error::Interrupted);
        }
        let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
            continue;
        };
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .or(event.name.as_deref())
            .unwrap_or_default()
            .to_owned();
        if let Some(usage) = handle(&kind, value, on)? {
            return Ok(usage);
        }
    }
}

/// Acts on one event; `Some` once the response is complete.
fn handle(kind: &str, mut value: Value, on: &mut dyn FnMut(Event<'_>)) -> Result<Option<Usage>> {
    let text = |value: &Value| {
        value
            .get("delta")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    match kind {
        "response.output_text.delta" => {
            if let Some(delta) = text(&value) {
                on(Event::Text(&delta));
            }
        }
        "response.reasoning_summary_text.delta" => {
            if let Some(delta) = text(&value) {
                on(Event::Thought(&delta));
            }
        }
        // Paragraphs of a reasoning summary arrive as separate parts.
        "response.reasoning_summary_part.added"
            if value["summary_index"]
                .as_u64()
                .is_some_and(|index| index > 0) =>
        {
            on(Event::Thought("\n\n"));
        }
        "response.output_item.done" => {
            if let Some(item) = value.get_mut("item").map(Value::take) {
                on(Event::Item(item));
            }
        }
        "response.completed" => return Ok(Some(usage(&value["response"]["usage"]))),
        "response.failed" => return Err(failed(&value["response"]["error"])),
        "response.incomplete" => {
            let reason = value["response"]["incomplete_details"]["reason"]
                .as_str()
                .map(str::to_owned);
            return Err(Error::Failed {
                code: Some("incomplete".into()),
                message: reason.map(|reason| format!("the reply stopped early ({reason})")),
            });
        }
        "error" => {
            let error = value.get("error").unwrap_or(&value);
            return Err(failed(error));
        }
        _ => {}
    }
    Ok(None)
}

fn failed(error: &Value) -> Error {
    let text = |key: &str| error.get(key).and_then(Value::as_str).map(str::to_owned);
    let code = text("code");
    if code.as_deref() == Some("subscription_sharing_usage_limit_exceeded") {
        return Error::UsageLimit;
    }
    Error::Failed {
        code,
        message: text("message"),
    }
}

fn usage(value: &Value) -> Usage {
    let number = |value: &Value| value.as_u64().unwrap_or_default();
    Usage {
        input: number(&value["input_tokens"]),
        cached: number(&value["input_tokens_details"]["cached_tokens"]),
        output: number(&value["output_tokens"]),
        reasoning: number(&value["output_tokens_details"]["reasoning_tokens"]),
    }
}
