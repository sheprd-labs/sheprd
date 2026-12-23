use crate::vault::{
    Error, PrefsSeal, Recipient, Sender, XWingSecretKey, open_document, seal_document,
};

struct Members {
    phone: XWingSecretKey,
    mac: XWingSecretKey,
    vm: XWingSecretKey,
}

fn members() -> Members {
    Members {
        phone: XWingSecretKey::generate().unwrap(),
        mac: XWingSecretKey::generate().unwrap(),
        vm: XWingSecretKey::generate().unwrap(),
    }
}

fn seal(m: &Members, plaintext: &[u8]) -> PrefsSeal {
    let mac = m.mac.public();
    seal_document(
        &Sender {
            member_id: "phone-a",
            secret: &m.phone,
        },
        7,
        &Recipient {
            member_id: "mac",
            public: &mac,
        },
        plaintext,
    )
    .unwrap()
}

#[test]
fn the_recipient_opens_and_authenticates_the_sender() {
    let m = members();
    let sealed = seal(&m, b"{\"v\":1,\"fields\":{}}");
    let (sender, plain) = open_document(&sealed, "mac", &m.mac, &m.phone.public()).unwrap();
    assert_eq!(sender, "phone-a");
    assert_eq!(&plain[..], b"{\"v\":1,\"fields\":{}}");
}

#[test]
fn another_member_cannot_open() {
    let m = members();
    let sealed = seal(&m, b"prefs");
    assert!(open_document(&sealed, "vm", &m.vm, &m.phone.public()).is_err());
    // The right member with the wrong sender key fails authentication.
    assert!(open_document(&sealed, "mac", &m.mac, &m.vm.public()).is_err());
}

#[test]
fn tampered_ciphertext_never_opens() {
    let m = members();
    let sealed = seal(&m, b"prefs-document");
    let bytes = sealed.0.clone();
    // Flip a byte in the payload tail, in the wrap, and in the prefix.
    for at in [
        bytes.len() - 1,
        bytes.len() / 2,
        bytes.len().saturating_sub(40),
    ] {
        let mut copy = bytes.clone();
        copy[at] ^= 1;
        assert!(open_document(&PrefsSeal(copy), "mac", &m.mac, &m.phone.public()).is_err());
    }
    // Truncated and extended.
    let short = PrefsSeal(bytes[..bytes.len() - 3].to_vec());
    assert!(open_document(&short, "mac", &m.mac, &m.phone.public()).is_err());
    let mut long = bytes.clone();
    long.extend_from_slice(&[0; 4]);
    assert!(open_document(&PrefsSeal(long), "mac", &m.mac, &m.phone.public()).is_err());
}

#[test]
fn base64_round_trips_and_bounds_hold() {
    let m = members();
    let sealed = seal(&m, b"x");
    let text = sealed.to_base64();
    let back = PrefsSeal::from_base64(&text).unwrap();
    assert_eq!(back, sealed);
    assert!(PrefsSeal::from_base64("not base64 !!!").is_err());
    // A document over the bound is never sealed.
    let big = vec![0u8; crate::vault::MAX_PREFS_DOCUMENT_BYTES + 1];
    let mac = m.mac.public();
    assert!(matches!(
        seal_document(
            &Sender {
                member_id: "phone-a",
                secret: &m.phone,
            },
            1,
            &Recipient {
                member_id: "mac",
                public: &mac,
            },
            &big,
        ),
        Err(Error::Seal)
    ));
}

#[test]
fn a_seal_binds_its_sequence_and_recipient() {
    let m = members();
    let sealed = seal(&m, b"bound");
    // Rewriting the sequence byte inside the header must fail the AAD.
    let mut bytes = sealed.0.clone();
    // Layout: version(1) sender_len(2) sender sequence(8). The sender id
    // "phone-a" is 7 bytes, so the sequence starts at 1 + 2 + 7 = 10.
    bytes[17] ^= 1;
    assert!(open_document(&PrefsSeal(bytes), "mac", &m.mac, &m.phone.public()).is_err());
}

#[test]
fn multi_segment_documents_stream() {
    let m = members();
    // Just past one segment, so the STREAM chaining is exercised while
    // staying under the document bound.
    let plaintext = vec![b'a'; crate::vault::SEGMENT_LEN + 100];
    let mac = m.mac.public();
    let sealed = seal_document(
        &Sender {
            member_id: "phone-a",
            secret: &m.phone,
        },
        3,
        &Recipient {
            member_id: "mac",
            public: &mac,
        },
        &plaintext,
    )
    .unwrap();
    let (_, plain) = open_document(&sealed, "mac", &m.mac, &m.phone.public()).unwrap();
    assert_eq!(&plain[..], &plaintext[..]);
}
