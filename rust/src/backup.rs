//! Air-gapped encrypted backup primitives.
//!
//! This module intentionally contains **no network APIs**. Backups are sealed in
//! memory, encoded as compact ASCII (Base64 URL-safe), and transported only by
//! user-controlled local file transfer or QR chunks.

use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose;
use base64::Engine;
use bip39::{Language, Mnemonic};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use zeroize::Zeroizing;

pub const BACKUP_MAGIC_V2: &[u8; 8] = b"GHSTBK02";
pub const BACKUP_MAGIC_V3: &[u8; 8] = b"GHSTBK03";
pub const BACKUP_SALT_LEN: usize = 16;
pub const BACKUP_NONCE_LEN: usize = 24;
pub const BACKUP_HEADER_LEN: usize = 8 + BACKUP_SALT_LEN + BACKUP_NONCE_LEN;
pub const BACKUP_AAD_V2: &[u8] = b"ghost:backup:v2";
pub const BACKUP_AAD_V3: &[u8] = b"ghost:backup:v3";

const B64_MARKER: &str = ":B64:";
const CHUNK_PREFIX: &str = "GHOSTBK-CHUNK:";
const MNEMONIC_HKDF_INFO: &[u8] = b"ghost:backup:mnemonic:v1";
const ARGON2_MEMORY_KIB: u32 = 32 * 1024;
const ARGON2_ITERATIONS: u32 = 3;

/// Generate a fresh 24-word English BIP39 recovery phrase (32 bytes entropy).
///
/// The phrase is the user's offline root for the backup key. It never leaves the
/// device except by the user writing it down.
pub fn generate_backup_mnemonic() -> Result<String, String> {
    let mut entropy = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut *entropy);
    Mnemonic::from_entropy_in(Language::English, &*entropy)
        .map(|mnemonic| mnemonic.to_string())
        .map_err(|error| format!("Unable to generate backup mnemonic: {error}"))
}

fn argon2id(input: &[u8], salt: &[u8], output: &mut [u8; 32]) -> Result<(), String> {
    if salt.len() < BACKUP_SALT_LEN {
        return Err("Backup KDF salt is too short".to_string());
    }
    let params = Params::new(ARGON2_MEMORY_KIB, ARGON2_ITERATIONS, 1, None)
        .map_err(|error| format!("Invalid backup KDF parameters: {error}"))?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(input, salt, output)
        .map_err(|_| "Backup key derivation failed".to_string())
}

/// Derive the v2 (passphrase-compatible) backup key with Argon2id.
pub fn derive_legacy_backup_key(
    passphrase: &str,
    salt: &[u8],
) -> Result<Zeroizing<[u8; 32]>, String> {
    let mut key = Zeroizing::new([0u8; 32]);
    argon2id(passphrase.as_bytes(), salt, &mut key)?;
    Ok(key)
}

/// Derive a v3 backup key from the BIP39 phrase: BIP39 seed -> Argon2id -> HKDF.
///
/// The mnemonic checksum is validated before any key material is produced.
pub fn derive_backup_key_from_mnemonic(
    mnemonic: &str,
    salt: &[u8],
) -> Result<Zeroizing<[u8; 32]>, String> {
    let parsed = Mnemonic::parse_in_normalized(Language::English, mnemonic.trim())
        .map_err(|_| "Invalid BIP39 backup mnemonic".to_string())?;
    let seed = Zeroizing::new(parsed.to_seed_normalized(""));
    let argon_output = Zeroizing::new([0u8; 32]);
    let mut argon_output = argon_output;
    argon2id(seed.as_ref(), salt, &mut argon_output)?;

    let hkdf = Hkdf::<Sha256>::new(Some(salt), argon_output.as_ref());
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf.expand(MNEMONIC_HKDF_INFO, &mut *key)
        .map_err(|_| "Backup HKDF expansion failed".to_string())?;
    Ok(key)
}

/// Build an authenticated backup frame with a fresh random nonce.
pub(crate) fn seal_backup(
    plaintext: &[u8],
    key: &[u8; 32],
    salt: &[u8; BACKUP_SALT_LEN],
    magic: &[u8; 8],
    aad: &[u8],
) -> Result<Vec<u8>, String> {
    let mut nonce = [0u8; BACKUP_NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let ciphertext = core_crypto::aead::encrypt_with_nonce(key, plaintext, &nonce, aad)
        .map_err(|error| format!("Backup encryption failed: {error}"))?;
    let mut frame = Vec::with_capacity(BACKUP_HEADER_LEN + ciphertext.len());
    frame.extend_from_slice(magic);
    frame.extend_from_slice(salt);
    frame.extend_from_slice(&nonce);
    frame.extend_from_slice(&ciphertext);
    Ok(frame)
}

/// Return the format magic and KDF salt from an authenticated frame.
pub(crate) fn frame_header(frame: &[u8]) -> Result<([u8; 8], [u8; BACKUP_SALT_LEN]), String> {
    if frame.len() < BACKUP_HEADER_LEN {
        return Err("Invalid or unsupported backup file format".to_string());
    }
    let magic: [u8; 8] = frame[..8]
        .try_into()
        .map_err(|_| "Invalid backup magic".to_string())?;
    if &magic != BACKUP_MAGIC_V2 && &magic != BACKUP_MAGIC_V3 {
        return Err("Invalid or unsupported backup file format".to_string());
    }
    let salt: [u8; BACKUP_SALT_LEN] = frame[8..8 + BACKUP_SALT_LEN]
        .try_into()
        .map_err(|_| "Invalid backup salt length".to_string())?;
    Ok((magic, salt))
}

/// Decrypt a backup frame. The returned plaintext is zeroized on drop.
pub(crate) fn open_backup(frame: &[u8], key: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, String> {
    let (magic, _salt) = frame_header(frame)?;
    let nonce: [u8; BACKUP_NONCE_LEN] = frame[8 + BACKUP_SALT_LEN..BACKUP_HEADER_LEN]
        .try_into()
        .map_err(|_| "Invalid backup nonce length".to_string())?;
    let aad = if &magic == BACKUP_MAGIC_V2 {
        BACKUP_AAD_V2
    } else {
        BACKUP_AAD_V3
    };
    let plaintext = core_crypto::aead::decrypt_with_nonce(
        key,
        &nonce,
        &frame[BACKUP_HEADER_LEN..],
        aad,
    )
    .map_err(|error| {
        format!("Backup decryption failed (wrong mnemonic/passphrase or corrupted file): {error}")
    })?;
    Ok(Zeroizing::new(plaintext))
}

/// Encode a frame as one compact ASCII string suitable for local transfer or QR.
pub fn encode_backup_blob(frame: &[u8]) -> Result<String, String> {
    let (magic, _salt) = frame_header(frame)?;
    let magic =
        std::str::from_utf8(&magic).map_err(|_| "Invalid backup magic encoding".to_string())?;
    Ok(format!(
        "{magic}{B64_MARKER}{}",
        general_purpose::URL_SAFE_NO_PAD.encode(frame)
    ))
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map(|index| index + 1)
        .unwrap_or(start);
    &bytes[start..end]
}

/// Decode either the compact ASCII blob or a legacy raw v2 binary frame.
pub fn decode_backup_blob(source: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    let source = trim_ascii(source);
    let compact = source.starts_with(b"GHSTBK02:B64:") || source.starts_with(b"GHSTBK03:B64:");
    if compact {
        let marker = source
            .windows(B64_MARKER.len())
            .position(|window| window == B64_MARKER.as_bytes())
            .ok_or_else(|| "Invalid compact backup blob".to_string())?;
        let encoded = std::str::from_utf8(&source[marker + B64_MARKER.len()..])
            .map_err(|_| "Compact backup blob is not valid UTF-8".to_string())?;
        let frame = general_purpose::URL_SAFE_NO_PAD
            .decode(encoded.trim())
            .map_err(|_| "Compact backup blob is not valid Base64".to_string())?;
        frame_header(&frame)?;
        Ok(Zeroizing::new(frame))
    } else if source.starts_with(BACKUP_MAGIC_V2) || source.starts_with(BACKUP_MAGIC_V3) {
        frame_header(source)?;
        Ok(Zeroizing::new(source.to_vec()))
    } else {
        Err("Invalid or unsupported backup file format".to_string())
    }
}

/// Split a compact backup string into ordered QR-friendly chunks.
pub fn chunk_backup_blob(blob: &str, max_chars: usize) -> Result<Vec<String>, String> {
    let (magic, payload) = blob
        .split_once(B64_MARKER)
        .ok_or_else(|| "Backup blob is not in compact format".to_string())?;
    if magic.len() != 8 || !magic.is_ascii() {
        return Err("Invalid backup blob header".to_string());
    }
    if max_chars < 64 {
        return Err("Backup chunk size must be at least 64 characters".to_string());
    }
    if payload.is_empty() {
        return Err("Backup blob payload is empty".to_string());
    }
    let total = payload.len().div_ceil(max_chars);
    if total > 9999 {
        return Err("Backup blob requires too many chunks".to_string());
    }
    let mut chunks = Vec::with_capacity(total);
    for index in 0..total {
        let start = index * max_chars;
        let end = (start + max_chars).min(payload.len());
        chunks.push(format!(
            "{CHUNK_PREFIX}{magic}:{index}:{total}:{}",
            &payload[start..end]
        ));
    }
    Ok(chunks)
}

/// Reassemble QR chunks into the original compact backup string.
pub fn join_backup_blob_chunks(chunks: &[String]) -> Result<String, String> {
    if chunks.is_empty() {
        return Err("No backup chunks supplied".to_string());
    }
    let mut magic: Option<&str> = None;
    let mut total: Option<usize> = None;
    let mut parts: Vec<Option<&str>> = Vec::new();
    for chunk in chunks {
        let rest = chunk
            .strip_prefix(CHUNK_PREFIX)
            .ok_or_else(|| "Invalid backup chunk prefix".to_string())?;
        let mut fields = rest.splitn(4, ':');
        let chunk_magic = fields
            .next()
            .ok_or_else(|| "Backup chunk is missing its magic".to_string())?;
        let index: usize = fields
            .next()
            .ok_or_else(|| "Backup chunk is missing its index".to_string())?
            .parse()
            .map_err(|_| "Invalid backup chunk index".to_string())?;
        let chunk_total: usize = fields
            .next()
            .ok_or_else(|| "Backup chunk is missing its total".to_string())?
            .parse()
            .map_err(|_| "Invalid backup chunk total".to_string())?;
        let part = fields
            .next()
            .ok_or_else(|| "Backup chunk is missing its payload".to_string())?;
        if chunk_magic != "GHSTBK02" && chunk_magic != "GHSTBK03" {
            return Err("Invalid backup chunk magic".to_string());
        }
        if chunk_total == 0 || index >= chunk_total || chunk_total > 9999 {
            return Err("Invalid backup chunk position".to_string());
        }
        if magic
            .replace(chunk_magic)
            .is_some_and(|value| value != chunk_magic)
            || total
                .replace(chunk_total)
                .is_some_and(|value| value != chunk_total)
        {
            return Err("Backup chunks disagree on format or count".to_string());
        }
        if parts.len() < chunk_total {
            parts.resize(chunk_total, None);
        }
        if parts[index].replace(part).is_some() {
            return Err("Duplicate backup chunk".to_string());
        }
    }
    let magic = magic.ok_or_else(|| "No backup chunks supplied".to_string())?;
    let payload: String = parts
        .into_iter()
        .collect::<Option<String>>()
        .ok_or_else(|| "Backup chunk set is incomplete".to_string())?;
    Ok(format!("{magic}{B64_MARKER}{payload}"))
}
