//! Ghost key-transparency log: RFC 6962-style Merkle tree plus signed heads.
//!
//! Design: `docs/KEY_TRANSPARENCY_DESIGN.md`. The tree is hand-rolled over
//! SHA-256; no Merkle crates. The log side appends through [`MerkleTree`];
//! verifiers use [`merkle::verify_inclusion`] and [`merkle::verify_consistency`].

pub mod error;
pub mod leaf;
pub mod merkle;
pub mod proof;
pub mod sth;

pub use error::KtError;
pub use leaf::{
    decode_leaf, encode_leaf, hash_encoded_leaf, hash_leaf, DecodedLeaf, LeafEntry,
    ED25519_PUBLIC_BYTES, KYBER_PUBLIC_BYTES, LEAF_DOMAIN, X25519_PUBLIC_BYTES,
};
pub use merkle::{
    empty_root, node_hash, verify_consistency, verify_inclusion, Hash, MerkleTree, HASH_BYTES,
    NODE_DOMAIN,
};
pub use proof::{decode_hashes, encode_hashes};
pub use sth::{
    check_monotonic, check_sth_freshness, sign_sth, sign_successor, validate_chain, verify_sth,
    verify_successor, Sth, SuccessorProof, MAX_STH_SKEW_MS, STH_TAG, SUCCESSOR_TAG,
};

/// Emit a new STH once this many leaves were appended (design Q1).
pub const STH_LEAF_THRESHOLD: u64 = 100;
/// Emit a new STH once this many seconds elapsed (design Q1).
pub const STH_TIME_SECS: u64 = 60;
/// Cached bundle proofs older than this are refreshed before use (design Q5).
pub const KT_CACHED_PROOF_MAX_AGE_MS: u64 = 3_600_000;
