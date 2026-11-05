//! Fixed proof serialization for the KT log (doc §3).
//!
//! Both inclusion and consistency proofs are bare hash lists, so one format
//! serves both: `u32_be(count) || count × 32-byte hashes`, exact length.

use super::error::KtError;
use super::merkle::HASH_BYTES;

/// Encode a hash list for transport.
#[must_use]
pub fn encode_hashes(hashes: &[[u8; HASH_BYTES]]) -> Vec<u8> {
    let count = hashes.len() as u32;
    let mut out = Vec::with_capacity(4 + hashes.len() * HASH_BYTES);
    out.extend_from_slice(&count.to_be_bytes());
    for hash in hashes {
        out.extend_from_slice(hash);
    }
    out
}

/// Decode a hash list, rejecting truncation and trailing bytes.
pub fn decode_hashes(bytes: &[u8]) -> Result<Vec<[u8; HASH_BYTES]>, KtError> {
    if bytes.len() < 4 {
        return Err(KtError::MalformedEncoding("proof header"));
    }
    let count = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let body = count
        .checked_mul(HASH_BYTES)
        .ok_or(KtError::MalformedEncoding("proof size overflow"))?;
    if bytes.len() != 4 + body {
        return Err(KtError::MalformedEncoding("proof length"));
    }
    let mut hashes = Vec::with_capacity(count);
    for i in 0..count {
        let start = 4 + i * HASH_BYTES;
        let chunk: &[u8; HASH_BYTES] = bytes[start..start + HASH_BYTES]
            .try_into()
            .map_err(|_| KtError::MalformedEncoding("proof length"))?;
        hashes.push(*chunk);
    }
    Ok(hashes)
}
