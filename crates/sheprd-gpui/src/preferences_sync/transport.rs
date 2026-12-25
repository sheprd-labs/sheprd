//! The daemon channel preferences sync travels on. Blocking, like the
//! vault sync transport: push, pull, acknowledge, each one request.
//! Production reaches a member's daemon over the fleet's device
//! sessions; tests substitute an in-memory outbox.

use sheprd_remote_control::control::preferences_sync::{
    PrefsAck, PrefsAckReply, PrefsPullQuery, PrefsPullReply, PrefsPush, PrefsPushReply,
};
use std::result::Result;

/// What a member's daemon answers, blocking. A daemon without
/// preferences sync answers 404, which the implementation reports as
/// [`super::Error::Transport`] and the service treats as routine: the
/// peer cannot carry preferences and is never retried hot.
pub(crate) trait PrefsTransport: Send + Sync {
    /// Posts envelopes, returning what the daemon counted.
    fn push(
        &self,
        push: &PrefsPush,
    ) -> Result<PrefsPushReply, Box<dyn std::error::Error + Send + Sync>>;

    /// Asks what waits for the recipient, oldest first per sender.
    fn pull(
        &self,
        query: &PrefsPullQuery,
    ) -> Result<PrefsPullReply, Box<dyn std::error::Error + Send + Sync>>;

    /// Acknowledges applied sequence numbers, freeing the daemon's copies.
    fn ack(
        &self,
        ack: &PrefsAck,
    ) -> Result<PrefsAckReply, Box<dyn std::error::Error + Send + Sync>>;
}
