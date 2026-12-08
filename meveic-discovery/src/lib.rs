//! MEVEIC discovery protocol: two fixed-format UDP packets.
//!
//! Probe (scanner -> device), padded to `PROBE_LEN` bytes:
//!   "MVQ" | version(1) | nonce(16) | HMAC-SHA256(32) | zero padding
//!   signature covers: "MVQ" + version + nonce
//!
//! Reply (device -> scanner):
//!   "MVR" | version(1) | nonce(16) | json_len(2, BE) | json | HMAC-SHA256(32)
//!   signature covers: "MVR" + version + nonce + json
//!
//! A reply is never larger than the probe that caused it.

use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;

pub mod responder;
#[cfg(feature = "server")]
pub mod server;

pub const DEFAULT_PORT: u16 = 47117;
pub const VERSION: u8 = 1;
pub const PROBE_LEN: usize = 512;
pub const MAX_PACKET: usize = 512;

const MAGIC_PROBE: &[u8; 3] = b"MVQ";
const MAGIC_REPLY: &[u8; 3] = b"MVR";
const NONCE_LEN: usize = 16;
const MAC_LEN: usize = 32;
const PROBE_HEAD: usize = 3 + 1 + NONCE_LEN; // 20
const REPLY_HEAD: usize = 3 + 1 + NONCE_LEN + 2; // 22

pub type Nonce = [u8; NONCE_LEN];

/// Who a device says it is. Serialised as the reply JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub product: String,
    pub model: String,
    pub serial: String,
    pub hostname: String,
    pub version: String,
    pub mac: String,
    pub ips: Vec<String>,
    pub http_port: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    TooShort,
    BadMagic,
    UnknownVersion,
    BadSignature,
    BadJson,
    TooLarge,
}

fn mac_of(secret: &[u8], parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(secret).expect("HMAC takes any key length");
    for p in parts {
        m.update(p);
    }
    m
}

fn sign(secret: &[u8], parts: &[&[u8]]) -> [u8; MAC_LEN] {
    mac_of(secret, parts).finalize().into_bytes().into()
}

fn verify(secret: &[u8], parts: &[&[u8]], tag: &[u8]) -> bool {
    let want = sign(secret, parts);
    want.ct_eq(tag).into()
}

pub fn new_nonce() -> Nonce {
    let mut n = [0u8; NONCE_LEN];
    rand::thread_rng().fill_bytes(&mut n);
    n
}

/// Build a signed probe, zero padded to `PROBE_LEN`.
pub fn build_probe(secret: &[u8], nonce: &Nonce) -> Vec<u8> {
    let mut p = Vec::with_capacity(PROBE_LEN);
    p.extend_from_slice(MAGIC_PROBE);
    p.push(VERSION);
    p.extend_from_slice(nonce);
    let tag = sign(secret, &[&p[..PROBE_HEAD]]);
    p.extend_from_slice(&tag);
    p.resize(PROBE_LEN, 0);
    p
}

/// Device side: check a probe. Returns its nonce only if everything is valid.
/// Any failure means "stay silent".
pub fn parse_probe(secret: &[u8], buf: &[u8]) -> Result<Nonce, Error> {
    if buf.len() < PROBE_HEAD + MAC_LEN {
        return Err(Error::TooShort);
    }
    if &buf[..3] != MAGIC_PROBE {
        return Err(Error::BadMagic);
    }
    if buf[3] != VERSION {
        return Err(Error::UnknownVersion);
    }
    if !verify(secret, &[&buf[..PROBE_HEAD]], &buf[PROBE_HEAD..PROBE_HEAD + MAC_LEN]) {
        return Err(Error::BadSignature);
    }
    let mut n = [0u8; NONCE_LEN];
    n.copy_from_slice(&buf[4..4 + NONCE_LEN]);
    Ok(n)
}

/// Device side: build a signed reply. Fails if it would exceed `max_len`
/// (pass the probe's length so a reply is never bigger than the probe).
pub fn build_reply(
    secret: &[u8],
    nonce: &Nonce,
    id: &Identity,
    max_len: usize,
) -> Result<Vec<u8>, Error> {
    let json = serde_json::to_vec(id).map_err(|_| Error::BadJson)?;
    let total = REPLY_HEAD + json.len() + MAC_LEN;
    if total > max_len.min(MAX_PACKET) || json.len() > u16::MAX as usize {
        return Err(Error::TooLarge);
    }
    let mut p = Vec::with_capacity(total);
    p.extend_from_slice(MAGIC_REPLY);
    p.push(VERSION);
    p.extend_from_slice(nonce);
    p.extend_from_slice(&(json.len() as u16).to_be_bytes());
    p.extend_from_slice(&json);
    let tag = sign(secret, &[&p[..]]);
    p.extend_from_slice(&tag);
    Ok(p)
}

/// Scanner side: check a reply against the nonce it just sent.
pub fn parse_reply(secret: &[u8], buf: &[u8], expect: &Nonce) -> Result<Identity, Error> {
    if buf.len() < REPLY_HEAD + MAC_LEN {
        return Err(Error::TooShort);
    }
    if &buf[..3] != MAGIC_REPLY {
        return Err(Error::BadMagic);
    }
    if buf[3] != VERSION {
        return Err(Error::UnknownVersion);
    }
    if buf[4..4 + NONCE_LEN].ct_eq(expect).unwrap_u8() == 0 {
        return Err(Error::BadSignature);
    }
    let jl = u16::from_be_bytes([buf[20], buf[21]]) as usize;
    let end = REPLY_HEAD + jl;
    if buf.len() < end + MAC_LEN {
        return Err(Error::TooShort);
    }
    if !verify(secret, &[&buf[..end]], &buf[end..end + MAC_LEN]) {
        return Err(Error::BadSignature);
    }
    serde_json::from_slice(&buf[REPLY_HEAD..end]).map_err(|_| Error::BadJson)
}

/// Read the nonce out of a reply without verifying it (used to match a
/// reply to the probe that caused it, before checking the signature).
pub fn reply_nonce(buf: &[u8]) -> Option<Nonce> {
    if buf.len() < REPLY_HEAD + MAC_LEN || &buf[..3] != MAGIC_REPLY {
        return None;
    }
    let mut n = [0u8; NONCE_LEN];
    n.copy_from_slice(&buf[4..4 + NONCE_LEN]);
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> Identity {
        Identity {
            product: "MEVEIC".into(),
            model: "SP2004".into(),
            serial: "SN0001".into(),
            hostname: "meveic-sn0001".into(),
            version: "1.2.3".into(),
            mac: "aa:bb:cc:dd:ee:ff".into(),
            ips: vec!["10.10.10.5".into()],
            http_port: 80,
        }
    }

    #[test]
    fn probe_is_512_and_roundtrips() {
        let n = new_nonce();
        let p = build_probe(b"secret", &n);
        assert_eq!(p.len(), PROBE_LEN);
        assert_eq!(parse_probe(b"secret", &p), Ok(n));
    }

    #[test]
    fn wrong_secret_rejected() {
        let p = build_probe(b"secret", &new_nonce());
        assert_eq!(parse_probe(b"other", &p), Err(Error::BadSignature));
    }

    #[test]
    fn garbage_and_short_rejected() {
        assert_eq!(parse_probe(b"s", b"hello"), Err(Error::TooShort));
        let mut p = build_probe(b"s", &new_nonce());
        p[0] = b'X';
        assert_eq!(parse_probe(b"s", &p), Err(Error::BadMagic));
        let mut p = build_probe(b"s", &new_nonce());
        p[3] = 9;
        assert_eq!(parse_probe(b"s", &p), Err(Error::UnknownVersion));
    }

    #[test]
    fn tampered_nonce_rejected() {
        let mut p = build_probe(b"s", &new_nonce());
        p[10] ^= 1;
        assert_eq!(parse_probe(b"s", &p), Err(Error::BadSignature));
    }

    #[test]
    fn reply_roundtrip_and_never_bigger_than_probe() {
        let n = new_nonce();
        let r = build_reply(b"s", &n, &id(), PROBE_LEN).unwrap();
        assert!(r.len() <= PROBE_LEN);
        assert_eq!(parse_reply(b"s", &r, &n).unwrap(), id());
    }

    #[test]
    fn replay_with_old_nonce_fails() {
        let old = new_nonce();
        let r = build_reply(b"s", &old, &id(), PROBE_LEN).unwrap();
        let fresh = new_nonce();
        assert!(parse_reply(b"s", &r, &fresh).is_err());
    }

    #[test]
    fn tampered_reply_fails() {
        let n = new_nonce();
        let mut r = build_reply(b"s", &n, &id(), PROBE_LEN).unwrap();
        r[30] ^= 1;
        assert!(parse_reply(b"s", &r, &n).is_err());
    }

    #[test]
    fn reply_from_wrong_secret_fails() {
        let n = new_nonce();
        let r = build_reply(b"evil", &n, &id(), PROBE_LEN).unwrap();
        assert_eq!(parse_reply(b"s", &r, &n), Err(Error::BadSignature));
    }

    #[test]
    fn oversize_reply_refused() {
        let mut i = id();
        i.hostname = "x".repeat(600);
        assert_eq!(build_reply(b"s", &new_nonce(), &i, PROBE_LEN), Err(Error::TooLarge));
    }
}
