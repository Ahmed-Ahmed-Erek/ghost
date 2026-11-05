use thiserror::Error;

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("Decryption failed: {0}")]
    DecryptionFailed(String),

    #[error("Encryption failed: {0}")]
    EncryptionFailed(String),

    #[error("Invalid key: {0}")]
    InvalidKey(String),

    #[error("Invalid key length")]
    InvalidKeyLength,

    #[error("Invalid key format")]
    InvalidKeyFormat,

    #[error("Invalid signature")]
    InvalidSignature,

    #[error("Invalid signature length")]
    InvalidSignatureLength,

    #[error("Signature verification failed")]
    SignatureVerificationFailed,

    #[error("HKDF derivation failed")]
    HkdfFailed,

    #[error("Key derivation failed: {0}")]
    KeyDerivationFailed(String),

    #[error("Serialization error: {0}")]
    SerializationError(String),

    #[error("Kyber error: {0}")]
    KyberError(String),

    #[error("X25519 key exchange failed: {0}")]
    X25519Error(String),

    #[error("Session not initialized")]
    SessionNotInitialized,

    #[error("Ratchet step failed: {0}")]
    RatchetFailed(String),
}

pub type Result<T> = std::result::Result<T, CryptoError>;
