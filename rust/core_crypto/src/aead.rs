use crate::error::{CryptoError, Result};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::{thread_rng, RngCore};

pub fn encrypt(key: &[u8; 32], plaintext: &[u8], associated_data: &[u8]) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce_bytes = [0u8; 24];
    thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = XNonce::from_slice(&nonce_bytes);

    let payload = Payload {
        msg: plaintext,
        aad: associated_data,
    };

    let ciphertext = cipher
        .encrypt(nonce, payload)
        .map_err(|e| CryptoError::EncryptionFailed(e.to_string()))?;

    // Prepend the nonce to the ciphertext
    let mut encrypted_data = nonce_bytes.to_vec();
    encrypted_data.extend_from_slice(&ciphertext);
    Ok(encrypted_data)
}

pub fn decrypt(
    key: &[u8; 32],
    ciphertext_with_nonce: &[u8],
    associated_data: &[u8],
) -> Result<Vec<u8>> {
    if ciphertext_with_nonce.len() < 24 {
        return Err(CryptoError::DecryptionFailed(
            "Ciphertext too short".to_string(),
        ));
    }

    let cipher = XChaCha20Poly1305::new(key.into());
    let (nonce_bytes, ciphertext) = ciphertext_with_nonce.split_at(24);
    let nonce = XNonce::from_slice(nonce_bytes);

    let payload = Payload {
        msg: ciphertext,
        aad: associated_data,
    };

    let plaintext = cipher
        .decrypt(nonce, payload)
        .map_err(|e| CryptoError::DecryptionFailed(e.to_string()))?;

    Ok(plaintext)
}

/// Deterministic-nonce variant for chunked transports (media, attachments).
///
/// Uses the exact same XChaCha20Poly1305 primitive as [`encrypt`]; the only
/// difference is the caller supplies the 24-byte nonce (e.g. base nonce +
/// big-endian chunk counter) so chunks remain decryptable out of order.
/// Returns the raw ciphertext (nonce NOT prepended).
pub fn encrypt_with_nonce(
    key: &[u8; 32],
    plaintext: &[u8],
    nonce_bytes: &[u8; 24],
    associated_data: &[u8],
) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = XNonce::from_slice(nonce_bytes);
    let payload = Payload {
        msg: plaintext,
        aad: associated_data,
    };
    cipher
        .encrypt(nonce, payload)
        .map_err(|e| CryptoError::EncryptionFailed(e.to_string()))
}

/// Counterpart of [`encrypt_with_nonce`]: decrypt with an explicit nonce.
pub fn decrypt_with_nonce(
    key: &[u8; 32],
    nonce_bytes: &[u8; 24],
    ciphertext: &[u8],
    associated_data: &[u8],
) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = XNonce::from_slice(nonce_bytes);
    let payload = Payload {
        msg: ciphertext,
        aad: associated_data,
    };
    cipher
        .decrypt(nonce, payload)
        .map_err(|e| CryptoError::DecryptionFailed(e.to_string()))
}
