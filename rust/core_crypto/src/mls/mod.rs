//! MLS group messaging with OpenMLS.
//!
//! MLS authentication uses the enabled OpenMLS draft ciphersuite
//! `MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65` (provisional code point `0x0051`).
//! MLS messages are natively signed with ML-DSA-65; each BasicCredential also
//! carries a versioned Ed25519 + ML-DSA-65 identity-binding proof. Legacy
//! Ed25519-only groups are rejected and require an explicit group migration.
//! The separate Ghost PQ commit extension remains implemented in [`pq_extension`].

mod credential;
mod error;
mod group;
pub mod pq_extension;
pub mod provider;

pub use credential::{
    verify_mls_identity_credential, MlsIdentity, MlsIdentityCredentialV1, MLS_CIPHERSUITE,
};
pub use error::MlsError;
pub use group::{MlsCommit, MlsGroup, MlsMessage};
pub use pq_extension::{
    commitment, derive_app_key, derive_epoch_secret_final, derive_key_m, open_salt, pq_aad,
    seal_salt, GhostPqLeaf, PqCommit, PqEntry, PqRecipient, PqSecret, GHOST_PQ_APP_INFO,
    GHOST_PQ_COMBINER_INFO, GHOST_PQ_COMMIT_TAG, GHOST_PQ_KEYR_INFO, GHOST_PQ_LEAF_EXTENSION_TYPE,
    GHOST_PQ_LEAF_TAG, MAX_PQ_COMMIT_TLV_BYTES, MAX_PQ_GROUP_SIZE, PQ_ENTRY_BYTES,
    PQ_LEAF_EXTENSION_BYTES,
};
pub use provider::PqMlsProvider;

pub(crate) use error::operation_error;
