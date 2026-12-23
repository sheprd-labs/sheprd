//! Preferences sync routes (`crate::preferences_sync`): members post
//! sealed preference documents, and a recipient pulls and acknowledges
//! what waits for it. Bodies are sealed, but are still never logged; one
//! that does not parse is refused without saying why.
//!
//! The namespace deliberately parallels `/api/v2/vault/sync*` rather
//! than extending it: a daemon or client without preferences sync
//! answers 404 here, which a syncing client reads as "this peer cannot
//! carry preferences" — never as a failure, and never anything an older
//! peer's vault queue has to swallow.

use super::{ApiError, Device, Shared};
use crate::control::{DeviceId, fleet::MemberId};
use crate::{
    control::preferences_sync::{
        MAX_QUERY_BODY, MAX_SYNC_BODY, PrefsAck, PrefsAckReply, PrefsPullQuery, PrefsPullReply,
        PrefsPush, PrefsPushReply, member, sender_seqs,
    },
    preferences_sync::Members,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    routing::post,
};
use serde::de::DeserializeOwned;

pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route(
            "/api/v2/preferences/sync",
            post(push).layer(DefaultBodyLimit::max(MAX_SYNC_BODY)),
        )
        .route(
            "/api/v2/preferences/sync/pull",
            post(pull).layer(DefaultBodyLimit::max(MAX_QUERY_BODY)),
        )
        .route(
            "/api/v2/preferences/sync/ack",
            post(ack).layer(DefaultBodyLimit::max(MAX_QUERY_BODY)),
        )
}

async fn push(
    State(state): State<Shared>,
    device: Device,
    body: Bytes,
) -> Result<Json<PrefsPushReply>, ApiError> {
    let PrefsPush { envelopes } = parse(&body)?;
    drop(body);
    if !(1..=crate::control::preferences_sync::MAX_SYNC_ENVELOPES).contains(&envelopes.len()) {
        return Err(ApiError::Invalid("send between 1 and 16 envelopes"));
    }
    let reply = blocking(move || {
        // A forged sender could occupy another writer's sequence before
        // the real document arrives. Check the whole batch before storing it.
        let sender = caller_member(&state, &device.0).ok_or(crate::auth::Error::UnknownDevice)?;
        for envelope in &envelopes {
            if envelope
                .sender()
                .map_err(crate::preferences_sync::Error::from)?
                != sender
            {
                return Err(ApiError::from(crate::auth::Error::UnknownDevice));
            }
        }
        let members = members(&state).ok_or(crate::auth::Error::UnknownDevice)?;
        state
            .preferences_sync
            .push(envelopes, Some(&members), now_secs())
            .map_err(ApiError::from)
    })
    .await??;
    Ok(Json(reply))
}

async fn pull(
    State(state): State<Shared>,
    device: Device,
    body: Bytes,
) -> Result<Json<PrefsPullReply>, ApiError> {
    let query: PrefsPullQuery = parse(&body)?;
    let recipient = member(&query.recipient).map_err(crate::preferences_sync::Error::from)?;
    let after = sender_seqs(&query.after_seq).map_err(crate::preferences_sync::Error::from)?;
    let reply = blocking(move || {
        let members = mailbox_members(&state, &device.0, recipient)?;
        state
            .preferences_sync
            .pull(&recipient, &after, Some(&members), now_secs())
            .map_err(ApiError::from)
    })
    .await??;
    Ok(Json(reply))
}

async fn ack(
    State(state): State<Shared>,
    device: Device,
    body: Bytes,
) -> Result<Json<PrefsAckReply>, ApiError> {
    let query: PrefsAck = parse(&body)?;
    let recipient = member(&query.recipient).map_err(crate::preferences_sync::Error::from)?;
    let through = sender_seqs(&query.through_seq).map_err(crate::preferences_sync::Error::from)?;
    let freed = blocking(move || {
        let members = mailbox_members(&state, &device.0, recipient)?;
        state
            .preferences_sync
            .ack(&recipient, &through, Some(&members))
            .map_err(ApiError::from)
    })
    .await??;
    Ok(Json(PrefsAckReply { freed }))
}

/// Match both relay keys from the pairing to the same live member.
fn caller_member(state: &Shared, device: &DeviceId) -> Option<MemberId> {
    let relay = state.auth().devices().get(device)?.relay.clone()?;
    let dial = relay.dial_key()?;
    let tunnel = relay.tunnel_key()?;
    let inner = state.fleet.as_ref()?.inner();
    inner
        .log
        .as_ref()?
        .state()
        .members
        .iter()
        .find_map(|(&id, member)| {
            (member.bundle.dial == dial && member.bundle.tunnel == tunnel).then_some(id)
        })
}

fn mailbox_members(
    state: &Shared,
    device: &DeviceId,
    recipient: MemberId,
) -> Result<Members, ApiError> {
    if caller_member(state, device) != Some(recipient) {
        return Err(crate::auth::Error::UnknownDevice.into());
    }
    members(state)
        .filter(|members| members.live.contains(&recipient))
        .ok_or_else(|| crate::auth::Error::UnknownDevice.into())
}

/// Who the fleet lists, when this computer is in one.
fn members(state: &Shared) -> Option<Members> {
    let fleet = state.fleet.as_ref()?;
    let inner = fleet.inner();
    inner.log.as_ref().map(|log| Members::of(log.state()))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ApiError::Invalid("the request was interrupted"))
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body)
        .map_err(|_| ApiError::Invalid("that is not a preferences sync request"))
}
