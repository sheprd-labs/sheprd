use super::*;

fn member_id(seed: u8) -> MemberId {
    MemberId::from([seed; 32])
}

fn envelope(sender: u8, recipient: u8, seq: u64) -> PreferencesEnvelope {
    PreferencesEnvelope {
        id: format!("env-{sender}-{seq}"),
        sender_member_id: member_id(sender).to_string(),
        recipient_member_id: member_id(recipient).to_string(),
        seq,
        created_secs: 1_700_000_000,
        ciphertext_b64: STANDARD.encode(b"sealed"),
    }
}

fn entry(value: serde_json::Value, ms: u64, writer: u8) -> LwwEntry {
    LwwEntry {
        value,
        updated_at_ms: ms,
        writer_id: member_id(writer).to_string(),
    }
}

#[test]
fn a_well_formed_envelope_checks() {
    let envelope = envelope(1, 2, 1);
    let decoded = envelope.check().unwrap();
    assert_eq!(decoded, "sealed".len());
    assert_eq!(envelope.sender().unwrap(), member_id(1));
    assert_eq!(envelope.recipient().unwrap(), member_id(2));
}

#[test]
fn an_envelope_refuses_a_bad_shape() {
    let mut bad = envelope(1, 2, 1);
    bad.id = String::new();
    assert_eq!(bad.check(), Err(EnvelopeError::Id));
    let mut bad = envelope(1, 2, 1);
    bad.id = "white space".to_string();
    assert_eq!(bad.check(), Err(EnvelopeError::Id));
    let mut bad = envelope(1, 2, 1);
    bad.sender_member_id = "not hex".to_string();
    assert_eq!(bad.check(), Err(EnvelopeError::Member));
    let mut bad = envelope(1, 2, 1);
    bad.recipient_member_id = bad.sender_member_id.clone();
    assert_eq!(bad.check(), Err(EnvelopeError::SelfAddressed));
    let mut bad = envelope(1, 2, 1);
    bad.seq = 0;
    assert_eq!(bad.check(), Err(EnvelopeError::Seq));
    let mut bad = envelope(1, 2, 1);
    bad.ciphertext_b64 = "!!!not base64!!!".to_string();
    assert_eq!(bad.check(), Err(EnvelopeError::Ciphertext));
    let mut bad = envelope(1, 2, 1);
    bad.ciphertext_b64 = String::new();
    assert_eq!(bad.check(), Err(EnvelopeError::Ciphertext));
}

#[test]
fn ciphertext_over_the_bound_is_refused() {
    let mut big = envelope(1, 2, 1);
    big.ciphertext_b64 = STANDARD.encode(vec![0u8; MAX_ENVELOPE_BYTES + 1]);
    assert_eq!(big.check(), Err(EnvelopeError::Ciphertext));
}

#[test]
fn debug_shows_the_length_never_the_ciphertext() {
    let envelope = envelope(1, 2, 1);
    let shown = format!("{envelope:?}");
    assert!(shown.contains("ciphertext_len"));
    assert!(!shown.contains(&envelope.ciphertext_b64));
}

#[test]
fn the_later_clock_wins_the_merge() {
    let mut document = PrefsDocument {
        v: 1,
        fields: [(
            "sidebar_width".to_string(),
            entry(serde_json::json!(308.0), 1000, 1),
        )]
        .into_iter()
        .collect(),
    };
    let newer = PrefsDocument {
        v: 1,
        fields: [(
            "sidebar_width".to_string(),
            entry(serde_json::json!(412.0), 2000, 2),
        )]
        .into_iter()
        .collect(),
    };
    document.merge(&newer);
    assert_eq!(
        document.fields["sidebar_width"].value,
        serde_json::json!(412.0)
    );
    assert_eq!(document.fields["sidebar_width"].updated_at_ms, 2000);

    // An older clock never overwrites the winner.
    let older = PrefsDocument {
        v: 1,
        fields: [(
            "sidebar_width".to_string(),
            entry(serde_json::json!(100.0), 500, 1),
        )]
        .into_iter()
        .collect(),
    };
    document.merge(&older);
    assert_eq!(
        document.fields["sidebar_width"].value,
        serde_json::json!(412.0)
    );
}

#[test]
fn equal_timestamps_break_toward_the_greater_writer() {
    let mut document = PrefsDocument::default();
    // Writers 1 and 2 on the same tick: the greater writer id (2) wins.
    let first = PrefsDocument {
        v: 1,
        fields: [(
            "agent_sort".to_string(),
            entry(serde_json::json!("a"), 1000, 1),
        )]
        .into_iter()
        .collect(),
    };
    let second = PrefsDocument {
        v: 1,
        fields: [(
            "agent_sort".to_string(),
            entry(serde_json::json!("b"), 1000, 2),
        )]
        .into_iter()
        .collect(),
    };
    document.merge(&first);
    document.merge(&second);
    assert_eq!(document.fields["agent_sort"].value, serde_json::json!("b"));

    // The merge is deterministic in either order: same winner.
    let mut reversed = PrefsDocument::default();
    reversed.merge(&second);
    reversed.merge(&first);
    assert_eq!(reversed.fields["agent_sort"].value, serde_json::json!("b"));
    assert_eq!(document, reversed);
}

#[test]
fn unknown_fields_survive_a_merge_round_trip() {
    // A newer member writes keys this build does not know; an older
    // member merges, keeps them, and its re-push carries them on.
    let mut older = PrefsDocument {
        v: 1,
        fields: [(
            "sidebar_width".to_string(),
            entry(serde_json::json!(308.0), 1000, 1),
        )]
        .into_iter()
        .collect(),
    };
    let newer = PrefsDocument {
        v: 2,
        fields: [
            (
                "sidebar_width".to_string(),
                entry(serde_json::json!(308.0), 900, 2),
            ),
            (
                "chat_rail_collapsed".to_string(),
                entry(serde_json::json!(true), 2000, 2),
            ),
        ]
        .into_iter()
        .collect(),
    };
    older.merge(&newer);
    // The known key kept its winner; the unknown key was taken whole.
    assert_eq!(older.fields["sidebar_width"].updated_at_ms, 1000);
    assert_eq!(
        older.fields["chat_rail_collapsed"].value,
        serde_json::json!(true)
    );
    // `v` follows the higher document's.
    assert_eq!(older.v, 2);
    // And a re-encoded round trip still holds the unknown key.
    let bytes = serde_json::to_vec(&older).unwrap();
    let again = PrefsDocument::from_json(&bytes).unwrap();
    assert_eq!(again, older);
}

#[test]
fn a_tombstone_wins_its_clock() {
    let mut document = PrefsDocument {
        v: 1,
        fields: [(
            "details_position".to_string(),
            entry(serde_json::json!("right"), 3000, 1),
        )]
        .into_iter()
        .collect(),
    };
    // Writer 2 reset the field later: the tombstone wins, and the key is
    // still carried rather than dropped.
    let reset = PrefsDocument {
        v: 1,
        fields: [(
            "details_position".to_string(),
            entry(serde_json::Value::Null, 4000, 2),
        )]
        .into_iter()
        .collect(),
    };
    document.merge(&reset);
    assert!(document.fields["details_position"].value.is_null());
    assert_eq!(document.fields["details_position"].updated_at_ms, 4000);
}

#[test]
fn offline_disjoint_edits_converge() {
    // Two members start from the same document, edit disjoint keys while
    // offline, and must agree once both pushes merged, in either order.
    let base = PrefsDocument {
        v: 1,
        fields: [(
            "sidebar_width".to_string(),
            entry(serde_json::json!(308.0), 1000, 1),
        )]
        .into_iter()
        .collect(),
    };
    let mut one = base.clone();
    one.fields.insert(
        "sidebar_split".to_string(),
        entry(serde_json::json!(0.4), 2000, 1),
    );
    let mut two = base.clone();
    two.fields.insert(
        "agent_sort".to_string(),
        entry(serde_json::json!("recency"), 1500, 2),
    );

    let mut merged_one = one.clone();
    merged_one.merge(&two);
    let mut merged_two = two.clone();
    merged_two.merge(&one);
    assert_eq!(merged_one, merged_two);
    assert_eq!(merged_one.fields.len(), 3);
    assert_eq!(
        merged_one.fields["sidebar_width"].value,
        serde_json::json!(308.0)
    );
    assert_eq!(
        merged_one.fields["agent_sort"].value,
        serde_json::json!("recency")
    );
}

#[test]
fn a_document_refuses_bad_keys_and_counts_bounds() {
    let mut document = PrefsDocument::default();
    document
        .fields
        .insert(String::new(), entry(serde_json::json!(1), 1, 1));
    let bytes = serde_json::to_vec(&document).unwrap();
    assert!(PrefsDocument::from_json(&bytes).is_none());
    assert!(!document.fits());

    let mut document = PrefsDocument::default();
    document.fields.insert(
        "k".repeat(MAX_FIELD_KEY + 1),
        entry(serde_json::json!(1), 1, 1),
    );
    assert!(!document.fits());

    let mut document = PrefsDocument::default();
    for index in 0..MAX_FIELDS {
        document.fields.insert(
            format!("key-{index}"),
            entry(serde_json::json!(index), 1, 1),
        );
    }
    assert!(document.fits());
    document.fields.insert(
        "one-too-many".to_string(),
        entry(serde_json::json!(0), 1, 1),
    );
    assert!(!document.fits());
}

#[test]
fn a_document_over_the_field_bound_does_not_parse() {
    // The wire bound holds on the receive path too, not only for writers:
    // a member stuffing a document with junk keys is refused whole.
    let mut document = PrefsDocument::default();
    for index in 0..=MAX_FIELDS {
        document.fields.insert(
            format!("junk-{index}"),
            entry(serde_json::json!(index), 1, 1),
        );
    }
    let bytes = serde_json::to_vec(&document).unwrap();
    assert!(PrefsDocument::from_json(&bytes).is_none());
    document.fields.remove("junk-0");
    let bytes = serde_json::to_vec(&document).unwrap();
    assert!(PrefsDocument::from_json(&bytes).is_some());
}

#[test]
fn a_push_checks_every_envelope() {
    let mut push = PrefsPush {
        envelopes: vec![envelope(1, 2, 1)],
    };
    assert_eq!(push.check(), Ok(()));
    push.envelopes[0].seq = 0;
    assert_eq!(push.check(), Err(EnvelopeError::Seq));
    let empty = PrefsPush::default();
    assert_eq!(empty.check(), Err(EnvelopeError::Id));
}

#[test]
fn sender_seqs_validates_members_and_bounds() {
    let mut seqs = BTreeMap::new();
    seqs.insert(member_id(1).to_string(), 42u64);
    let parsed = sender_seqs(&seqs).unwrap();
    assert_eq!(parsed.get(&member_id(1)), Some(&42));
    let mut bad = BTreeMap::new();
    bad.insert("not hex".to_string(), 1);
    assert_eq!(sender_seqs(&bad), Err(EnvelopeError::Member));
    let mut many = BTreeMap::new();
    for index in 0..=MAX_SENDERS {
        many.insert(member_id(index as u8 + 10).to_string(), 0);
    }
    if many.len() > MAX_SENDERS {
        assert_eq!(sender_seqs(&many), Err(EnvelopeError::Member));
    }
}
