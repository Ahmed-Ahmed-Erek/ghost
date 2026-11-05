//! Error type for the Ghost key-transparency log.

use thiserror::Error;

/// Errors returned by the key-transparency implementation.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum KtError {
    /// A leaf field violated its length contract.
    #[error("KT leaf field has invalid length: {0}")]
    InvalidFieldLength(&'static str),
    /// A serialized proof or leaf did not parse.
    #[error("KT encoding is malformed: {0}")]
    MalformedEncoding(&'static str),
    /// A recomputed hash did not match the claimed root.
    #[error("KT proof verification failed: {0}")]
    VerificationFailed(&'static str),
    /// A tree head moved backwards.
    #[error("KT tree size regressed: {new} < {old}")]
    TreeSizeRegression { old: u64, new: u64 },
    /// A cached entry passed its refresh horizon.
    #[error("KT entry is stale and must be refreshed")]
    StaleEntry,
    /// A timestamp fell outside the allowed skew window.
    #[error("KT timestamp outside allowed skew")]
    ClockSkew,
    /// An Ed25519 signature did not verify.
    #[error("KT signature verification failed")]
    BadSignature,
    /// A key version moved backwards for a user.
    #[error("KT key version rollback: {new} < {old}")]
    VersionRollback { old: u64, new: u64 },
}
