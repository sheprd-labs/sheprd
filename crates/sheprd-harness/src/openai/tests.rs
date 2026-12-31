#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{collections::BTreeSet, sync::atomic::AtomicBool};

use serde_json::{Value, json};

use super::{body, models, stream};
use crate::{Effort, Error, Event, Input, Item, Request, ToolSpec, Usage};

fn request<'a>(items: &'a [Item], tools: &'a [ToolSpec], effort: Option<Effort>) -> Request<'a> {
    Request {
        model: "gpt-test",
        instructions: "be brief",
        items,
        tools,
        effort,
    }
}

#[test]
fn a_request_is_unstored_streamed_and_replays_output_without_ids() {
    let items = vec![
        Item::User(vec![
            Input::Text("hi".into()),
            Input::Image {
                media_type: "image/png".into(),
                data: "AAAA".into(),
            },
        ]),
        Item::Output(json!({
            "type": "function_call", "id": "fc_1", "status": "completed",
            "call_id": "call_1", "name": "read_file", "arguments": "{}"
        })),
        Item::ToolOutput {
            call_id: "call_1".into(),
            output: "ok".into(),
        },
    ];
    let tools = [crate::tools::Tool::Read.spec()];
    let body = body::build(
        &request(&items, &tools, Some(Effort::High)),
        &BTreeSet::new(),
    );
    assert_eq!(body["store"], false);
    assert_eq!(body["stream"], true);
    assert_eq!(body["instructions"], "be brief");
    assert_eq!(body["reasoning"]["effort"], "high");
    assert_eq!(body["include"][0], "reasoning.encrypted_content");
    assert_eq!(body["tools"][0]["name"], "read_file");
    let input = body["input"].as_array().unwrap();
    assert_eq!(input[0]["content"][0]["type"], "input_text");
    assert_eq!(
        input[0]["content"][1]["image_url"],
        "data:image/png;base64,AAAA"
    );
    assert!(input[1].get("id").is_none());
    assert!(input[1].get("status").is_none());
    assert_eq!(input[1]["call_id"], "call_1");
    assert_eq!(input[2]["type"], "function_call_output");
}

#[test]
fn refused_optional_fields_are_left_out() {
    let dropped = BTreeSet::from(["include".to_owned(), "reasoning".to_owned()]);
    let body = body::build(&request(&[], &[], Some(Effort::Low)), &dropped);
    assert!(body.get("include").is_none());
    assert!(body.get("reasoning").is_none());
    assert!(body.get("tools").is_none());
}

fn read(text: &str) -> (Result<Usage, Error>, Vec<String>) {
    let mut seen = Vec::new();
    let result = stream::read(text.as_bytes(), &AtomicBool::new(false), &mut |event| {
        seen.push(match event {
            Event::Text(text) => format!("text:{text}"),
            Event::Thought(text) => format!("thought:{text}"),
            Event::Item(item) => format!("item:{}", item["type"].as_str().unwrap_or_default()),
        });
    });
    (result, seen)
}

fn sse(events: &[Value]) -> String {
    events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect()
}

#[test]
fn a_stream_yields_text_reasoning_items_and_usage() {
    let text = sse(&[
        json!({"type": "response.created"}),
        json!({"type": "response.reasoning_summary_part.added", "summary_index": 0}),
        json!({"type": "response.reasoning_summary_text.delta", "delta": "think"}),
        json!({"type": "response.reasoning_summary_part.added", "summary_index": 1}),
        json!({"type": "response.reasoning_summary_text.delta", "delta": "more"}),
        json!({"type": "response.output_item.done", "item": {"type": "reasoning"}}),
        json!({"type": "response.output_text.delta", "delta": "Hel"}),
        json!({"type": "response.output_text.delta", "delta": "lo"}),
        json!({"type": "response.output_item.done", "item": {"type": "message"}}),
        json!({"type": "response.completed", "response": {"usage": {
            "input_tokens": 10, "input_tokens_details": {"cached_tokens": 4},
            "output_tokens": 5, "output_tokens_details": {"reasoning_tokens": 2}
        }}}),
    ]);
    let (result, seen) = read(&text);
    assert_eq!(
        result.unwrap(),
        Usage {
            input: 10,
            cached: 4,
            output: 5,
            reasoning: 2
        }
    );
    assert_eq!(
        seen,
        [
            "thought:think",
            "thought:\n\n",
            "thought:more",
            "item:reasoning",
            "text:Hel",
            "text:lo",
            "item:message"
        ]
    );
}

#[test]
fn a_stream_that_stops_before_completing_is_interrupted() {
    let text = sse(&[json!({"type": "response.output_text.delta", "delta": "Hel"})]);
    assert!(matches!(read(&text).0, Err(Error::Interrupted)));
}

#[test]
fn a_plan_limit_mid_stream_is_reported_as_such() {
    let text = sse(&[json!({"type": "response.failed", "response": {"error": {
        "code": "subscription_sharing_usage_limit_exceeded", "message": "limit"
    }}})]);
    assert!(matches!(read(&text).0, Err(Error::UsageLimit)));
    let text = sse(&[json!({"type": "error", "code": "server_error", "message": "boom"})]);
    assert!(matches!(
        read(&text).0,
        Err(Error::Failed { message: Some(message), .. }) if message == "boom"
    ));
}

#[test]
fn a_cancelled_stream_stops() {
    let text = sse(&[json!({"type": "response.output_text.delta", "delta": "x"})]);
    let result = stream::read(text.as_bytes(), &AtomicBool::new(true), &mut |_| {});
    assert!(matches!(result, Err(Error::Cancelled)));
}

#[test]
fn listed_models_come_from_either_answer_shape() {
    let plan = json!({"models": [
        {"slug": "gpt-a", "display_name": "GPT A", "visibility": "list"},
        {"slug": "gpt-hidden", "visibility": "hide"},
    ]});
    let listed: Vec<_> = models(&plan).into_iter().map(|m| (m.id, m.name)).collect();
    assert_eq!(listed, [("gpt-a".to_owned(), "GPT A".to_owned())]);
    let api = json!({"data": [{"id": "gpt-b"}]});
    assert_eq!(models(&api)[0].id, "gpt-b");
}

#[test]
fn an_unsupported_capability_names_the_field_to_drop() {
    let error = Error::Status {
        status: 400,
        code: Some("subscription_sharing_unsupported_capability".into()),
        message: Some("include is not supported".into()),
    };
    assert_eq!(super::unsupported(&error).as_deref(), Some("include"));
}

#[cfg(unix)]
mod live {
    use std::sync::atomic::AtomicBool;

    use serde_json::json;
    use sheprd_credentials::Store;

    use super::sse;
    use crate::{Event, Input, Item, Model, Request, chatgpt::Account, openai::Responses};

    #[test]
    fn a_response_is_posted_with_the_bearer_and_read_as_a_stream() {
        let auth = crate::test_server::serve(|_| (500, "text/plain", String::new()));
        let dir = tempfile::tempdir().unwrap();
        let account = Account::at(dir.path().to_owned(), Store::File, &auth.base);
        account
            .seed(
                "access-1",
                Account::now() + 3600,
                "offline_access chatgpt.tokens.use.direct",
            )
            .unwrap();
        let api = crate::test_server::serve(|request| {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/responses");
            assert_eq!(request.header("authorization"), Some("Bearer access-1"));
            (
                200,
                "text/event-stream",
                sse(&[
                    json!({"type": "response.output_text.delta", "delta": "hi"}),
                    json!({"type": "response.completed", "response": {"usage": {}}}),
                ]),
            )
        });
        let responses = Responses::with_base(account, &api.base);
        let items = [Item::User(vec![Input::Text("hello".into())])];
        let mut text = String::new();
        responses
            .respond(
                &Request {
                    model: "gpt-test",
                    instructions: "",
                    items: &items,
                    tools: &[],
                    effort: None,
                },
                &AtomicBool::new(false),
                &mut |event| {
                    if let Event::Text(delta) = event {
                        text.push_str(delta);
                    }
                },
            )
            .unwrap();
        assert_eq!(text, "hi");
        let body: serde_json::Value =
            serde_json::from_str(&api.taken.lock().unwrap()[0].body).unwrap();
        assert_eq!(body["store"], false);
        assert_eq!(body["model"], "gpt-test");
    }
}
