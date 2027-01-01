//! Sealed preferences documents between fleet members
//! (`sheprd.preferences.sync.v1`), beside the vault update seal in
//! `sync.rs` and never the same bytes: a document sealed for one
//! namespace opens in no other, since the domain constant enters every
//! derivation and every piece of associated data.
//!
//! The construction is the vault update's: a fresh content key seals the
//! document in `XChaCha20-Poly1305` STREAM segments, wrapped once per
//! recipient under a key derived from an X-Wing encapsulation to the
//! recipient and a static X25519 agreement with the sender, as HPKE's
//! auth mode. The envelope is a flat byte string the preferences sync
//! wire type carries in its `ciphertext_b64`; daemons never open it.

use super::{
    Error, Result,
    sync::{PREFIX_LEN, Recipient, SEGMENT_LEN, Sender},
    xwing::{XWingPublicKey, XWingSecretKey, derive},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chacha20poly1305::{
    KeyInit as _, XChaCha20Poly1305,
    aead::{Aead as _, Payload},
};
use zeroize::Zeroizing;

/// Names a preferences document in every derivation and associated data.
pub const PREFS_INFO: &[u8] = b"sheprd.preferences.sync.v1";
/// The most a sealed document's plaintext may hold: UI preferences are a
/// handful of small fields, so a fraction of a vault update's room.
pub const MAX_DOCUMENT_BYTES: usize = 128 * 1024;
const TAG_LEN: usize = 16;

/// The sealed document as the wire carries it: a flat byte string, since
/// unlike a vault update it is wrapped for exactly one recipient.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefsSeal(pub Vec<u8>);

// Wire layout, every integer big-endian:
//   version      1 byte, 1
//   sender_len   2 bytes, then the sender member id
//   sequence     8 bytes
//   kem_len      2 bytes, then the X-Wing ciphertext
//   wrap_len     2 bytes, then nonce || sealed content key
//   prefix       19 bytes, the STREAM nonce prefix
//   payload      the rest: sealed segments, back to back

fn put_len_prefixed(out: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    let len = u16::try_from(bytes.len()).map_err(|_| Error::Seal)?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn take_len_prefixed<'a>(input: &mut &'a [u8]) -> Result<&'a [u8]> {
    if input.len() < 2 {
        return Err(Error::Open);
    }
    let (len, rest) = input.split_at(2);
    let len = u16::from_be_bytes([len[0], len[1]]) as usize;
    if rest.len() < len {
        return Err(Error::Open);
    }
    let (bytes, tail) = rest.split_at(len);
    *input = tail;
    Ok(bytes)
}

fn cipher(key: &[u8; 32]) -> Result<XChaCha20Poly1305> {
    XChaCha20Poly1305::new_from_slice(key).map_err(|_| Error::Seal)
}

fn wrap_info(
    sender: &str,
    sender_public: &XWingPublicKey,
    recipient: &str,
    public: &XWingPublicKey,
) -> Vec<u8> {
    let mut info = PREFS_INFO.to_vec();
    for part in [
        b"\0wrap\0".as_slice(),
        sender.as_bytes(),
        b"\0",
        recipient.as_bytes(),
        b"\0",
    ] {
        info.extend_from_slice(part);
    }
    info.extend_from_slice(&sender_public.to_bytes());
    info.extend_from_slice(&public.to_bytes());
    info
}

/// Binds the payload to its sender, sequence, and recipient, so a daemon
/// cannot replay it under another sequence or hand it to another member.
fn header_aad(sender: &str, sequence: u64, recipient: &str) -> Vec<u8> {
    let mut aad = PREFS_INFO.to_vec();
    aad.push(0);
    aad.extend_from_slice(sender.as_bytes());
    aad.push(0);
    aad.extend_from_slice(&sequence.to_be_bytes());
    aad.push(0);
    aad.extend_from_slice(recipient.as_bytes());
    aad
}

/// STREAM over `input`: seals plaintext when `seal`, else opens segments.
fn stream(
    key: &[u8; 32],
    prefix: &[u8; PREFIX_LEN],
    aad: &[u8],
    input: &[u8],
    seal: bool,
) -> Result<Zeroizing<Vec<u8>>> {
    let cipher = cipher(key)?;
    let chunk = if seal {
        SEGMENT_LEN
    } else {
        SEGMENT_LEN + TAG_LEN
    };
    if !seal && input.len() < TAG_LEN {
        return Err(Error::Open);
    }
    let count = input.len().div_ceil(chunk).max(1);
    let mut out = Zeroizing::new(Vec::with_capacity(input.len() + count * TAG_LEN));
    for index in 0..count {
        let start = index * chunk;
        let segment = &input[start..input.len().min(start + chunk)];
        let counter = u32::try_from(index).map_err(|_| Error::Seal)?;
        let mut nonce = [0; 24];
        nonce[..PREFIX_LEN].copy_from_slice(prefix);
        nonce[PREFIX_LEN..PREFIX_LEN + 4].copy_from_slice(&counter.to_be_bytes());
        nonce[23] = u8::from(index + 1 == count);
        let payload = Payload { msg: segment, aad };
        let piece = if seal {
            cipher
                .encrypt((&nonce).into(), payload)
                .map_err(|_| Error::Seal)?
        } else {
            cipher
                .decrypt((&nonce).into(), payload)
                .map_err(|_| Error::Open)?
        };
        out.extend_from_slice(&piece);
    }
    Ok(out)
}

/// Seals `plaintext` from `sender` for the one `recipient`. The plaintext
/// is a serialized `PrefsDocument`; this layer never parses it.
pub fn seal_document(
    sender: &Sender<'_>,
    sequence: u64,
    recipient: &Recipient<'_>,
    plaintext: &[u8],
) -> Result<PrefsSeal> {
    if plaintext.len() > MAX_DOCUMENT_BYTES {
        return Err(Error::Seal);
    }
    let mut content = Zeroizing::new([0; 32]);
    getrandom::fill(&mut *content).map_err(Error::Random)?;
    let sender_public = sender.secret.public();
    let (kem, shared) = recipient.public.encapsulate()?;
    let auth = sender.secret.agree(recipient.public)?;
    let ikm = Zeroizing::new([&shared[..], &auth[..]].concat());
    let info = wrap_info(
        sender.member_id,
        &sender_public,
        recipient.member_id,
        recipient.public,
    );
    let wrap = derive(&kem, &ikm, &info)?;
    let mut nonce = [0; 24];
    getrandom::fill(&mut nonce).map_err(Error::Random)?;
    let wrapped = cipher(&wrap)?
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: &content[..],
                aad: &info,
            },
        )
        .map_err(|_| Error::Seal)?;
    let mut prefix = [0; PREFIX_LEN];
    getrandom::fill(&mut prefix).map_err(Error::Random)?;
    let aad = header_aad(sender.member_id, sequence, recipient.member_id);
    let body = stream(&content, &prefix, &aad, plaintext, true)?;

    let mut out = Vec::new();
    out.push(1u8);
    put_len_prefixed(&mut out, sender.member_id.as_bytes())?;
    out.extend_from_slice(&sequence.to_be_bytes());
    put_len_prefixed(&mut out, &kem)?;
    put_len_prefixed(&mut out, &[&nonce[..], &wrapped[..]].concat())?;
    out.extend_from_slice(&prefix);
    out.extend_from_slice(&body);
    Ok(PrefsSeal(out))
}

/// Opens a sealed document for the member `me_id`, checking it came from
/// the member whose recipient key is `sender_public`. Returns the
/// plaintext and the sender member id the seal binds.
pub fn open_document(
    seal: &PrefsSeal,
    me_id: &str,
    me: &XWingSecretKey,
    sender_public: &XWingPublicKey,
) -> Result<(String, Zeroizing<Vec<u8>>)> {
    let mut input: &[u8] = &seal.0;
    if input.is_empty() || input[0] != 1 {
        return Err(Error::Open);
    }
    input = &input[1..];
    let sender_bytes = take_len_prefixed(&mut input)?;
    let sender = std::str::from_utf8(sender_bytes).map_err(|_| Error::Open)?;
    if input.len() < 8 {
        return Err(Error::Open);
    }
    let (sequence, rest) = input.split_at(8);
    let sequence = u64::from_be_bytes(sequence.try_into().map_err(|_| Error::Open)?);
    input = rest;
    let kem = take_len_prefixed(&mut input)?;
    let wrapped = take_len_prefixed(&mut input)?;
    if input.len() < PREFIX_LEN {
        return Err(Error::Open);
    }
    let (prefix, body) = input.split_at(PREFIX_LEN);
    let prefix: [u8; PREFIX_LEN] = prefix.try_into().map_err(|_| Error::Open)?;

    let shared = me.decapsulate(kem)?;
    let auth = me.agree(sender_public)?;
    let ikm = Zeroizing::new([&shared[..], &auth[..]].concat());
    let info = wrap_info(sender, sender_public, me_id, &me.public());
    let wrap = derive(kem, &ikm, &info)?;
    let (nonce, sealed) = wrapped.split_at_checked(24).ok_or(Error::Open)?;
    let nonce: &[u8; 24] = nonce.try_into().map_err(|_| Error::Open)?;
    let content = Zeroizing::new(
        cipher(&wrap)?
            .decrypt(
                nonce.into(),
                Payload {
                    msg: sealed,
                    aad: &info,
                },
            )
            .map_err(|_| Error::Open)?,
    );
    let content: &[u8; 32] = content.as_slice().try_into().map_err(|_| Error::Open)?;
    let aad = header_aad(sender, sequence, me_id);
    let plain = stream(content, &prefix, &aad, body, false)?;
    if plain.len() > MAX_DOCUMENT_BYTES {
        return Err(Error::Open);
    }
    Ok((sender.to_owned(), plain))
}

/// The wire type these seals travel in carries them base64.
impl PrefsSeal {
    /// Reads a seal from standard base64.
    pub fn from_base64(text: &str) -> Result<Self> {
        Ok(Self(STANDARD.decode(text).map_err(Error::Encoding)?))
    }

    /// Standard base64, for `ciphertext_b64`.
    #[must_use]
    pub fn to_base64(&self) -> String {
        STANDARD.encode(&self.0)
    }
}
