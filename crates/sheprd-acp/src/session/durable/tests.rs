use super::*;
use anyhow::Context;

/// A disk that takes nothing.
struct Broken;

impl TurnStore for Broken {
    fn load(&self) -> Result<Option<Snapshot>, Error> {
        Ok(None)
    }

    fn prepare(&self, _: &Snapshot) -> Result<store::Prepared, Error> {
        Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into())
    }

    fn replace_using(&self, _: &Snapshot, _: Option<store::Prepared>) -> Result<(), Error> {
        Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into())
    }
}

impl<R: FnMut(Update)> Session<R> {
    /// From now on no prompt can be saved.
    pub(in crate::session) fn break_turn_store(&mut self) {
        self.journal.store = Some(Box::new(Broken));
    }
}

#[test]
fn receipt_window_refreshes_without_duplicates() {
    let mut accepted = VecDeque::new();
    let first = CommandId::random();
    Journal::remember(&mut accepted, first);
    for _ in 1..HANDLED {
        Journal::remember(&mut accepted, CommandId::random());
    }
    let second = accepted[1];
    Journal::remember(&mut accepted, first);
    Journal::remember(&mut accepted, CommandId::random());
    assert_eq!(accepted.len(), HANDLED);
    assert!(accepted.contains(&first));
    assert!(!accepted.contains(&second));
}

#[test]
fn cli_reports_only_public_turn_metadata() {
    let id = CommandId::random();
    let state = Snapshot {
        version: 1,
        withdrawn: false,
        thread: ThreadId::random(),
        active: Some(Saved {
            origin: None,
            row: Queued {
                once: None,
                attachments: vec![sheprd_chat_protocol::Attachment {
                    path: "/private/chat.txt".into(),
                }],
                edit_token: Some(CommandId::random()),
                guest: None,
                held: false,
                id,
                steered: false,
                text: "private".into(),
            },
        }),
        accepted: VecDeque::from([id]),
        waiting: vec![],
        draft: None,
    };
    assert_eq!(
        summary(&state),
        [serde_json::json!({
            "id": id, "attachments": 1, "held": false, "dispatch_uncertain": true
        })]
    );
}

#[test]
fn staged_receipt_cannot_retire_a_dispatch_or_overwrite_a_late_change() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = FileStore {
        dir: dir.path().into(),
        thread: ThreadId::random(),
    };
    let id = CommandId::random();
    let mut state = Snapshot {
        version: 1,
        thread: store.thread,
        withdrawn: false,
        active: Some(Saved {
            origin: None,
            row: Queued {
                once: None,
                attachments: vec![],
                edit_token: None,
                guest: None,
                held: false,
                id,
                steered: false,
                text: "in flight".into(),
            },
        }),
        accepted: VecDeque::from([id]),
        waiting: vec![],
        draft: None,
    };
    store.replace(&state)?;
    let mut active = state.active.take().context("active")?;
    let ready = store.prepare(&state)?;
    let saved = store.load()?.context("committed")?;
    assert_eq!(saved.active.context("still running")?.row.id, id);
    active.row.held = true;
    state.waiting.push(active);
    store.replace_using(&state, Some(ready))?;
    assert!(store.load()?.context("interrupted")?.waiting[0].row.held);
    state.waiting.clear();
    let ready = store.prepare(&state)?;
    store.replace_using(&state, Some(ready))?;
    let saved = store.load()?.context("completed")?;
    assert!(saved.waiting.is_empty() && saved.active.is_none());
    assert_eq!(saved.accepted, state.accepted);
    Ok(())
}
