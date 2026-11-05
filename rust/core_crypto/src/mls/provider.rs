//! Application-provided key material used by the Ghost PQ commit path.

use crate::identity::HybridKyberKeyPair;

use super::error::MlsError;

/// Supplies the ML-KEM key pair bound to a local identity.
///
/// The PQ commit path needs the raw ML-KEM secret key to decapsulate the
/// per-recipient KEM ciphertexts. The concrete implementation lives in the
/// application layer (PR-3) and reads the key from the encrypted store; this
/// trait keeps `core_crypto` free of storage dependencies.
pub trait PqMlsProvider {
    /// Return the ML-KEM-768 key pair associated with `identity` (the Ed25519
    /// public key encoded in the member's basic credential).
    fn kyber_keypair(&self, identity: &[u8]) -> Result<HybridKyberKeyPair, MlsError>;
}
