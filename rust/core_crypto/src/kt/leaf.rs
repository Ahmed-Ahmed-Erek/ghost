//! KT leaf encoding (§1 of `docs/KEY_TRANSPARENCY_DESIGN.md`).
//!
//! The preimage is domain-separated with `0x00` and every variable-length
//! field carries a big-endian `u32` length, so arbitrary `user_id` bytes
//! (including non-ASCII) encode unambiguously.

use sha2::{Digest, Sha256};

use super::error::KtError;

/// Domain separator for leaf hashes (RFC 6962 §2.1).
pub const LEAF_DOMAIN: u8 = 0x00;
/// Ed25519 public key size in bytes.
pub const ED25519_PUBLIC_BYTES: usize = 32;
/// X25519 public key size in bytes.
pub const X25519_PUBLIC_BYTES: usize = 32;
/// ML-KEM-768 public key size in bytes.
pub const KYBER_PUBLIC_BYTES: usize = 1184;

/// A key-transparency log entry before hashing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeafEntry<'a> {
    /// Opaque user identifier (arbitrary bytes).
    pub user_id: &'a [u8],
    /// Member's Ed25519 identity key (32 B).
    pub ed25519_pub: &'a [u8],
    /// Member's X25519 key (32 B).
    pub x25519_pub: &'a [u8],
    /// Member's ML-KEM-768 key (1184 B).
    pub kyber_pub: &'a [u8],
    /// Monotonic key version for this user.
    pub version: u64,
}

/// The parsed form of an encoded leaf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedLeaf {
    /// Opaque user identifier (arbitrary bytes).
    pub user_id: Vec<u8>,
    /// Member's Ed25519 identity key.
    pub ed25519_pub: [u8; 32],
    /// Member's X25519 key.
    pub x25519_pub: [u8; 32],
    /// Member's ML-KEM-768 key.
    pub kyber_pub: Vec<u8>,
    /// Monotonic key version for this user.
    pub version: u64,
}

fn push_field(out: &mut Vec<u8>, field: &[u8], name: &'static str) -> Result<(), KtError> {
    let len = u32::try_from(field.len()).map_err(|_| KtError::InvalidFieldLength(name))?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(field);
    Ok(())
}

/// Encode the full domain-separated leaf preimage, enforcing field lengths.
pub fn encode_leaf(entry: &LeafEntry) -> Result<Vec<u8>, KtError> {
    if entry.ed25519_pub.len() != ED25519_PUBLIC_BYTES {
        return Err(KtError::InvalidFieldLength("ed25519_pub"));
    }
    if entry.x25519_pub.len() != X25519_PUBLIC_BYTES {
        return Err(KtError::InvalidFieldLength("x25519_pub"));
    }
    if entry.kyber_pub.len() != KYBER_PUBLIC_BYTES {
        return Err(KtError::InvalidFieldLength("kyber_pub"));
    }
    let mut out = Vec::with_capacity(1 + 4 + entry.user_id.len() + 4 + 32 + 4 + 32 + 4 + 1184 + 8);
    out.push(LEAF_DOMAIN);
    push_field(&mut out, entry.user_id, "user_id")?;
    push_field(&mut out, entry.ed25519_pub, "ed25519_pub")?;
    push_field(&mut out, entry.x25519_pub, "x25519_pub")?;
    push_field(&mut out, entry.kyber_pub, "kyber_pub")?;
    out.extend_from_slice(&entry.version.to_be_bytes());
    Ok(out)
}

/// Hash an encoded leaf preimage to its tree leaf hash.
#[must_use]
pub fn hash_encoded_leaf(preimage: &[u8]) -> [u8; 32] {
    Sha256::digest(preimage).into()
}

/// Encode and hash an entry in one step.
pub fn hash_leaf(entry: &LeafEntry) -> Result<[u8; 32], KtError> {
    Ok(hash_encoded_leaf(&encode_leaf(entry)?))
}

fn take_field<'a>(bytes: &'a [u8], name: &'static str) -> Result<(&'a [u8], &'a [u8]), KtError> {
    if bytes.len() < 4 {
        return Err(KtError::MalformedEncoding(name));
    }
    let len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let rest = &bytes[4..];
    if rest.len() < len {
        return Err(KtError::MalformedEncoding(name));
    }
    Ok((&rest[..len], &rest[len..]))
}

fn take_fixed<const N: usize>(field: &[u8], name: &'static str) -> Result<[u8; N], KtError> {
    field
        .try_into()
        .map_err(|_| KtError::InvalidFieldLength(name))
}

/// Decode a leaf preimage, rejecting wrong domains, lengths, and trailing bytes.
pub fn decode_leaf(bytes: &[u8]) -> Result<DecodedLeaf, KtError> {
    let (domain, mut rest) = bytes
        .split_first()
        .ok_or(KtError::MalformedEncoding("empty leaf"))?;
    if *domain != LEAF_DOMAIN {
        return Err(KtError::MalformedEncoding("bad leaf domain"));
    }
    let (user_id, r) = take_field(rest, "user_id")?;
    rest = r;
    let (ed, r) = take_field(rest, "ed25519_pub")?;
    rest = r;
    let (x, r) = take_field(rest, "x25519_pub")?;
    rest = r;
    let (kyber, r) = take_field(rest, "kyber_pub")?;
    rest = r;
    if rest.len() != 8 {
        return Err(KtError::MalformedEncoding("version"));
    }
    let version = u64::from_be_bytes(
        rest.try_into()
            .map_err(|_| KtError::MalformedEncoding("version"))?,
    );
    Ok(DecodedLeaf {
        user_id: user_id.to_vec(),
        ed25519_pub: take_fixed(ed, "ed25519_pub")?,
        x25519_pub: take_fixed(x, "x25519_pub")?,
        kyber_pub: kyber.to_vec(),
        version,
    })
}
