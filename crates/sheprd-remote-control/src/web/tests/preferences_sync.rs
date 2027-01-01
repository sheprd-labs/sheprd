//! A member posts sealed preference documents; the recipient pulls and
//! acknowledges them through the paired, signed-in API. A daemon without
//! preferences sync never sees these routes: an older build answers 404,
//! never a poisoned queue.

use super::*;
use crate::{
    auth::devices::RelayKeys,
    control::fleet::{Bundle, Log, MemberId, sync::text},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

fn fleet_state(dir: &std::path::Path) -> (Shared, [Bundle; 3]) {
    let mut state = state(dir);
    let fleet = crate::fleet::Fleet::load(dir, now_ms()).unwrap();
    let (log, phones) = Log::preferences_test_fleet();
    fleet.inner().log = Some(log);
    Arc::get_mut(&mut state).unwrap().fleet = Some(Arc::new(fleet));
    (state, phones)
}

fn paired(state: &Shared, seed: u8, bundle: &Bundle) -> Caller {
    let (device, token) = signed_in(state, seed);
    let keys = RelayKeys {
        dial: text(&bundle.dial),
        tunnel: text(&bundle.tunnel),
    };
    assert!(
        state
            .auth()
            .devices_mut()
            .set_relay(&device, keys, now_ms())
            .unwrap()
    );
    Caller {
        token,
        tunnel: Some(bundle.tunnel),
    }
}

/// A signed-in device, and the tunnel key its relay session proved, as
/// `relay::serve` marks every request the session carries; `None` for one
/// that reaches the API over the network.
#[derive(Clone)]
struct Caller {
    token: String,
    tunnel: Option<[u8; 32]>,
}

impl Caller {
    /// The same device over the network, which proves no tunnel key.
    fn direct(&self) -> Self {
        Self {
            token: self.token.clone(),
            tunnel: None,
        }
    }

    /// The same device through a tunnel that proved `bundle`'s key.
    fn through(&self, bundle: &Bundle) -> Self {
        Self {
            token: self.token.clone(),
            tunnel: Some(bundle.tunnel),
        }
    }
}

/// A signed-in device with no relay keys at all.
fn unpaired(state: &Shared, seed: u8) -> Caller {
    Caller {
        token: signed_in(state, seed).1,
        tunnel: None,
    }
}

fn envelope(sender: MemberId, recipient: MemberId, seq: u64) -> Value {
    json!({
        "id": format!("prefs-{seq}"),
        "sender_member_id": sender.to_string(),
        "recipient_member_id": recipient.to_string(),
        "seq": seq,
        "created_secs": 1_800_000_000u64,
        "ciphertext_b64": STANDARD.encode([seq as u8; 48]),
    })
}

fn authorized(mut request: HttpRequest<Body>, caller: &Caller) -> HttpRequest<Body> {
    request.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {}", caller.token).parse().unwrap(),
    );
    if let Some(tunnel) = caller.tunnel {
        request
            .extensions_mut()
            .insert(crate::fleet::member::ProvenTunnel(tunnel));
    }
    request
}

#[tokio::test]
async fn preferences_sync_routes_push_pull_and_ack() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, _]) = fleet_state(dir.path());
    let sender = paired(&state, 6, &a);
    let token = paired(&state, 7, &b);
    let envelope = |seq| envelope(a.id(), b.id(), seq);
    let push = json!({ "envelopes": [envelope(1), envelope(2), envelope(1)] });
    let (status, _, body) = send(
        &state,
        authorized(post("/api/v2/preferences/sync", push), &sender),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(reply["accepted"], 2);
    assert_eq!(reply["duplicate"], 1);
    assert_eq!(reply["dropped_unknown_recipient"], 0);

    let pull = json!({ "recipient": b.id().to_string(), "after_seq": { a.id().to_string(): 1 } });
    let (status, _, body) = send(
        &state,
        authorized(post("/api/v2/preferences/sync/pull", pull), &token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(reply["more"], false);
    assert_eq!(reply["envelopes"].as_array().unwrap().len(), 1);
    assert_eq!(reply["envelopes"][0], envelope(2));

    let ack = json!({ "recipient": b.id().to_string(), "through_seq": { a.id().to_string(): 2 } });
    let (status, _, body) = send(
        &state,
        authorized(post("/api/v2/preferences/sync/ack", ack), &token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["freed"], 2);

    let pull = json!({ "recipient": b.id().to_string() });
    let (_, _, body) = send(
        &state,
        authorized(post("/api/v2/preferences/sync/pull", pull), &token),
    )
    .await;
    let reply: Value = serde_json::from_str(&body).unwrap();
    assert!(reply["envelopes"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn preferences_sync_needs_a_session_and_a_well_formed_body() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, _]) = fleet_state(dir.path());
    let envelope = |seq| envelope(a.id(), b.id(), seq);
    let push = json!({ "envelopes": [envelope(1)] });
    let (status, _, _) = send(&state, post("/api/v2/preferences/sync", push)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let token = paired(&state, 7, &a);
    for (path, body) in [
        ("/api/v2/preferences/sync", json!({ "envelopes": [] })),
        (
            "/api/v2/preferences/sync",
            json!({ "envelopes": [{ "seq": 1 }] }),
        ),
        (
            "/api/v2/preferences/sync/pull",
            json!({ "recipient": "nope" }),
        ),
        (
            "/api/v2/preferences/sync/ack",
            json!({ "recipient": a.id().to_string(), "through_seq": { "nope": 1 } }),
        ),
    ] {
        let (status, _, reply) = send(&state, authorized(post(path, body), &token)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {reply}");
    }
    let mut bad = envelope(1);
    bad["seq"] = json!(0);
    let (status, _, reply) = send(
        &state,
        authorized(
            post("/api/v2/preferences/sync", json!({ "envelopes": [bad] })),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
    // Refusals never echo the sealed bytes.
    assert!(!reply.contains(envelope(1)["ciphertext_b64"].as_str().unwrap()));
    // A vault-sync-shaped envelope is refused here: the namespaces do
    // not mix, whichever direction a confused client posts in.
    let mut alien = envelope(1);
    alien["kind"] = json!("entry");
    let (status, _, reply) = send(
        &state,
        authorized(
            post("/api/v2/preferences/sync", json!({ "envelopes": [alien] })),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{reply}");
}

#[tokio::test]
async fn a_forged_sender_rejects_the_entire_batch_before_it_can_claim_sequence_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, _]) = fleet_state(dir.path());
    let first = paired(&state, 6, &a);
    let second = paired(&state, 7, &b);
    let push = |envelopes: Value| {
        post(
            "/api/v2/preferences/sync",
            json!({ "envelopes": envelopes }),
        )
    };
    let outgoing = envelope(a.id(), b.id(), 1);
    let incoming = envelope(b.id(), a.id(), 1);
    let mixed = push(json!([outgoing, incoming]));
    assert_eq!(
        send(&state, authorized(mixed, &first)).await.0,
        StatusCode::FORBIDDEN
    );
    for (token, valid) in [(first, outgoing), (second, incoming)] {
        let (status, _, body) = send(&state, authorized(push(json!([valid])), &token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["accepted"], 1);
    }
}

#[tokio::test]
async fn another_device_cannot_read_or_acknowledge_a_mailbox() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, _]) = fleet_state(dir.path());
    let sender = paired(&state, 6, &a);
    let recipient = paired(&state, 7, &b);
    let sent = json!([envelope(a.id(), b.id(), 1), envelope(a.id(), b.id(), 2)]);
    let push = post("/api/v2/preferences/sync", json!({ "envelopes": sent }));
    assert_eq!(
        send(&state, authorized(push, &sender)).await.0,
        StatusCode::OK
    );
    let pull = || {
        post(
            "/api/v2/preferences/sync/pull",
            json!({ "recipient": b.id().to_string() }),
        )
    };
    let ack = post(
        "/api/v2/preferences/sync/ack",
        json!({
            "recipient": b.id().to_string(), "through_seq": { a.id().to_string(): 2 }
        }),
    );
    for request in [pull(), ack] {
        assert_eq!(
            send(&state, authorized(request, &sender)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let (status, _, body) = send(&state, authorized(pull(), &recipient)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["envelopes"],
        sent
    );
}

async fn assert_unmapped(state: &Shared, token: &Caller, id: MemberId) {
    for (path, body) in [
        (
            "/api/v2/preferences/sync",
            json!({ "envelopes": [envelope(id, MemberId([9; 32]), 1)] }),
        ),
        (
            "/api/v2/preferences/sync/pull",
            json!({ "recipient": id.to_string() }),
        ),
        (
            "/api/v2/preferences/sync/ack",
            json!({ "recipient": id.to_string(), "through_seq": {} }),
        ),
    ] {
        let (status, _, reply) = send(state, authorized(post(path, body), token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
    }
}

#[tokio::test]
async fn a_mailbox_requires_both_keys_of_one_live_member() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, removed]) = fleet_state(dir.path());
    let missing = unpaired(&state, 5);
    assert_unmapped(&state, &missing, a.id()).await;
    let mixed = Bundle {
        tunnel: b.tunnel,
        ..a.clone()
    };
    let mixed = paired(&state, 6, &mixed);
    assert_unmapped(&state, &mixed, a.id()).await;
    assert_unmapped(&state, &mixed, b.id()).await;
    let former = paired(&state, 7, &removed);
    assert_unmapped(&state, &former, removed.id()).await;
    assert_unmapped(&state, &former, a.id()).await;
}

#[tokio::test]
async fn a_mailbox_requires_an_active_fleet() {
    let dir = tempfile::tempdir().unwrap();
    let (mut state, [a, _, _]) = fleet_state(dir.path());
    let token = paired(&state, 6, &a);
    state.fleet.as_ref().unwrap().inner().log = None;
    assert_unmapped(&state, &token, a.id()).await;
    Arc::get_mut(&mut state).unwrap().fleet = None;
    assert_unmapped(&state, &token, a.id()).await;
}

/// As for vault sync: relay keys a device enrolled for itself are not a
/// member's identity; only a tunnel that proved the member's key is.
#[tokio::test]
async fn enrolling_a_members_relay_keys_does_not_make_a_device_that_member() {
    let dir = tempfile::tempdir().unwrap();
    let (state, [a, b, _]) = fleet_state(dir.path());
    let sender = paired(&state, 6, &a);
    let sent = json!([envelope(a.id(), b.id(), 1)]);
    let push = post("/api/v2/preferences/sync", json!({ "envelopes": sent }));
    assert_eq!(
        send(&state, authorized(push, &sender)).await.0,
        StatusCode::OK
    );
    let impostor = paired(&state, 9, &b);
    // Over the network its enrolled keys prove nothing.
    assert_unmapped(&state, &impostor.direct(), b.id()).await;
    for (path, body) in [
        (
            "/api/v2/preferences/sync/pull",
            json!({ "recipient": b.id().to_string() }),
        ),
        (
            "/api/v2/preferences/sync/ack",
            json!({ "recipient": b.id().to_string(), "through_seq": { a.id().to_string(): 1 } }),
        ),
    ] {
        let request = authorized(post(path, body), &impostor.through(&a));
        assert_eq!(
            send(&state, request).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
}
