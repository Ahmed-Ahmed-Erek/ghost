pub mod aead;
pub mod error;
pub mod ffi;
pub mod fingerprint;
/// Deprecated Sender Keys group layer. Superseded by [`mls`]; see the module
/// docs. Retained so pre-migration installations can still load legacy state.
pub mod group;
pub mod identity;
pub mod kt;
pub mod mls;
pub mod ratchet;
pub mod session;
pub mod spqr;
pub mod x3dh;
mod x3dh_prekey;
pub mod xwing;

// Re-exports
pub use aead::{decrypt, decrypt_with_nonce, encrypt, encrypt_with_nonce};
pub use error::{CryptoError, Result};
pub use fingerprint::Fingerprint;
pub use group::{GroupMessage, GroupSession, MlsTreeKem, MlsTreeNode};
pub use identity::{
    HybridKyberKeyPair, HybridKyberPublicKey, IdentityKeypair, MlDsaIdentityKeypair,
    MlDsaKeyRotationCertificate, ML_DSA_65_PUBLIC_KEY_BYTES, ML_DSA_65_SIGNATURE_BYTES,
};
pub use ratchet::{DoubleRatchet, KdfChain};
pub use session::{SecureSession, SessionMessage};
#[allow(deprecated)]
pub use x3dh::{
    generate_hybrid_prekey_bundle_with_secrets, generate_prekey_bundle_with_secrets,
    initiate_hybrid_x3dh, respond_hybrid_x3dh, sign_hybrid_prekey_bundle, validate_prekey_secrets,
    verify_legacy_prekey_bundle, verify_legacy_signed_prekey_bundle, verify_prekey_bundle,
    PreKeyBundle, PreKeySecrets, X3DHSessionKeys,
};
pub use xwing::{XWingKeyPair, XWingPublicKey};

#[cfg(test)]
mod x3dh_tests;

#[cfg(test)]
mod mlkem_acvp_tests;
