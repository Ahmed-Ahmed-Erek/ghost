use crate::error::Result;
use core_crypto::{decrypt, encrypt};

pub fn encrypt_store_data(master_key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>> {
    let encrypted = encrypt(master_key, plaintext, b"GHOST-SESSION-STORE")?;
    Ok(encrypted)
}

pub fn decrypt_store_data(master_key: &[u8; 32], ciphertext: &[u8]) -> Result<Vec<u8>> {
    let decrypted = decrypt(master_key, ciphertext, b"GHOST-SESSION-STORE")?;
    Ok(decrypted)
}
