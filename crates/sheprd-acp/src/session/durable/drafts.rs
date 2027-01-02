//! Only the shared composer of a retained Moltis thread goes in its private
//! journal. A draft never becomes a Queued row, transcript entry or agent input.
//! Keep the editor even on an explicit clear so DraftSync can retire stale text.

use std::{
    collections::{HashSet, VecDeque},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sheprd_chat_protocol::{
    Agent, Change, CommandId, Draft, EditorId, NoticeLevel, Origin, Rejection, ServerMessage,
};
use uuid::Uuid;

use super::{Error, FileStore, HANDLED, Journal, Session, Snapshot, TurnStore, Update};
use crate::session::{ConnId, sign_in};

// Clients already batch typing. Bound a burst from any number of clients to
// one pending text and one background replacement, with no idle timer.
const BATCH: Duration = Duration::from_millis(120);
const CHECK_WRITE: Duration = Duration::from_millis(30);
type Receipts = Vec<(ConnId, CommandId)>;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Shared {
    binding: Uuid,
    draft: Draft,
    // Separate from turn receipts so typing cannot evict a prompt fence.
    edits: VecDeque<CommandId>,
}

struct Write {
    worker: JoinHandle<Result<Shared, Error>>,
    receipts: Receipts,
}

#[derive(Default)]
pub(super) struct Drafts {
    file: Option<FileStore>,
    exists: bool,
    // Preserve the last successful write even when this session cannot
    // display it, or when a later edit fails with storage unavailable.
    committed: Option<Shared>,
    editing: Option<Shared>,
    recover: bool,
    owner: Option<ConnId>,
    retire: Option<(CommandId, EditorId)>,
    due: Option<Instant>,
    pending: Receipts,
    writing: Option<Write>,
}

impl Drafts {
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn current(&self) -> Option<&Shared> {
        self.editing.as_ref().or(self.committed.as_ref())
    }

    pub(super) fn snapshot(&self, receipt: Option<CommandId>) -> Option<Shared> {
        let mut shared = self.current()?.clone();
        if let Some((id, editor)) = self.retire
            && Some(id) == receipt
            && editor == shared.draft.editor
        {
            shared.draft.text.clear();
        }
        Some(shared)
    }

    fn write(file: &FileStore, exists: bool, draft: Shared) -> Result<Shared, Error> {
        // Reuse the committed queue exactly, including uncertain dispatches.
        // In-memory recovery may already have converted these to held rows.
        let loaded = file.load()?;
        if exists && loaded.is_none() {
            // Never replace a lost queue with an empty snapshot.
            return Err(Error::Invalid);
        }
        let mut state = loaded.unwrap_or_else(|| Snapshot {
            version: 1,
            thread: file.thread,
            withdrawn: false,
            active: None,
            waiting: Vec::new(),
            accepted: VecDeque::new(),
            draft: None,
        });
        state.draft = Some(draft);
        file.replace(&state)?;
        state.draft.ok_or(Error::Invalid)
    }

    fn finish(&mut self) -> Option<(Receipts, Result<Shared, Error>)> {
        let Write { worker, receipts } = self.writing.take()?;
        Some((receipts, worker.join().unwrap_or(Err(Error::Invalid))))
    }

    fn flush(&mut self) -> Option<(Receipts, Result<Shared, Error>)> {
        if self.pending.is_empty() {
            return None;
        }
        let receipts = std::mem::take(&mut self.pending);
        let result = match (&self.file, self.editing.take()) {
            (Some(file), Some(shared)) => Self::write(file, self.exists, shared),
            _ => Err(Error::Invalid),
        };
        Some((receipts, result))
    }
}

impl Drop for Drafts {
    fn drop(&mut self) {
        // Also covers a closed input channel. Session still owns thread::Lock.
        let _ = self.finish();
        let _ = self.flush();
    }
}

impl<R: FnMut(Update)> Session<R> {
    pub(super) fn accepted_draft(&self, id: CommandId) -> bool {
        self.journal.drafts.current().is_some_and(|shared| {
            shared.edits.contains(&id) && self.draft_binding() == Some(shared.binding)
        })
    }

    fn draft_binding(&self) -> Option<Uuid> {
        self.draft_identity(false)
    }

    fn draft_identity(&self, legacy: bool) -> Option<Uuid> {
        if !cfg!(feature = "moltis")
            || self.config.harness != Some(Agent::Moltis)
            || self.transcript.read_only
            || self.temporary.deadline().is_some()
            || self.thread_lock.is_none()
            || !self.keep.as_ref()?.kept()
        {
            return None;
        }
        let thread = self.transcript.thread.as_ref()?;
        let segment = thread.current()?;
        if segment.agent != Agent::Moltis {
            return None;
        }
        let session = segment.session.as_deref()?;
        let profile = match std::env::var("SHEPRD_PROVIDER_PROFILE") {
            Err(std::env::VarError::NotPresent) => "sheprd".to_owned(),
            Ok(name) if matches!(name.as_str(), "sheprd" | "simple") => name,
            _ => return None,
        };
        // Segment count changes even when restarting the same native
        // session. Only use it to recognize journals written before this fix.
        let identity = if legacy {
            serde_json::to_vec(&(
                thread.id,
                thread.segments.len(),
                session,
                profile,
                &self.config.cwd,
            ))
        } else {
            serde_json::to_vec(&(thread.id, session, profile, &self.config.cwd))
        }
        .ok()?;
        Some(Uuid::new_v5(&Uuid::NAMESPACE_URL, &identity))
    }

    pub(super) fn stage_recovery(&mut self, draft: Option<Shared>) {
        self.journal.drafts.exists = true;
        let Some(mut shared) = draft else { return };
        if shared.edits.len() > HANDLED
            || shared.draft.editor == EditorId::default()
            || !Draft::fits(&shared.draft.text)
        {
            return;
        }
        let binding = self.draft_binding();
        if let Some(binding) = binding
            && binding != shared.binding
            && self.draft_identity(true) == Some(shared.binding)
        {
            shared.binding = binding;
        }
        let matches = binding == Some(shared.binding);
        self.journal.drafts.committed = Some(shared);
        if !matches {
            return;
        }
        // Until load succeeds, advertise no draft support. A fresh nil editor
        // would cause DraftSync to re-send a stale device copy over a clear.
        self.transcript.draft = None;
        self.journal.drafts.recover = true;
    }

    pub(in crate::session) fn recover_draft(&mut self, loaded: bool) {
        if !std::mem::take(&mut self.journal.drafts.recover) {
            return;
        }
        let Some(shared) = &self.journal.drafts.committed else {
            return;
        };
        if !loaded || self.draft_binding() != Some(shared.binding) {
            self.show_draft(String::new(), EditorId::default());
            return;
        }
        // Only after a successful session/load. Do not wake the agent, replay
        // a command or replace an edit made during startup.
        self.emit(Change::Draft {
            draft: shared.draft.clone(),
        });
    }

    pub(in crate::session) fn show_draft(&mut self, text: String, editor: EditorId) {
        let draft = Draft { text, editor };
        if self.transcript.draft.as_ref() != Some(&draft) {
            self.emit(Change::Draft { draft });
        }
    }

    pub(in crate::session) fn pending_draft_command(
        &mut self,
        conn: ConnId,
        id: CommandId,
    ) -> bool {
        let drafts = &mut self.journal.drafts;
        let Some(receipts) = drafts
            .writing
            .iter_mut()
            .map(|w| &mut w.receipts)
            .chain([&mut drafts.pending])
            .find(|batch| batch.iter().any(|(_, seen)| *seen == id))
        else {
            return false;
        };
        if receipts.contains(&(conn, id)) {
            return true;
        }
        if receipts.len() < HANDLED {
            receipts.push((conn, id));
        } else {
            // Do not cache a rejection against the original writer.
            self.send_to(
                conn,
                ServerMessage::Ack {
                    id,
                    rejected: Some(Rejection::NotReady),
                },
            );
        }
        true
    }

    pub(in crate::session) fn edit_draft(
        &mut self,
        conn: ConnId,
        id: CommandId,
        text: String,
        editor: EditorId,
    ) {
        if !Draft::fits(&text) {
            return self.ack(conn, id, Some(Rejection::PromptTooLong));
        }
        if self.config.harness == Some(Agent::Moltis)
            && (self.auth_runner.is_some()
                || self.transcript.auth.is_some()
                || !matches!(self.sign_in, sign_in::State::Idle))
        {
            return self.ack(conn, id, Some(Rejection::NotReady));
        }
        let binding = self.draft_binding();
        if binding.is_some()
            && (self.journal.blocked
                || editor == EditorId::default()
                || self.journal.drafts.pending.len() >= HANDLED)
        {
            return self.ack(conn, id, Some(Rejection::NotReady));
        }
        if !text.trim().is_empty() {
            self.wake();
        }
        self.show_draft(text, editor);
        self.journal.drafts.recover = false;
        let (Some(binding), Some(keep), Some(thread), Some(draft)) = (
            binding,
            &self.keep,
            &self.transcript.thread,
            &self.transcript.draft,
        ) else {
            return self.ack(conn, id, None);
        };
        let drafts = &mut self.journal.drafts;
        drafts.file.get_or_insert_with(|| FileStore {
            dir: keep.dir.clone(),
            thread: thread.id,
        });
        let mut edits = match drafts.editing.take() {
            Some(shared) if shared.binding == binding => shared.edits,
            _ => drafts
                .committed
                .as_ref()
                .filter(|s| s.binding == binding)
                .map(|s| s.edits.clone())
                .unwrap_or_default(),
        };
        Journal::remember(&mut edits, id);
        drafts.editing = Some(Shared {
            binding,
            draft: draft.clone(),
            edits,
        });
        drafts.owner = Some(conn);
        drafts.pending.push((conn, id));
        drafts.due.get_or_insert_with(|| Instant::now() + BATCH);
    }

    pub(in crate::session) fn submitted_draft(
        &self,
        conn: ConnId,
        text: &str,
        origin: Option<&Origin>,
    ) -> Option<EditorId> {
        // Plain Prompt has no editor token. The exact recovered text can
        // be submitted from any client until someone edits it. After that
        // only its live editor's connection can retire it.
        let drafts = &self.journal.drafts;
        let shared = drafts.current()?;
        (!drafts.recover
            && drafts.owner.is_none_or(|owner| owner == conn)
            && !text.is_empty()
            && shared.draft.text == text
            && self.transcript.draft.as_ref() == Some(&shared.draft)
            && origin.is_none_or(|o| !o.automated && o.guest.is_none())
            && self.draft_binding() == Some(shared.binding))
        .then_some(shared.draft.editor)
    }

    pub(in crate::session) fn retire_with_prompt(
        &mut self,
        id: CommandId,
        editor: Option<EditorId>,
    ) {
        self.journal.drafts.retire = editor.and_then(|editor| {
            let shared = self.journal.drafts.current()?;
            (self.draft_binding() == Some(shared.binding)
                && self.transcript.draft.as_ref() == Some(&shared.draft))
            .then_some((id, editor))
        });
    }

    pub(super) fn committed_draft(&mut self, shared: Option<Shared>, receipt: Option<CommandId>) {
        let drafts = &mut self.journal.drafts;
        drafts.committed = shared;
        drafts.editing = None;
        drafts.exists = true;
        drafts.due = None;
        let receipts = std::mem::take(&mut drafts.pending);
        let clear = drafts.retire.filter(|(id, _)| Some(*id) == receipt);
        for (conn, id) in receipts {
            self.ack(conn, id, None);
        }
        if let Some((_, editor)) = clear {
            self.show_draft(String::new(), editor);
        }
    }

    pub(in crate::session) fn draft_deadline(&self) -> Option<Instant> {
        self.journal.drafts.due
    }

    pub(in crate::session) fn tick_drafts(&mut self, now: Instant) {
        let drafts = &mut self.journal.drafts;
        if drafts.due.is_none_or(|due| now < due) {
            return;
        }
        if drafts
            .writing
            .as_ref()
            .is_some_and(|w| !w.worker.is_finished())
        {
            drafts.due = Some(now + CHECK_WRITE);
            return;
        }
        if drafts.writing.is_some() {
            self.finish_draft_write();
            let drafts = &mut self.journal.drafts;
            drafts.due = (!drafts.pending.is_empty()).then_some(now + BATCH);
            return;
        }
        drafts.due = None;
        if drafts.pending.is_empty() {
            return;
        }
        let receipts = std::mem::take(&mut drafts.pending);
        let (Some(file), Some(shared)) = (drafts.file.clone(), drafts.editing.clone()) else {
            return self.draft_receipts(receipts, Err(Error::Invalid));
        };
        let exists = drafts.exists;
        match thread::Builder::new()
            .name("shared-draft".into())
            .spawn(move || Drafts::write(&file, exists, shared))
        {
            Ok(worker) => {
                drafts.writing = Some(Write { worker, receipts });
                drafts.due = Some(now + CHECK_WRITE);
            }
            Err(error) => self.draft_receipts(receipts, Err(error.into())),
        }
    }

    pub(super) fn finish_draft_write(&mut self) {
        if let Some((receipts, result)) = self.journal.drafts.finish() {
            self.draft_receipts(receipts, result);
        }
    }

    pub(in crate::session) fn flush_drafts(&mut self) {
        self.finish_draft_write();
        if let Some((receipts, result)) = self.journal.drafts.flush() {
            self.draft_receipts(receipts, result);
        }
        self.journal.drafts.due = None;
    }

    fn draft_receipts(&mut self, receipts: Receipts, result: Result<Shared, Error>) {
        let drafts = &mut self.journal.drafts;
        if drafts.pending.is_empty() {
            drafts.editing = None;
        }
        let rejected = match result {
            Ok(shared) => {
                drafts.exists = true;
                drafts.committed = Some(shared);
                None
            }
            Err(error) => {
                if let Some(shared) = &mut drafts.editing {
                    let failed: HashSet<_> = receipts.iter().map(|(_, id)| *id).collect();
                    shared.edits.retain(|id| !failed.contains(id));
                } else {
                    // A concurrent submission matched the failed edit, not
                    // the older draft that has just become current again.
                    drafts.retire = None;
                    drafts.owner = None;
                }
                self.notice(
                    NoticeLevel::Warning,
                    "Could not save the shared draft. Keep a local copy before closing this chat."
                        .into(),
                );
                Some(match error {
                    Error::Full => Rejection::QueueFull,
                    _ => Rejection::NotReady,
                })
            }
        };
        for (conn, id) in receipts {
            self.ack(conn, id, rejected);
        }
    }
}
