//! Error type shared by the MLS integration and the Ghost PQ extension.

use thiserror::Error;

/// Errors returned by the MLS integration.
#[derive(Debug, Error)]
pub enum MlsError {
    /// OpenMLS rejected an operation or message.
    #[error("MLS operation failed: {0}")]
    Operation(String),
    /// A serialized MLS object was malformed or truncated.
    #[error("Invalid MLS wire data: {0}")]
    Wire(String),
    /// The input message was not an application message.
    #[error("MLS message did not contain application data")]
    NotApplication,
    /// An Ed25519-only or malformed MLS identity credential was rejected.
    #[error("MLS identity credential is invalid or is not hybrid authenticated")]
    InvalidIdentityCredential,
    /// An MLS leaf attempted to replace its identity without a verified rotation chain.
    #[error("MLS identity change requires a verified, versioned rotation certificate")]
    IdentityRotationRequired,
    /// Ed25519-only MLS authentication is not accepted by migrated groups.
    #[error(
        "Legacy Ed25519-only MLS identity is rejected; complete an authenticated group migration"
    )]
    LegacyIdentityRejected,
    /// The persisted group does not use the required ML-DSA-65 suite.
    #[error("Legacy MLS ciphersuite is rejected; complete an authenticated group migration")]
    LegacyCiphersuiteRejected,
    /// The secret exporter returned an unexpected output length.
    #[error("MLS exporter returned {0} bytes; expected 32")]
    InvalidExportLength(usize),

    /// A Ghost PQ structure was malformed or truncated.
    #[error("Malformed ghost PQ data: {0}")]
    PqMalformed(String),
    /// The `ghost-pq-leaf-v1` extension signature did not verify.
    #[error("ghost PQ leaf extension signature verification failed")]
    PqLeafSignature,
    /// An underlying PQ KEM/AEAD primitive failed.
    #[error("ghost PQ cryptographic operation failed: {0}")]
    PqCrypto(String),
    /// The PQ commit TLV has no KEM-DEM entry for the local leaf.
    #[error("ghost PQ commit does not contain an entry for the local leaf")]
    PqMissingSelfEntry,
    /// The KEM-DEM group-salt AEAD open failed (tag mismatch).
    #[error("ghost PQ commit group-salt AEAD open failed")]
    PqOpenFailed,
    /// The group-salt commitment did not match the derived epoch secret.
    #[error("ghost PQ group-salt commitment mismatch")]
    PqCommitmentMismatch,
    /// The encoded PQ commit exceeded the hard frame cap.
    #[error("ghost PQ commit frame is {0} bytes; limit is 4 MiB")]
    PqFrameTooLarge(usize),
    /// The recipient set exceeded the v1 group-size policy cap.
    #[error("ghost PQ group has {0} members; v1 limit is 500")]
    PqGroupTooLarge(usize),
}

pub(crate) fn operation_error(error: impl std::fmt::Display) -> MlsError {
    MlsError::Operation(error.to_string())
}
