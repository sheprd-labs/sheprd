//! Preferences sync between fleet members (`docs/mobile-secret-vault-plan.md`,
//! Syncing between devices): the curated UI preferences a member posts to any
//! member daemon, which keeps them per recipient until the recipient pulls
//! and acknowledges them.
//!
//! This is a parallel namespace beside `vault::sync`, not a new
//! [`crate::control::vault::sync::SyncKind`]: that enum deserializes
//! strictly, so an envelope of a kind an older client does not know
//! poisons its vault queue. A daemon or client without preferences sync
//! answers `404` to these routes and ignores the envelopes, never
//! failing.
//!
//! The payload inside `ciphertext_b64` is a [`PrefsDocument`]: a
//! last-writer-wins map from preference key to [`LwwEntry`], sealed to
//! the recipient's fleet device key like a vault update is. Daemons see
//! sender, recipient, sequence, and size, never keys or values; the
//! `Debug` output of [`PreferencesEnvelope`] shows only the ciphertext's
//! length.

use crate::control::fleet::MemberId;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Envelopes one push carries.
pub const MAX_SYNC_ENVELOPES: usize = 16;
/// The largest sealed envelope, decoded: a preferences document is a
/// handful of small fields, so a fraction of a vault envelope's room.
pub const MAX_ENVELOPE_BYTES: usize = 256 * 1024;
/// The largest push body.
pub const MAX_SYNC_BODY: usize = 4 * 1024 * 1024;
/// Envelopes one pull answers with at most; `more` says when there are.
pub const MAX_PULL_ENVELOPES: usize = 16;
/// Decoded ciphertext one pull answers with at most, beyond its first
/// envelope.
pub const MAX_PULL_BYTES: usize = 4 * 1024 * 1024;
/// Senders one pull or acknowledgement names: every live member.
pub const MAX_SENDERS: usize =
    crate::control::fleet::MAX_COMPUTERS + crate::control::fleet::MAX_PHONES;
/// The largest pull or acknowledgement body.
pub const MAX_QUERY_BODY: usize = 64 * 1024;
/// The longest envelope id.
pub const MAX_ENVELOPE_ID: usize = 64;
/// The longest preference key a document may name.
pub const MAX_FIELD_KEY: usize = 64;
/// Fields a document may carry at most; more only ever come from a
/// newer format, which a reader preserves but a phase-1 writer never
/// produces.
pub const MAX_FIELDS: usize = 256;

/// The [`PrefsDocument::v`] this code reads and writes.
pub const DOCUMENT_VERSION: u32 = 1;

/// One sealed preferences document from one member to another. Unknown
/// keys are refused: this is a namespace of its own, and an envelope
/// shaped for another one — a vault update with its `kind` — must fail
/// here rather than pass for a preferences document.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreferencesEnvelope {
    /// Random, chosen by the sender; the same id is the same envelope.
    pub id: String,
    /// The fleet member id that sealed it, 64 hex digits.
    pub sender_member_id: String,
    /// The fleet member id it is sealed to, 64 hex digits.
    pub recipient_member_id: String,
    /// The sender's sequence number for this recipient, from 1, one more
    /// for each envelope.
    pub seq: u64,
    /// The sender's clock, in Unix seconds.
    pub created_secs: u64,
    /// The sealed document, standard base64.
    pub ciphertext_b64: String,
}

impl std::fmt::Debug for PreferencesEnvelope {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreferencesEnvelope")
            .field("id", &self.id)
            .field("sender_member_id", &self.sender_member_id)
            .field("recipient_member_id", &self.recipient_member_id)
            .field("seq", &self.seq)
            .field("created_secs", &self.created_secs)
            .field("ciphertext_len", &self.ciphertext_b64.len())
            .finish()
    }
}

/// Why an envelope is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum EnvelopeError {
    #[error("the envelope id is not valid")]
    Id,
    #[error("a member id is not valid")]
    Member,
    #[error("an envelope's sender and recipient are the same")]
    SelfAddressed,
    #[error("sequence numbers start at 1")]
    Seq,
    #[error("the sealed document is empty, too large, or not base64")]
    Ciphertext,
}

impl PreferencesEnvelope {
    /// Checks its shape and bounds; returns the decoded ciphertext size.
    pub fn check(&self) -> Result<usize, EnvelopeError> {
        if !valid_id(&self.id) {
            return Err(EnvelopeError::Id);
        }
        let (sender, recipient) = (self.sender()?, self.recipient()?);
        if sender == recipient {
            return Err(EnvelopeError::SelfAddressed);
        }
        if self.seq == 0 {
            return Err(EnvelopeError::Seq);
        }
        ciphertext_len(&self.ciphertext_b64)
    }

    pub fn sender(&self) -> Result<MemberId, EnvelopeError> {
        member(&self.sender_member_id)
    }

    pub fn recipient(&self) -> Result<MemberId, EnvelopeError> {
        member(&self.recipient_member_id)
    }
}

/// Sealed envelopes to keep for their recipients.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefsPush {
    pub envelopes: Vec<PreferencesEnvelope>,
}

impl PrefsPush {
    /// Between 1 and [`MAX_SYNC_ENVELOPES`], each well formed.
    pub fn check(&self) -> Result<(), EnvelopeError> {
        if !(1..=MAX_SYNC_ENVELOPES).contains(&self.envelopes.len()) {
            return Err(EnvelopeError::Id);
        }
        self.envelopes
            .iter()
            .try_for_each(|envelope| envelope.check().map(|_| ()))
    }
}

/// What became of a push.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrefsPushReply {
    pub accepted: usize,
    /// Already held, or already acknowledged by the recipient.
    pub duplicate: usize,
    /// To or from a member the fleet does not list: kept by no one.
    pub dropped_unknown_recipient: usize,
}

/// A recipient asks for what waits for it.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefsPullQuery {
    /// The recipient's member id, 64 hex digits.
    pub recipient: String,
    /// The last sequence number it applied from each sender, by sender
    /// member id; a sender it does not name is from 0.
    #[serde(default)]
    pub after_seq: BTreeMap<String, u64>,
}

/// What waits for a recipient, oldest first per sender.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrefsPullReply {
    pub envelopes: Vec<PreferencesEnvelope>,
    /// Some envelope after one it asked from is gone (expired or evicted)
    /// or never arrived here: it should rebuild from whatever documents
    /// it does hold rather than trust the gap.
    #[serde(default)]
    pub more: bool,
}

/// A recipient says it applied everything through these sequence numbers.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefsAck {
    pub recipient: String,
    /// By sender member id.
    pub through_seq: BTreeMap<String, u64>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrefsAckReply {
    /// Envelopes freed.
    pub freed: usize,
}

/// One field's value, who wrote it, and when.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LwwEntry {
    /// The field's value; `null` is a tombstone the writer left when it
    /// reset the field to its default, so the reset still wins its clock.
    pub value: serde_json::Value,
    /// The writer's clock when it last changed the field, Unix
    /// milliseconds.
    pub updated_at_ms: u64,
    /// The fleet member that changed the field, 64 hex digits. Equal
    /// timestamps break toward the lexicographically greater id, so two
    /// writers can never pick different winners on the same clock tick.
    pub writer_id: String,
}

impl LwwEntry {
    /// Which of two entries for the same field wins, by `updated_at_ms`
    /// then `writer_id`; `self` on a tie.
    pub fn wins_over(&self, other: &LwwEntry) -> bool {
        (self.updated_at_ms, &self.writer_id) >= (other.updated_at_ms, &other.writer_id)
    }
}

/// The last-writer-wins document inside an envelope's seal.
///
/// A reader merges field-wise and keeps fields it does not know, so a
/// newer format's additions survive a round trip through an older
/// member. `v` beyond [`DOCUMENT_VERSION`] merges the same way and is
/// never a reason to reject the document.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct PrefsDocument {
    pub v: u32,
    #[serde(default)]
    pub fields: BTreeMap<String, LwwEntry>,
}

impl PrefsDocument {
    /// Reads a document, refusing anything over the wire bounds; `v` is
    /// not checked so a newer document still merges.
    pub fn from_json(bytes: &[u8]) -> Option<PrefsDocument> {
        let document: PrefsDocument = serde_json::from_slice(bytes).ok()?;
        if document
            .fields
            .keys()
            .any(|key| key.is_empty() || key.len() > MAX_FIELD_KEY)
        {
            return None;
        }
        Some(document)
    }

    /// Folds `other`'s fields into this one's: each field keeps the
    /// entry with the later clock, then the greater writer id.
    /// Tombstones travel the same clock, so a reset wins over an older
    /// value like any change does. Fields only `other` has are taken
    /// whole; fields only this one has are untouched.
    pub fn merge(&mut self, other: &PrefsDocument) {
        self.v = self.v.max(other.v);
        for (key, theirs) in &other.fields {
            match self.fields.get(key) {
                Some(ours) if ours.wins_over(theirs) => {}
                _ => {
                    self.fields.insert(key.clone(), theirs.clone());
                }
            }
        }
    }

    /// The document's encoded size; a writer checks it before sealing.
    pub fn encoded_len(&self) -> usize {
        serde_json::to_vec(self)
            .map(|bytes| bytes.len())
            .unwrap_or(0)
    }

    /// Whether the document fits [`MAX_FIELDS`] and every key fits
    /// [`MAX_FIELD_KEY`], as a writer requires before sealing.
    pub fn fits(&self) -> bool {
        self.fields.len() <= MAX_FIELDS
            && self
                .fields
                .keys()
                .all(|key| !key.is_empty() && key.len() <= MAX_FIELD_KEY)
    }
}

/// Reads per-sender sequence numbers keyed by member id, at most
/// [`MAX_SENDERS`] of them.
pub fn sender_seqs(seqs: &BTreeMap<String, u64>) -> Result<BTreeMap<MemberId, u64>, EnvelopeError> {
    if seqs.len() > MAX_SENDERS {
        return Err(EnvelopeError::Member);
    }
    seqs.iter()
        .map(|(sender, seq)| Ok((member(sender)?, *seq)))
        .collect()
}

/// A member id, 64 hex digits.
pub fn member(text: &str) -> Result<MemberId, EnvelopeError> {
    MemberId::from_hex(text).ok_or(EnvelopeError::Member)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ENVELOPE_ID
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The decoded size of `text`, refusing anything empty, over
/// [`MAX_ENVELOPE_BYTES`], or not base64.
fn ciphertext_len(text: &str) -> Result<usize, EnvelopeError> {
    if text.is_empty() || text.len() > MAX_ENVELOPE_BYTES.div_ceil(3) * 4 {
        return Err(EnvelopeError::Ciphertext);
    }
    let decoded = STANDARD
        .decode(text)
        .map_err(|_| EnvelopeError::Ciphertext)?;
    if decoded.is_empty() || decoded.len() > MAX_ENVELOPE_BYTES {
        return Err(EnvelopeError::Ciphertext);
    }
    Ok(decoded.len())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
