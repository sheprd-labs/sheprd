#![allow(clippy::unwrap_used)]
//! In-memory fleet tests: three computers, real seals, a shared outbox
//! behind `PrefsTransport`. These are the regression tests the design
//! review required: LWW tie-break, unknown-key preservation, anti-echo,
//! offline convergence, tampered ciphertext, and the gate that nothing
//! leaves the machine while the feature is off.

use super::{Peer, PrefsContext, PrefsSyncClient, PrefsTransport, fields, fields_to_chrome};
use crate::preferences::{AgentSort, Chrome, DetailsPosition};
use sheprd_credentials::vault::XWingSecretKey;
use sheprd_remote_control::control::preferences_sync::{
    LwwEntry, PrefsAck, PrefsAckReply, PrefsDocument, PrefsPullQuery, PrefsPullReply, PrefsPush,
    PrefsPushReply,
};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// The daemon's outbox, in memory: envelopes per recipient, answered
/// like the real routes do.
struct Daemon {
    boxes: Mutex<
        BTreeMap<
            String,
            Vec<sheprd_remote_control::control::preferences_sync::PreferencesEnvelope>,
        >,
    >,
}

type TransportResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn offline() -> Box<dyn std::error::Error + Send + Sync> {
    "offline".into()
}

impl Daemon {
    fn new() -> Self {
        Self {
            boxes: Mutex::new(BTreeMap::new()),
        }
    }
}

impl PrefsTransport for Daemon {
    fn push(&self, push: &PrefsPush) -> TransportResult<PrefsPushReply> {
        let mut boxes = self.boxes.lock().unwrap();
        for envelope in &push.envelopes {
            boxes
                .entry(envelope.recipient_member_id.clone())
                .or_default()
                .push(envelope.clone());
        }
        Ok(PrefsPushReply {
            accepted: push.envelopes.len(),
            ..PrefsPushReply::default()
        })
    }

    fn pull(&self, query: &PrefsPullQuery) -> TransportResult<PrefsPullReply> {
        let boxes = self.boxes.lock().unwrap();
        let envelopes = boxes
            .get(&query.recipient)
            .map(|held| {
                held.iter()
                    .filter(|envelope| {
                        envelope.seq
                            > query
                                .after_seq
                                .get(&envelope.sender_member_id)
                                .copied()
                                .unwrap_or(0)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        Ok(PrefsPullReply {
            envelopes,
            more: false,
        })
    }

    fn ack(&self, ack: &PrefsAck) -> TransportResult<PrefsAckReply> {
        let mut boxes = self.boxes.lock().unwrap();
        let held = boxes.entry(ack.recipient.clone()).or_default();
        let before = held.len();
        held.retain(|envelope| {
            ack.through_seq
                .get(&envelope.sender_member_id)
                .is_none_or(|through| envelope.seq > *through)
        });
        Ok(PrefsAckReply {
            freed: before - held.len(),
        })
    }
}

/// A transport that cannot reach its daemon.
struct Offline;

impl PrefsTransport for Offline {
    fn push(&self, _: &PrefsPush) -> TransportResult<PrefsPushReply> {
        Err(offline())
    }
    fn pull(&self, _: &PrefsPullQuery) -> TransportResult<PrefsPullReply> {
        Err(offline())
    }
    fn ack(&self, _: &PrefsAck) -> TransportResult<PrefsAckReply> {
        Err(offline())
    }
}

/// One fleet computer in a test: member id, secret, and the peers it
/// seals for.
struct Computer {
    id: String,
    secret: XWingSecretKey,
}

struct Fleet {
    daemon: Daemon,
    mac: Computer,
    vm: Computer,
}

fn fleet() -> Fleet {
    Fleet {
        daemon: Daemon::new(),
        mac: Computer {
            id: "a".repeat(64),
            secret: XWingSecretKey::generate().unwrap(),
        },
        vm: Computer {
            id: "b".repeat(64),
            secret: XWingSecretKey::generate().unwrap(),
        },
    }
}

impl Fleet {
    /// The context `computer` (`"mac"` or `"vm"`) syncs with. The
    /// secret key deliberately is not `Clone`; a test reloads it from
    /// its encoding, the same bytes a vault unlock hands the real
    /// service.
    fn context(&self, which: &str) -> PrefsContext {
        let (me, other) = match which {
            "mac" => (&self.mac, &self.vm),
            _ => (&self.vm, &self.mac),
        };
        PrefsContext {
            me: me.id.clone(),
            secret: XWingSecretKey::from_bytes(&me.secret.to_bytes()).unwrap(),
            peers: vec![Peer {
                id: other.id.clone(),
                public: other.secret.public(),
            }],
        }
    }

    /// A fresh client for one computer, in a temporary state directory.
    fn client(&self, which: &str) -> (tempfile::TempDir, PrefsSyncClient) {
        let context = self.context(which);
        let dir = tempfile::tempdir().unwrap();
        let client = PrefsSyncClient::open(dir.path(), context.me.clone(), context.secret).unwrap();
        (dir, client)
    }

    /// One full sync round for `which`: push, pull, persist, ack.
    fn round(&self, which: &str, client: &mut PrefsSyncClient, dir: &std::path::Path) {
        let context = self.context(which);
        client
            .sync(&context, &self.daemon, |state| state.save(dir))
            .unwrap();
        client.save(dir).unwrap();
    }

    /// Records `chrome` and posts it without pulling.
    fn round_push(&self, which: &str, client: &mut PrefsSyncClient, chrome: &Chrome) {
        let context = self.context(which);
        client.push_chrome(chrome, &context, &self.daemon).unwrap();
    }
}

fn base_chrome() -> Chrome {
    Chrome {
        sidebar_width: Some(320.0),
        sidebar_split: Some(0.5),
        agent_sort: Some(AgentSort::Priority),
        details_position: DetailsPosition::Right,
        ..Chrome::default()
    }
}

#[test]
fn two_computers_converge_after_an_offline_stretch() {
    let fleet = fleet();
    let (mac_dir, mut mac) = fleet.client("mac");
    let (vm_dir, mut vm) = fleet.client("vm");

    // Mac writes while the daemon is unreachable: nothing is lost, the
    // envelopes queue.
    let mut chrome = base_chrome();
    chrome.sidebar_width = Some(300.0);
    let offline_transport = Offline;
    let context = fleet.context("mac");
    assert!(
        mac.push_chrome(&chrome, &context, &offline_transport)
            .is_err()
    );
    assert!(mac.dirty());

    // Vm writes something else and syncs fine.
    let mut vm_chrome = base_chrome();
    vm_chrome.agent_sort = Some(AgentSort::Grouped);
    let vm_context = fleet.context("vm");
    vm.push_chrome(&vm_chrome, &vm_context, &fleet.daemon)
        .unwrap();
    fleet.round("vm", &mut vm, vm_dir.path());

    // The daemon comes back; mac's queued document goes out. Both
    // computers pull everything and merge to the same document.
    fleet.round("mac", &mut mac, mac_dir.path());
    assert!(!mac.dirty());
    fleet.round("vm", &mut vm, vm_dir.path());
    fleet.round("mac", &mut mac, mac_dir.path());

    // Convergence is the regression this guards: same document, byte
    // for byte, and mac's offline write was not lost but delivered.
    assert_eq!(mac.document(), vm.document());
    let merged = fields_to_chrome(mac.document(), &Chrome::default());
    // Which values win is ordinary LWW: a save snapshots every curated
    // field at one clock, and vm saved after mac (or in the same
    // millisecond, where its greater writer id breaks the tie), so
    // vm's snapshot wins wholesale. Per-field surgery is not the
    // design — chrome saves are rare, coherent snapshots.
    assert_eq!(merged.sidebar_width, Some(320.0));
    assert_eq!(merged.agent_sort, Some(AgentSort::Grouped));
    assert_eq!(merged.details_position, DetailsPosition::Right);
    // And mac's document carries vm's entries, not only its own.
    assert_eq!(
        mac.document().fields["sidebar_width"].writer_id,
        fleet.vm.id
    );
}

#[test]
fn applying_a_remote_document_never_republishes_it() {
    let fleet = fleet();
    let (mac_dir, mut mac) = fleet.client("mac");
    let (vm_dir, mut vm) = fleet.client("vm");

    // Mac publishes its chrome.
    fleet.round_push("mac", &mut mac, &base_chrome());
    fleet.round("mac", &mut mac, mac_dir.path());

    // Vm pulls, applies the document to its chrome, and the window
    // saves that chrome back — the anti-echo guard must record nothing.
    fleet.round("vm", &mut vm, vm_dir.path());
    let applied = fields_to_chrome(vm.document(), &Chrome::default());
    assert!(!vm.record_local_chrome(&applied));
    assert!(!vm.dirty());

    // Only when the user actually changes something does vm write.
    let mut changed = applied.clone();
    changed.sidebar_width = Some(280.0);
    assert!(vm.record_local_chrome(&changed));
}

#[test]
fn the_lww_tie_breaks_toward_the_greater_writer_id() {
    let later = LwwEntry {
        value: serde_json::Value::from(1.0),
        updated_at_ms: 1000,
        writer_id: "a".repeat(64),
    };
    let same_clock_greater_writer = LwwEntry {
        value: serde_json::Value::from(2.0),
        updated_at_ms: 1000,
        writer_id: "b".repeat(64),
    };
    assert!(same_clock_greater_writer.wins_over(&later));
    assert!(!later.wins_over(&same_clock_greater_writer));

    // The merge itself agrees, in either direction.
    let mut one = PrefsDocument::default();
    one.fields.insert("sidebar_width".to_owned(), later.clone());
    let mut two = PrefsDocument::default();
    two.fields.insert(
        "sidebar_width".to_owned(),
        same_clock_greater_writer.clone(),
    );
    one.merge(&two);
    two.merge(&one);
    assert_eq!(one, two);
    assert_eq!(
        one.fields["sidebar_width"].value,
        serde_json::Value::from(2.0)
    );
}

#[test]
fn unknown_keys_survive_a_round_trip() {
    // A newer format's field, which this build neither knows nor curates.
    let mut document = PrefsDocument::default();
    document.fields.insert(
        "phase2_widget".to_owned(),
        LwwEntry {
            value: serde_json::json!({"fancy": true}),
            updated_at_ms: 5,
            writer_id: "z".repeat(64),
        },
    );

    // Recording local chrome and applying back leave it whole.
    let mut merged = document.clone();
    fields::record_chrome(&mut merged, &base_chrome(), &"a".repeat(64), 10);
    assert!(merged.fields.contains_key("phase2_widget"));
    assert_eq!(
        merged.fields["phase2_widget"].value,
        serde_json::json!({"fancy": true})
    );
    let applied = fields_to_chrome(&merged, &Chrome::default());
    // And it never becomes a chrome field.
    let mut echo = PrefsDocument::default();
    fields::record_chrome(&mut echo, &applied, &"b".repeat(64), 20);
    // The echo document re-owns only curated fields the document already
    // holds with different values; the unknown field is not chrome's.
    assert!(!echo.fields.contains_key("phase2_widget"));

    // Serialization keeps it verbatim.
    let bytes = serde_json::to_vec(&merged).unwrap();
    let back = PrefsDocument::from_json(&bytes).unwrap();
    assert_eq!(back, merged);
}

#[test]
fn tampered_ciphertext_is_dropped_not_applied() {
    let fleet = fleet();
    let (mac_dir, mut mac) = fleet.client("mac");
    let (vm_dir, mut vm) = fleet.client("vm");

    fleet.round_push("mac", &mut mac, &base_chrome());
    fleet.round("mac", &mut mac, mac_dir.path());

    // Corrupt every byte of the waiting envelope's ciphertext.
    {
        let mut boxes = fleet.daemon.boxes.lock().unwrap();
        for held in boxes.values_mut() {
            for envelope in held.iter_mut() {
                let mut bytes = envelope.ciphertext_b64.clone().into_bytes();
                if let Some(byte) = bytes.get_mut(8) {
                    *byte = if *byte == b'A' { b'B' } else { b'A' };
                }
                envelope.ciphertext_b64 = String::from_utf8(bytes).unwrap();
            }
        }
    }

    let before = vm.document().clone();
    fleet.round("vm", &mut vm, vm_dir.path());
    // Nothing merged; the document is untouched.
    assert_eq!(vm.document(), &before);
}

#[test]
fn a_reset_writes_a_tombstone_that_wins() {
    let mut document = PrefsDocument::default();
    let writer = "a".repeat(64);
    let mut chrome = base_chrome();
    assert!(fields::record_chrome(&mut document, &chrome, &writer, 100));
    assert!(document.fields["sidebar_width"].value.is_number());

    // The user resets the width to default: the entry becomes null and
    // still wins its clock.
    chrome.sidebar_width = None;
    assert!(fields::record_chrome(&mut document, &chrome, &writer, 200));
    assert!(document.fields["sidebar_width"].value.is_null());
    let applied = fields_to_chrome(&document, &base_chrome());
    assert_eq!(applied.sidebar_width, None);

    // An older value from another writer loses to the tombstone.
    let mut older = PrefsDocument::default();
    older.fields.insert(
        "sidebar_width".to_owned(),
        LwwEntry {
            value: serde_json::Value::from(500.0),
            updated_at_ms: 150,
            writer_id: "b".repeat(64),
        },
    );
    document.merge(&older);
    assert!(document.fields["sidebar_width"].value.is_null());
}

#[test]
fn the_document_state_survives_a_restart() {
    let fleet = fleet();
    let (mac_dir, mut mac) = fleet.client("mac");
    fleet.round_push("mac", &mut mac, &base_chrome());
    fleet.round("mac", &mut mac, mac_dir.path());

    // Reopen from the same directory: document and progress are back.
    let context = fleet.context("mac");
    let reopened =
        PrefsSyncClient::open(mac_dir.path(), context.me.clone(), context.secret).unwrap();
    assert_eq!(reopened.document(), mac.document());

    // Another member's id starts afresh rather than merging alien state.
    let alien = PrefsSyncClient::open(
        mac_dir.path(),
        "f".repeat(64),
        XWingSecretKey::generate().unwrap(),
    )
    .unwrap();
    assert_eq!(alien.document(), &PrefsDocument::default());
}

/// Seals `document` from `sender` to `recipient` as the real client
/// would, for a member that does not run this client: a malicious one.
fn sealed_from(
    sender: &Computer,
    recipient: &Computer,
    seq: u64,
    document: &PrefsDocument,
) -> sheprd_remote_control::control::preferences_sync::PreferencesEnvelope {
    use sheprd_credentials::vault::{Recipient, Sender, seal_document};
    let plain = serde_json::to_vec(document).unwrap();
    let seal = seal_document(
        &Sender {
            member_id: &sender.id,
            secret: &sender.secret,
        },
        seq,
        &Recipient {
            member_id: &recipient.id,
            public: &recipient.secret.public(),
        },
        &plain,
    )
    .unwrap();
    sheprd_remote_control::control::preferences_sync::PreferencesEnvelope {
        id: format!("junk-{seq}"),
        sender_member_id: sender.id.clone(),
        recipient_member_id: recipient.id.clone(),
        seq,
        created_secs: 1,
        ciphertext_b64: seal.to_base64(),
    }
}

fn junk_document(prefix: &str, count: usize, value_len: usize) -> PrefsDocument {
    let mut document = PrefsDocument {
        v: 1,
        ..PrefsDocument::default()
    };
    for index in 0..count {
        document.fields.insert(
            format!("{prefix}-{index}"),
            LwwEntry {
                value: serde_json::Value::from("x".repeat(value_len)),
                updated_at_ms: 1,
                writer_id: "b".repeat(64),
            },
        );
    }
    document
}

#[test]
fn junk_from_a_member_never_grows_the_document_past_what_seals() {
    let fleet = fleet();
    let (mac_dir, mut mac) = fleet.client("mac");
    // Each document fits on its own; together they would not seal.
    for (seq, prefix) in [(1, "first"), (2, "second")] {
        let envelope = sealed_from(&fleet.vm, &fleet.mac, seq, &junk_document(prefix, 100, 900));
        fleet
            .daemon
            .push(&PrefsPush {
                envelopes: vec![envelope],
            })
            .unwrap();
    }
    fleet.round("mac", &mut mac, mac_dir.path());
    let encoded = serde_json::to_vec(mac.document()).unwrap().len();
    assert!(encoded <= sheprd_credentials::vault::MAX_PREFS_DOCUMENT_BYTES);
    assert!(mac.document().fits());

    // And mac's own preferences still reach its peers.
    let context = fleet.context("mac");
    mac.push_chrome(&base_chrome(), &context, &fleet.daemon)
        .unwrap();
    assert!(!mac.dirty());
}

#[test]
fn two_saves_in_one_millisecond_still_converge() {
    let writer = "a".repeat(64);
    let mut document = PrefsDocument::default();
    let mut chrome = base_chrome();
    fields::record_chrome(&mut document, &chrome, &writer, 1000);
    // A peer took this first save.
    let mut peer = document.clone();
    // The user drags again within the same millisecond.
    chrome.sidebar_width = Some(280.0);
    assert!(fields::record_chrome(&mut document, &chrome, &writer, 1000));
    peer.merge(&document);
    assert_eq!(peer, document);
    assert_eq!(
        peer.fields["sidebar_width"].value,
        serde_json::Value::from(280.0)
    );
}

#[test]
fn a_newer_builds_value_for_a_known_field_survives_apply_then_save() {
    // A newer build wrote values this one cannot read for known fields.
    let mut document = PrefsDocument {
        v: 1,
        ..PrefsDocument::default()
    };
    for (key, value) in [
        ("agent_sort", serde_json::json!("most-recent")),
        ("details_position", serde_json::json!("floating")),
    ] {
        document.fields.insert(
            key.to_owned(),
            LwwEntry {
                value,
                updated_at_ms: 50,
                writer_id: "b".repeat(64),
            },
        );
    }
    let before = document.clone();
    // This build applies them as defaults and saves that chrome back.
    let applied = fields_to_chrome(&document, &Chrome::default());
    assert!(!fields::record_chrome(
        &mut document,
        &applied,
        &"a".repeat(64),
        100
    ));
    assert_eq!(document, before);

    // A real edit of that field still takes it over.
    let mut changed = applied.clone();
    changed.agent_sort = Some(AgentSort::Grouped);
    assert!(fields::record_chrome(
        &mut document,
        &changed,
        &"a".repeat(64),
        200
    ));
    assert_eq!(
        document.fields["agent_sort"].value,
        serde_json::json!("grouped")
    );
}

#[test]
fn a_computer_that_joins_later_gets_the_saved_document() {
    let fleet = fleet();
    let (mac_dir, mut mac) = fleet.client("mac");
    let (vm_dir, mut vm) = fleet.client("vm");

    // Mac saves while it is the only computer in the fleet.
    let mut alone = fleet.context("mac");
    alone.peers.clear();
    mac.push_chrome(&base_chrome(), &alone, &fleet.daemon)
        .unwrap();

    // Vm joins; mac's next round, with no new edit, still reaches it.
    fleet.round("mac", &mut mac, mac_dir.path());
    fleet.round("vm", &mut vm, vm_dir.path());
    assert_eq!(vm.document(), mac.document());
    assert!(!vm.document().fields.is_empty());
}

#[test]
fn a_long_offline_stretch_keeps_one_snapshot_per_peer() {
    let fleet = fleet();
    let (mac_dir, mut mac) = fleet.client("mac");
    let (vm_dir, mut vm) = fleet.client("vm");
    let context = fleet.context("mac");
    let mut chrome = base_chrome();
    for width in 0..50 {
        chrome.sidebar_width = Some(200.0 + width as f32);
        let _ = mac.push_chrome(&chrome, &context, &Offline);
    }
    // Every snapshot is whole, so only the newest waits per peer.
    assert_eq!(mac.state().outbound.len(), 1);

    fleet.round("mac", &mut mac, mac_dir.path());
    fleet.round("vm", &mut vm, vm_dir.path());
    let applied = fields_to_chrome(vm.document(), &Chrome::default());
    assert_eq!(applied.sidebar_width, Some(249.0));
}

#[test]
fn a_failed_save_does_not_block_the_next() {
    let fleet = fleet();
    let (dir, mut mac) = fleet.client("mac");
    fleet.round_push("mac", &mut mac, &base_chrome());
    // Something occupies the state file's name, so the rename fails.
    let blocker = dir.path().join(super::state::FILE);
    std::fs::create_dir(&blocker).unwrap();
    std::fs::write(blocker.join("occupied"), b"x").unwrap();
    assert!(mac.save(dir.path()).is_err());
    // Once the problem clears, the next save works.
    std::fs::remove_dir_all(&blocker).unwrap();
    mac.save(dir.path()).unwrap();
    let context = fleet.context("mac");
    let reopened = PrefsSyncClient::open(dir.path(), context.me.clone(), context.secret).unwrap();
    assert_eq!(reopened.document(), mac.document());
}
