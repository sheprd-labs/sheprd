//! The client side of preferences sync: keeps this computer's merged
//! [`PrefsDocument`], records the curated `Chrome` fields as
//! last-writer-wins entries, seals the document once per fleet computer
//! and pushes, and pulls and applies what other members sealed for it.
//!
//! Like the vault sync client everything here is blocking; the desktop
//! service runs it on a background worker. The sealing identity is the
//! vault recipient key, so a session exists only while the vault is
//! unlocked — a deliberate phase-1 constraint documented on the issue,
//! since no fleet member encryption key exists outside it. Chrome saves
//! made while locked are not lost: the document on disk is the state,
//! and the next unlocked session seals the merged fields it still owns.

mod fields;
mod state;
mod transport;

#[cfg(test)]
mod tests;

pub(crate) use fields::{fields_to_chrome, record_chrome};
pub(crate) use state::PrefsState;
pub(crate) use transport::PrefsTransport;

use sheprd_credentials::vault::{
    PrefsSeal, Recipient, Sender, XWingPublicKey, XWingSecretKey, open_document, seal_document,
};
use sheprd_remote_control::control::preferences_sync::{
    MAX_SYNC_ENVELOPES, PreferencesEnvelope, PrefsAck, PrefsDocument, PrefsPullQuery, PrefsPush,
};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

/// The most envelopes one flush posts, the daemon's batch bound.
const MAX_BATCH: usize = MAX_SYNC_ENVELOPES;
/// Pull rounds in one sync, bounded like the vault client's.
const MAX_PULL_ROUNDS: usize = 16;

/// The client-side failure surface; the service turns these into quiet
/// log lines, since a peer without the feature or a locked vault are
/// routine, not errors a person acts on.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    // keep-sorted start
    #[error(transparent)]
    Credentials(#[from] sheprd_credentials::vault::Error),
    #[error(transparent)]
    Envelope(#[from] sheprd_remote_control::control::preferences_sync::EnvelopeError),
    #[error("the preferences document does not serialize")]
    Format,
    #[error("the state file could not be read or written")]
    Io(#[source] std::io::Error),
    #[error("an envelope's seal does not match its header")]
    SealMismatch,
    #[error("merging the document would leave one too large to seal")]
    TooLarge,
    #[error("the daemon could not be reached")]
    Transport(#[source] Box<dyn std::error::Error + Send + Sync>),
    // keep-sorted end
}

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

/// Who this computer is in the fleet, and who it seals documents for.
/// Not `Clone`: the secret key is not, and copying it is never needed —
/// the service hands out one context per sync round.
pub(crate) struct PrefsContext {
    /// This member's id (64 hex digits) and its open X-Wing secret —
    /// available only while the vault is unlocked, so a locked session
    /// cannot sync.
    pub me: String,
    pub secret: XWingSecretKey,
    /// Every other live computer member, with its published key.
    pub peers: Vec<Peer>,
}

/// One computer member to seal for.
pub(crate) struct Peer {
    pub id: String,
    pub public: XWingPublicKey,
}

/// The blocking session: the merged document, per-sender progress, and
/// the envelopes not yet posted. `drop` does not save; callers
/// [`Self::save`] when a flush or pull changed something.
pub(crate) struct PrefsSyncClient {
    me: String,
    secret: XWingSecretKey,
    document: PrefsDocument,
    /// Last sequence number each peer got from us.
    sent_seq: BTreeMap<String, u64>,
    /// Last sequence number applied from each sender.
    applied_seq: BTreeMap<String, u64>,
    outbound: Vec<PreferencesEnvelope>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

impl PrefsSyncClient {
    /// Opens the session, loading the merged document and progress from
    /// `dir`; a state saved for another member id starts afresh.
    pub(crate) fn open(dir: &std::path::Path, me: String, secret: XWingSecretKey) -> Result<Self> {
        let state = PrefsState::load(dir)?
            .filter(|state| state.me == me)
            .unwrap_or_else(|| PrefsState::new(me.clone()));
        Ok(Self {
            me,
            secret,
            document: state.document,
            sent_seq: state.sent_seq,
            applied_seq: state.applied_seq,
            outbound: state.outbound,
        })
    }

    /// The merged document, as remote application reads it.
    pub(crate) fn document(&self) -> &PrefsDocument {
        &self.document
    }

    /// Whether unposted envelopes wait.
    pub(crate) fn dirty(&self) -> bool {
        !self.outbound.is_empty()
    }

    /// Folds a saved `Chrome` into the document as this writer's fields.
    /// Returns whether anything changed: applying a remote document to
    /// `Chrome` and saving it back produces no entries, which is the
    /// anti-echo guard — a republished remote value can never win its
    /// own field back with this writer's clock while the winner's entry
    /// still stands.
    pub(crate) fn record_local_chrome(&mut self, chrome: &crate::preferences::Chrome) -> bool {
        record_chrome(&mut self.document, chrome, &self.me, now_ms())
    }

    /// Seals the document once for each of `peers` and queues the
    /// envelopes. Every document is whole, so a newer one replaces any
    /// still queued for the same peer: a long offline stretch keeps one
    /// snapshot per peer, not one per save. The skipped sequence numbers
    /// are a gap the daemon delivers across.
    fn seal_for_peers<'a>(&mut self, peers: impl IntoIterator<Item = &'a Peer>) -> Result<usize> {
        let plain = serde_json::to_vec(&self.document).map_err(|_| Error::Format)?;
        let mut queued = 0;
        for peer in peers {
            self.outbound
                .retain(|queued| queued.recipient_member_id != peer.id);
            let seq = self.sent_seq.get(&peer.id).copied().unwrap_or(0) + 1;
            let seal = seal_document(
                &Sender {
                    member_id: &self.me,
                    secret: &self.secret,
                },
                seq,
                &Recipient {
                    member_id: &peer.id,
                    public: &peer.public,
                },
                &plain,
            )?;
            let envelope = PreferencesEnvelope {
                id: uuid::Uuid::new_v4().simple().to_string(),
                sender_member_id: self.me.clone(),
                recipient_member_id: peer.id.clone(),
                seq,
                created_secs: now_secs(),
                ciphertext_b64: seal.to_base64(),
            };
            envelope.check()?;
            self.outbound.push(envelope);
            self.sent_seq.insert(peer.id.clone(), seq);
            queued += 1;
        }
        Ok(queued)
    }

    /// Records the local `Chrome`, seals for every peer, and posts
    /// what's queued. Returns after at most the daemon's batch bound
    /// per request; a failed post leaves the queue for the next sync.
    pub(crate) fn push_chrome(
        &mut self,
        chrome: &crate::preferences::Chrome,
        context: &PrefsContext,
        transport: &dyn PrefsTransport,
    ) -> Result<()> {
        if self.record_local_chrome(chrome) {
            self.seal_for_peers(&context.peers)?;
        } else {
            self.seal_for_new_peers(&context.peers)?;
        }
        self.flush(transport)
    }

    /// Seals the document for every peer that never got one from us: a
    /// computer that joined after the last change, or every peer when
    /// the first save happened while this computer was alone. A change
    /// reaches the others through [`Self::push_chrome`].
    fn seal_for_new_peers(&mut self, peers: &[Peer]) -> Result<usize> {
        if self.document.fields.is_empty() {
            return Ok(0);
        }
        let sent = &self.sent_seq;
        let fresh: Vec<&Peer> = peers
            .iter()
            .filter(|peer| !sent.contains_key(&peer.id))
            .collect();
        self.seal_for_peers(fresh)
    }

    /// Posts queued envelopes in batches; a failed post leaves the rest
    /// queued. The daemon counts a re-posted id as a duplicate, so
    /// retrying after a half-answered request is safe.
    pub(crate) fn flush(&mut self, transport: &dyn PrefsTransport) -> Result<()> {
        while !self.outbound.is_empty() {
            let batch: Vec<PreferencesEnvelope> =
                self.outbound.iter().take(MAX_BATCH).cloned().collect();
            let push = PrefsPush { envelopes: batch };
            push.check()?;
            transport.push(&push).map_err(Error::Transport)?;
            self.outbound.drain(..self.outbound.len().min(MAX_BATCH));
        }
        Ok(())
    }

    /// Pulls what peers sealed for us, merges each document, and
    /// acknowledges only after the merged state was persisted via
    /// `persist` — a failed write leaves the envelopes unacknowledged
    /// so the next pull redelivers. `persist` is the caller's disk
    /// write, kept out of this type so tests count calls.
    pub(crate) fn pull(
        &mut self,
        context: &PrefsContext,
        transport: &dyn PrefsTransport,
        mut persist: impl FnMut(&PrefsState) -> Result<()>,
    ) -> Result<()> {
        let senders: BTreeMap<String, XWingPublicKey> = context
            .peers
            .iter()
            .map(|peer| (peer.id.clone(), peer.public.clone()))
            .collect();
        for _ in 0..MAX_PULL_ROUNDS {
            let reply = transport
                .pull(&PrefsPullQuery {
                    recipient: self.me.clone(),
                    after_seq: self.applied_seq.clone(),
                })
                .map_err(Error::Transport)?;
            if reply.envelopes.is_empty() {
                break;
            }
            let checkpoint = (self.document.clone(), self.applied_seq.clone());
            for envelope in &reply.envelopes {
                if let Err(error) = self.receive(envelope, &senders) {
                    tracing::debug!(%error, "preferences envelope not applied");
                    // Still sequence-acknowledge a well-formed envelope
                    // whose seal failed: it is dropped, not delayed.
                }
                if let Ok(seq) = envelope.check().map(|_| envelope.seq) {
                    self.applied_seq
                        .insert(envelope.sender_member_id.clone(), seq);
                }
            }
            if let Err(error) = persist(&self.state()) {
                self.document = checkpoint.0;
                self.applied_seq = checkpoint.1;
                return Err(error);
            }
            transport
                .ack(&PrefsAck {
                    recipient: self.me.clone(),
                    through_seq: self.applied_seq.clone(),
                })
                .map_err(Error::Transport)?;
            if !reply.more {
                break;
            }
        }
        Ok(())
    }

    /// Opens one envelope and folds its document in. The seal's bound
    /// sender and sequence must match the unauthenticated header.
    fn receive(
        &mut self,
        envelope: &PreferencesEnvelope,
        senders: &BTreeMap<String, XWingPublicKey>,
    ) -> Result<()> {
        envelope.check()?;
        let public = senders
            .get(&envelope.sender_member_id)
            .ok_or(Error::SealMismatch)?;
        let seal = PrefsSeal::from_base64(&envelope.ciphertext_b64)?;
        let (sender, plain) = open_document(&seal, &self.me, &self.secret, public)?;
        if sender != envelope.sender_member_id {
            return Err(Error::SealMismatch);
        }
        let document = PrefsDocument::from_json(&plain).ok_or(Error::Format)?;
        // A member could fill the fields this build preserves without
        // knowing them, one document at a time, until nothing seals any
        // more. Refuse a merge that would leave a document past the
        // wire bounds instead of breaking sync for everything else.
        let mut merged = self.document.clone();
        merged.merge(&document);
        if !merged.fits()
            || merged.encoded_len() > sheprd_credentials::vault::MAX_PREFS_DOCUMENT_BYTES
        {
            return Err(Error::TooLarge);
        }
        self.document = merged;
        Ok(())
    }

    /// Seals for new peers, `flush`, then `pull`, then the caller saves;
    /// one full round.
    pub(crate) fn sync(
        &mut self,
        context: &PrefsContext,
        transport: &dyn PrefsTransport,
        persist: impl FnMut(&PrefsState) -> Result<()>,
    ) -> Result<()> {
        self.seal_for_new_peers(&context.peers)?;
        self.flush(transport)?;
        self.pull(context, transport, persist)
    }

    /// The serializable state, for `PrefsState::save`.
    pub(crate) fn state(&self) -> PrefsState {
        PrefsState {
            me: self.me.clone(),
            document: self.document.clone(),
            sent_seq: self.sent_seq.clone(),
            applied_seq: self.applied_seq.clone(),
            outbound: self.outbound.clone(),
        }
    }

    /// Writes the state file; callers do this after `sync` or when the
    /// document changed.
    pub(crate) fn save(&self, dir: &std::path::Path) -> Result<()> {
        self.state().save(dir)
    }
}
