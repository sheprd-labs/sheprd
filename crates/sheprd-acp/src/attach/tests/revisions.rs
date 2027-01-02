use sheprd_chat_protocol::{Activity, ActivityKind, ActivityState, Change, REVISION, Transcript};

use super::*;

/// The client's own end: reading what it is sent, and its writer, which
/// keeps it attached while held.
fn attached(fixture: &Fixture, revision: u32, since: Cursor) -> (Reader, Writer, Attach) {
    let (reader, mut writer) = connect(fixture);
    greet(&mut writer, VERSION, revision, Some(since));
    let Input::Attach(attach) = fixture.inputs.recv_timeout(WAIT).unwrap() else {
        panic!("expected attach");
    };
    (reader, writer, attach)
}

fn activity() -> Change {
    Change::Activity {
        activity: Activity {
            call_id: "task".to_owned(),
            detail: None,
            finished_ms: None,
            hidden_steps: Vec::new(),
            kind: ActivityKind::Subagent,
            label: "Review the reducer tests".to_owned(),
            started_ms: 1_000,
            state: ActivityState::Running,
            stoppable: false,
        },
    }
}

fn snapshot(cursor: Cursor) -> ServerMessage {
    let mut transcript = Transcript::new("Claude");
    transcript.clients = 1;
    ServerMessage::Snapshot {
        cursor,
        transcript: Box::new(transcript),
    }
}

#[test]
fn private_notes_require_a_capable_owner_view_for_reading_and_pinning() {
    for (client, revision, private_notes, visible) in [
        (ClientKind::Gui, REVISION, false, true),
        (ClientKind::Gui, 25, true, false),
        (ClientKind::Gui, 24, true, false),
        (ClientKind::Gui, 23, true, false),
        (ClientKind::Gui, 22, true, false),
        (ClientKind::RemoteInbox, 15, true, true),
        (ClientKind::RemoteInbox, 15, false, false),
        (ClientKind::Remote, REVISION, true, false),
        (ClientKind::Cli, REVISION, true, false),
        (ClientKind::Other, REVISION, true, false),
    ] {
        let fixture = server();
        let (mut reader, mut writer) = connect(&fixture);
        write_frame(
            &mut writer,
            &ClientMessage::Hello {
                client,
                revision,
                private_notes,
                time_limits: false,
                version: VERSION,
                since: None,
                drafts: false,
                auth: false,
                initial_tail: 0,
                lazy_media: false,
                viewed: false,
                reports: false,
                roles: false,
            },
        )
        .unwrap();
        let Input::Attach(attach) = fixture.inputs.recv_timeout(WAIT).unwrap() else {
            panic!("expected attach");
        };
        let note = CommandId::random();
        let mut transcript = Transcript::new("Claude");
        let limit = sheprd_chat_protocol::time_limit::TimeLimit {
            ends_ms: 9_000,
            reached: false,
        };
        transcript.time_limit = Some(limit);
        transcript
            .private_notes
            .push(sheprd_chat_protocol::PrivateNote {
                id: note,
                from: EndpointId::random().chat_target(),
                thread: None,
                agent: None,
                after: None,
                posted_ms: 1,
                text: "Private".into(),
                pinned: false,
            });
        let cursor = Cursor::new_epoch();
        if attach.delta {
            attach
                .outbox
                .try_send(ServerMessage::DeltaSnapshot(Box::new(
                    sheprd_chat_protocol::DeltaSnapshot {
                        cursor: Cursor { seq: 1, ..cursor },
                        base_seq: 0,
                        truncated_before: None,
                        entries: vec![],
                        meta: transcript.meta(),
                    },
                )))
                .unwrap();
            let Some(ServerMessage::DeltaSnapshot(delta)) = read_frame(&mut reader).unwrap() else {
                panic!("expected delta");
            };
            assert_eq!(!delta.meta.private_notes.is_empty(), visible);
        }
        attach
            .outbox
            .try_send(ServerMessage::Snapshot {
                cursor,
                transcript: Box::new(transcript),
            })
            .unwrap();
        let Some(ServerMessage::Snapshot { transcript, .. }) = read_frame(&mut reader).unwrap()
        else {
            panic!("expected snapshot");
        };
        assert_eq!(!transcript.private_notes.is_empty(), visible);
        assert_eq!(transcript.time_limit, (revision >= 24).then_some(limit));
        let id = CommandId::random();
        write_frame(
            &mut writer,
            &ClientMessage::Command {
                command: Command::PinPrivateNote {
                    id: note,
                    pinned: true,
                },
                id,
            },
        )
        .unwrap();
        match fixture.inputs.recv_timeout(WAIT).unwrap() {
            Input::Command {
                command: Command::PinPrivateNote { .. },
                ..
            } if visible => {}
            Input::Unsupported { id: rejected, .. } if !visible => assert_eq!(id, rejected),
            _ => panic!("unexpected pin outcome for {client:?}"),
        }
    }
}

#[test]
fn an_older_client_starts_from_a_snapshot_and_never_sees_an_activity() {
    let fixture = server();
    let since = Cursor::new_epoch();
    let (mut reader, _writer, attach) = attached(&fixture, 0, since);
    assert_eq!(
        attach.since, None,
        "an older client resumes from a snapshot"
    );
    attach.outbox.try_send(snapshot(since)).unwrap();
    let cursor = Cursor { seq: 1, ..since };
    attach
        .outbox
        .try_send(ServerMessage::Change {
            change: activity(),
            cursor,
        })
        .unwrap();
    assert!(matches!(
        read_frame::<_, ServerMessage>(&mut reader).unwrap(),
        Some(ServerMessage::Snapshot { .. })
    ));
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut reader).unwrap(),
        Some(ServerMessage::Change {
            change: Change::Clients { count: 1 },
            cursor,
        })
    );
}

#[test]
fn a_current_client_resumes_and_sees_activities() {
    let fixture = server();
    let since = Cursor::new_epoch();
    let (mut reader, _writer, attach) = attached(&fixture, REVISION, since);
    assert_eq!(attach.since, Some(since));
    assert!(attach.delta);
    let message = ServerMessage::Change {
        change: activity(),
        cursor: Cursor { seq: 1, ..since },
    };
    attach.outbox.try_send(message.clone()).unwrap();
    assert_eq!(
        read_frame::<_, ServerMessage>(&mut reader).unwrap(),
        Some(message)
    );
}

#[test]
fn a_revision_eleven_client_disables_delta_snapshot_and_resumes_with_snapshot() {
    let fixture = server();
    let since = Cursor::new_epoch();
    let (_reader, _writer, attach) = attached(&fixture, 11, since);
    assert!(!attach.delta);
    assert_eq!(attach.since, None);
}
