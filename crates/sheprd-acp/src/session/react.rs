//! Reactions the person picks on the agent's latest reply.

use super::{Session, Update};
use sheprd_chat_protocol::{
    CommandId, Cursor, EntryId, Origin, Rejection,
    reaction::{self, ReplyReaction},
};

impl<R: FnMut(Update)> Session<R> {
    /// Sends `choice` as a prompt, only while `reply` is still the latest.
    /// Checked on the session writer, including every condition that would
    /// defer an ordinary prompt behind another turn.
    pub(super) fn react(
        &mut self,
        id: CommandId,
        choice: ReplyReaction,
        cursor: Cursor,
        reply: EntryId,
        origin: Origin,
    ) -> Result<(), Rejection> {
        if origin.guest.is_some()
            || cursor != self.cursor()
            || self.turn.is_some()
            || !self.ready
            || self.pending_switch.is_some()
            || self.setting_pending()
            || self.carrying()
            || self.once.is_some()
            || self.waits_for_plan()
            || reaction::latest(&self.transcript) != Some(reply)
        {
            return Err(Rejection::NotReady);
        }
        self.prompt(id, choice.prompt().to_owned(), Vec::new(), Some(origin))
    }
}
