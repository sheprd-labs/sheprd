#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

fn events(text: &str) -> Vec<SseEvent> {
    let mut reader = Events::new(text.as_bytes());
    let mut all = Vec::new();
    while let Some(event) = reader.next_event().unwrap() {
        all.push(event);
    }
    all
}

#[test]
fn reads_named_events_and_joins_data_lines() {
    let all = events("event: a\ndata: {\"x\":1}\n\n: comment\n\ndata: one\ndata: two\n\n");
    assert_eq!(
        all,
        vec![
            SseEvent {
                name: Some("a".into()),
                data: "{\"x\":1}".into()
            },
            SseEvent {
                name: None,
                data: "one\ntwo".into()
            },
        ]
    );
}

#[test]
fn keeps_a_final_event_without_a_blank_line_and_handles_crlf() {
    let all = events("event: done\r\ndata: x\r\n");
    assert_eq!(
        all,
        vec![SseEvent {
            name: Some("done".into()),
            data: "x".into()
        }]
    );
}

#[test]
fn empty_stream_has_no_events() {
    assert!(events("\n\n").is_empty());
}
