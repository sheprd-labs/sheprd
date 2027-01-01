//! A reconnect sends pending commands before it learns the worker's epoch.
//! Moltis can now point at a different account, even with the same model
//! name. Neither prompts nor answers to old permission IDs can cross that gap.
use super::{ClientMessage, CommandId, Error, Rejection, Result, SENDS, Session};

impl Session {
    /// If the link closed between rendering Send and trying to queue the
    /// command, report failure immediately so the composer retains its draft.
    pub(in crate::chat) fn delivery(
        &mut self,
        id: CommandId,
        result: Result<()>,
    ) -> Result<CommandId> {
        let Err(error) = result else {
            return Ok(id);
        };
        if self.pending.last().is_some_and(|p| p.id == id && p.bound) {
            self.pending.pop();
            return Err(error);
        }
        match error {
            Error::NotAttached => Ok(id),
            other => Err(other),
        }
    }

    /// Other agents retain their existing bounded replay with command IDs.
    pub(crate) fn resend(&mut self) -> Vec<ClientMessage> {
        let mut dropped = Vec::new();
        self.pending.retain(|pending| {
            let reason = if pending.bound {
                Rejection::AgentUnavailable
            } else if pending.sends >= SENDS {
                Rejection::Unsupported
            } else {
                return true;
            };
            dropped.push((pending.id, reason));
            false
        });
        for (id, reason) in dropped {
            self.rejection = Some(reason);
            self.record_ack(id, Some(reason));
        }
        self.pending
            .iter()
            .map(|pending| ClientMessage::Command {
                command: pending.command.clone(),
                id: pending.id,
            })
            .collect()
    }
}
