//! Entry revisions and the origin of directives in each revision.

use crate::chat::prepared::interactions::InteractionOrigin;
use crate::chat::session::{STREAMING, Session};
use sheprd_chat_protocol::{Change, EntryId, EntryKind, ServerMessage, Status};
use std::collections::HashMap;

#[derive(Debug)]
pub(super) struct EntryRevision {
    pub(super) number: u64,
    origin: InteractionOrigin,
}

impl EntryRevision {
    pub(super) fn imported(number: u64) -> Self {
        Self {
            number,
            origin: InteractionOrigin::History,
        }
    }
}

impl Session {
    pub(in crate::chat) fn take_reactions_dirty(&mut self) -> bool {
        std::mem::take(&mut self.reactions_dirty)
    }

    /// Once the opening line is settled, streaming the body cannot
    /// change a badge. Check the text before applying the chunk.
    pub(super) fn affects_reactions(&self, message: &ServerMessage) -> bool {
        match message {
            ServerMessage::Snapshot { .. }
            | ServerMessage::DeltaSnapshot(_)
            | ServerMessage::History { .. }
            | ServerMessage::Outline { .. } => true,
            ServerMessage::Change { change, .. } => match change {
                Change::Append { id, .. } => {
                    self.transcript
                        .entry(*id)
                        .is_some_and(|entry| match &entry.kind {
                            EntryKind::Agent { text } => {
                                sheprd_chat_protocol::reaction::opening_pending(text)
                            }
                            EntryKind::User { .. } => true,
                            _ => false,
                        })
                }
                Change::Push { entry } => {
                    matches!(entry.kind, EntryKind::Agent { .. } | EntryKind::User { .. })
                }
                Change::Replace { .. } | Change::Truncate { .. } | Change::Brief { .. } => true,
                _ => false,
            },
            _ => false,
        }
    }

    /// Each entry with the revision it last changed at. A sub-agent's call
    /// lists its steps, so it changes with the latest of them too. The agent
    /// message a running turn still writes carries [`STREAMING`], so it is
    /// prepared and measured again once the turn ends.
    pub(crate) fn keys(&self) -> Vec<(EntryId, u64)> {
        let revision = |id: &EntryId| self.revisions.get(id).map_or(0, |r| r.number);
        let mut steps: HashMap<&str, u64> = HashMap::new();
        for entry in &self.transcript.entries {
            if let EntryKind::Tool(tool) = &entry.kind
                && let Some(parent) = &tool.parent
            {
                let latest = steps.entry(parent).or_default();
                *latest = (*latest).max(revision(&entry.id));
            }
        }
        let mut keys: Vec<(EntryId, u64)> = self
            .transcript
            .entries
            .iter()
            .map(|entry| {
                let own = revision(&entry.id);
                let steps = match &entry.kind {
                    EntryKind::Tool(tool) => steps.get(tool.call_id.as_str()).copied().unwrap_or(0),
                    _ => 0,
                };
                (entry.id, own.max(steps))
            })
            .collect();
        let writing = self.transcript.status == Status::Working;
        if writing
            && let Some(last) = self.transcript.entries.last()
            && matches!(last.kind, EntryKind::Agent { .. })
            && let Some((_, revision)) = keys.last_mut()
        {
            *revision |= STREAMING;
        }
        keys
    }

    /// Cached, full-snapshot and paged entries have no revision yet.
    pub(crate) fn interaction_origin(&self, id: EntryId) -> InteractionOrigin {
        self.revisions
            .get(&id)
            .map_or(InteractionOrigin::History, |r| r.origin.clone())
    }

    pub(super) fn interaction_origin_before(&self, change: &Change) -> InteractionOrigin {
        // ACP session/load replays past messages while the agent starts.
        if self.transcript.status == Status::Starting {
            return InteractionOrigin::History;
        }
        let id = match change {
            Change::Push { .. } => return InteractionOrigin::Live,
            Change::Replace { entry } => entry.id,
            Change::Append { id, .. } => *id,
            _ => return InteractionOrigin::History,
        };
        match self.interaction_origin(id) {
            live @ (InteractionOrigin::Live | InteractionOrigin::Resumed(_)) => live,
            InteractionOrigin::History => {
                match self.transcript.entry(id).map(|entry| &entry.kind) {
                    Some(EntryKind::Agent { text }) => InteractionOrigin::after_import(text),
                    _ => InteractionOrigin::Live,
                }
            }
        }
    }

    pub(super) fn touch(&mut self, change: &Change, origin: InteractionOrigin) {
        self.revision += 1;
        if let Change::RailTabWrite { tab } = change {
            self.tab_written = Some(tab.id.clone());
        }
        if self.affects_summary(change) {
            self.summary_revision += 1;
        }
        let id = match change {
            Change::Push { entry } | Change::Replace { entry } => entry.id,
            Change::Append { id, .. } => *id,
            Change::Truncate { .. } => {
                let entries = &self.transcript.entries;
                self.revisions
                    .retain(|id, _| entries.binary_search_by_key(id, |entry| entry.id).is_ok());
                return;
            }
            _ => return,
        };
        self.revisions.insert(
            id,
            EntryRevision {
                number: self.revision,
                origin,
            },
        );
    }

    fn affects_summary(&self, change: &Change) -> bool {
        match change {
            Change::Push { entry } | Change::Replace { entry } => {
                !matches!(entry.kind, EntryKind::Notice { .. })
            }
            Change::Append { id, .. } => self
                .transcript
                .entry(*id)
                .is_some_and(|entry| matches!(entry.kind, EntryKind::User { .. })),
            Change::Status { .. }
            | Change::Asleep { .. }
            | Change::PermissionAsked { .. }
            | Change::PermissionResolved { .. }
            | Change::Plan { .. }
            | Change::Turn { .. }
            | Change::Session { .. }
            | Change::Activity { .. } => true,
            _ => false,
        }
    }
}
