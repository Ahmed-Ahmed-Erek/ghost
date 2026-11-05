//! Signed Tree Heads and the log-key successor chain (doc §§5-6).

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};

use super::error::KtError;

/// Domain separator for STH signatures.
pub const STH_TAG: &[u8] = b"ghost:kt:sth:v1";
/// Domain separator for key-successor statements.
pub const SUCCESSOR_TAG: &[u8] = b"ghost:kt:successor:v1";
/// Freshness window: STHs outside ±this around now are rejected.
pub const MAX_STH_SKEW_MS: u64 = 3_600_000;

/// A signed tree head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sth {
    /// Number of leaves the root covers.
    pub tree_size: u64,
    /// Merkle root at `tree_size`.
    pub root: [u8; 32],
    /// Operator timestamp in milliseconds.
    pub timestamp_ms: u64,
    /// Ed25519 signature over the STH body.
    pub signature: [u8; 64],
}

fn sth_message(tree_size: u64, root: &[u8; 32], timestamp_ms: u64) -> Vec<u8> {
    let mut msg = Vec::with_capacity(STH_TAG.len() + 8 + 32 + 8);
    msg.extend_from_slice(STH_TAG);
    msg.extend_from_slice(&tree_size.to_be_bytes());
    msg.extend_from_slice(root);
    msg.extend_from_slice(&timestamp_ms.to_be_bytes());
    msg
}

/// Sign a tree head with the log operator key.
#[must_use]
pub fn sign_sth(key: &SigningKey, tree_size: u64, root: &[u8; 32], timestamp_ms: u64) -> Sth {
    let signature = key
        .sign(&sth_message(tree_size, root, timestamp_ms))
        .to_bytes();
    Sth {
        tree_size,
        root: *root,
        timestamp_ms,
        signature,
    }
}

/// Verify an STH against the pinned log key.
pub fn verify_sth(sth: &Sth, key: &VerifyingKey) -> Result<(), KtError> {
    let signature = Signature::from_bytes(&sth.signature);
    key.verify(
        &sth_message(sth.tree_size, &sth.root, sth.timestamp_ms),
        &signature,
    )
    .map_err(|_| KtError::BadSignature)
}

/// Require forward progress: a smaller tree size fails closed.
pub fn check_monotonic(prev: &Sth, next: &Sth) -> Result<(), KtError> {
    if next.tree_size < prev.tree_size {
        return Err(KtError::TreeSizeRegression {
            old: prev.tree_size,
            new: next.tree_size,
        });
    }
    Ok(())
}

/// Reject STHs outside the freshness window around `now_ms`.
pub fn check_sth_freshness(sth: &Sth, now_ms: u64) -> Result<(), KtError> {
    if sth.timestamp_ms.saturating_add(MAX_STH_SKEW_MS) < now_ms {
        return Err(KtError::StaleEntry);
    }
    if sth.timestamp_ms > now_ms.saturating_add(MAX_STH_SKEW_MS) {
        return Err(KtError::ClockSkew);
    }
    Ok(())
}

/// A log-key rotation statement: `old_key` attests `new_pub`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuccessorProof {
    /// The incoming log key.
    pub new_pub: [u8; 32],
    /// Rotation timestamp in milliseconds.
    pub timestamp_ms: u64,
    /// Ed25519 signature by the outgoing key.
    pub signature: [u8; 64],
}

fn successor_message(new_pub: &[u8; 32], timestamp_ms: u64) -> Vec<u8> {
    let mut msg = Vec::with_capacity(SUCCESSOR_TAG.len() + 32 + 8);
    msg.extend_from_slice(SUCCESSOR_TAG);
    msg.extend_from_slice(new_pub);
    msg.extend_from_slice(&timestamp_ms.to_be_bytes());
    msg
}

/// Attest a successor log key with the outgoing key.
#[must_use]
pub fn sign_successor(
    old_key: &SigningKey,
    new_pub: &[u8; 32],
    timestamp_ms: u64,
) -> SuccessorProof {
    let signature = old_key
        .sign(&successor_message(new_pub, timestamp_ms))
        .to_bytes();
    SuccessorProof {
        new_pub: *new_pub,
        timestamp_ms,
        signature,
    }
}

/// Verify one rotation step against the outgoing key.
pub fn verify_successor(proof: &SuccessorProof, old_pub: &VerifyingKey) -> Result<(), KtError> {
    let signature = Signature::from_bytes(&proof.signature);
    old_pub
        .verify(
            &successor_message(&proof.new_pub, proof.timestamp_ms),
            &signature,
        )
        .map_err(|_| KtError::BadSignature)
}

/// Walk the rotation chain from an anchored key and return the current log key.
///
/// Any break — bad key bytes, bad signature, timestamp regression — fails
/// closed. An empty chain returns the anchor itself.
pub fn validate_chain(
    anchored_pub: &[u8; 32],
    proofs: &[SuccessorProof],
) -> Result<[u8; 32], KtError> {
    let mut current = VerifyingKey::from_bytes(anchored_pub).map_err(|_| KtError::BadSignature)?;
    let mut prev_ts = 0u64;
    for proof in proofs {
        if proof.timestamp_ms < prev_ts {
            return Err(KtError::VerificationFailed(
                "successor timestamp regression",
            ));
        }
        verify_successor(proof, &current)?;
        current = VerifyingKey::from_bytes(&proof.new_pub).map_err(|_| KtError::BadSignature)?;
        prev_ts = proof.timestamp_ms;
    }
    Ok(current.to_bytes())
}
