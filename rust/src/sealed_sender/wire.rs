use super::INVALID_MESSAGE;
use crate::crypto::IdentityKeypair;
use crate::protocol::{
    bincode_deserialize, bincode_serialize, SealedPlaintext, SealedWireEnvelope, SenderCertificate,
};
use base64::engine::general_purpose;
use base64::Engine;
use blake3;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use hkdf::Hkdf;
use sha2::Sha256;

pub(crate) fn sealed_aad(envelope: &SealedWireEnvelope) -> Vec<u8> {
    let mut aad =
        Vec::with_capacity(1 + envelope.recipient_id.len() + std::mem::size_of::<u64>() + 8 + 16);
    aad.push(envelope.version);
    aad.extend_from_slice(envelope.recipient_id.as_bytes());
    aad.extend_from_slice(&envelope.epoch_bucket.to_be_bytes());
    aad.extend_from_slice(&envelope.expires_at_ms.to_be_bytes());
    aad.extend_from_slice(&envelope.nonce_id);
    aad
}

pub(crate) fn sender_certificate_signing_data(
    certificate: &SenderCertificate,
) -> Result<Vec<u8>, String> {
    bincode_serialize(&(
        certificate.version,
        &certificate.sender_id,
        certificate.ed25519_pub,
        certificate.expires_at_ms,
    ))
}

fn verify_sender_certificate(plaintext: &SealedPlaintext, now_ms: i64) -> Result<(), String> {
    let certificate: SenderCertificate =
        bincode_deserialize(&plaintext.sender_cert).map_err(|_| INVALID_MESSAGE.to_string())?;
    if certificate.version != 1
        || certificate.sender_id != plaintext.sender_id
        || certificate.ed25519_pub != plaintext.sender_ed25519_pub
        || certificate.sender_id != general_purpose::URL_SAFE_NO_PAD.encode(certificate.ed25519_pub)
        || certificate.expires_at_ms < now_ms
        || certificate.expires_at_ms > now_ms + 24 * 60 * 60 * 1000
    {
        return Err(INVALID_MESSAGE.to_string());
    }
    let verifying_key = VerifyingKey::from_bytes(&certificate.ed25519_pub)
        .map_err(|_| INVALID_MESSAGE.to_string())?;
    let signing_data = sender_certificate_signing_data(&certificate)?;
    verifying_key
        .verify(
            &signing_data,
            &Signature::from_bytes(&certificate.sig_by_identity_key),
        )
        .map_err(|_| INVALID_MESSAGE.to_string())
}

pub(crate) fn decode_sealed_json(
    value: &serde_json::Value,
) -> Result<Option<SealedWireEnvelope>, String> {
    decode_sealed_json_inner(value).map_err(|_| INVALID_MESSAGE.to_string())
}

fn decode_sealed_json_inner(
    value: &serde_json::Value,
) -> Result<Option<SealedWireEnvelope>, String> {
    let is_sealed = value.get("ephemeral_x25519").is_some()
        && value.get("nonce_id").is_some()
        && value.get("sender_id").is_none();
    if !is_sealed {
        return Ok(None);
    }
    let decode_fixed = |field: &str, expected: usize| -> Result<Vec<u8>, String> {
        let encoded = value
            .get(field)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("Missing sealed envelope field: {field}"))?;
        let decoded = general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| format!("Invalid sealed envelope field: {field}"))?;
        if decoded.len() != expected {
            return Err(format!("Invalid sealed envelope field length: {field}"));
        }
        Ok(decoded)
    };
    let recipient_id = value
        .get("recipient_id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "Missing sealed recipient".to_string())?
        .to_string();
    let ephemeral_x25519 = decode_fixed("ephemeral_x25519", 32)?
        .try_into()
        .map_err(|_| "Invalid sealed ephemeral key".to_string())?;
    let nonce_id = decode_fixed("nonce_id", 16)?
        .try_into()
        .map_err(|_| "Invalid sealed nonce ID".to_string())?;
    let delivery_token = decode_fixed_any(value, "delivery_token")?;
    let aad = decode_fixed_any(value, "aad")?;
    let ciphertext = decode_fixed_any(value, "ciphertext")?;
    let envelope = SealedWireEnvelope {
        version: value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .and_then(|version| u8::try_from(version).ok())
            .ok_or_else(|| "Invalid sealed envelope version".to_string())?,
        recipient_id,
        epoch_bucket: value
            .get("epoch_bucket")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "Invalid sealed epoch bucket".to_string())?,
        ephemeral_x25519,
        expires_at_ms: value
            .get("expires_at_ms")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| "Invalid sealed expiration".to_string())?,
        nonce_id,
        delivery_token,
        aad,
        ciphertext,
    };
    envelope
        .validate()
        .map_err(|_| "Invalid sealed envelope".to_string())?;
    Ok(Some(envelope))
}

fn decode_fixed_any(value: &serde_json::Value, field: &str) -> Result<Vec<u8>, String> {
    let encoded = value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("Missing sealed envelope field: {field}"))?;
    general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| format!("Invalid sealed envelope field: {field}"))
}

pub(crate) fn open_sealed_message(
    envelope: &SealedWireEnvelope,
    local_id: &str,
    identity: &IdentityKeypair,
) -> Result<SealedPlaintext, String> {
    open_sealed_message_inner(envelope, local_id, identity).map_err(|_| INVALID_MESSAGE.to_string())
}

fn open_sealed_message_inner(
    envelope: &SealedWireEnvelope,
    local_id: &str,
    identity: &IdentityKeypair,
) -> Result<SealedPlaintext, String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let current_bucket = (now_ms / 1000 / 300) as u64;
    if envelope.recipient_id != local_id
        || envelope.epoch_bucket > current_bucket
        || current_bucket.saturating_sub(envelope.epoch_bucket) > 2
        || envelope.aad != sealed_aad(envelope)
    {
        return Err(INVALID_MESSAGE.to_string());
    }
    envelope
        .validate()
        .map_err(|_| INVALID_MESSAGE.to_string())?;
    let x_private: [u8; 32] = identity
        .x_private
        .as_slice()
        .try_into()
        .map_err(|_| INVALID_MESSAGE.to_string())?;
    let recipient_secret = x25519_dalek::StaticSecret::from(x_private);
    let ephemeral_public = x25519_dalek::PublicKey::from(envelope.ephemeral_x25519);
    let shared_secret = recipient_secret.diffie_hellman(&ephemeral_public);
    let hkdf = Hkdf::<Sha256>::new(Some(b"ghost:sealed-sender:v1"), shared_secret.as_bytes());
    let mut key = [0u8; 32];
    hkdf.expand(&envelope.aad, &mut key)
        .map_err(|_| INVALID_MESSAGE.to_string())?;
    let nonce_hash = blake3::hash(&envelope.nonce_id);
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&nonce_hash.as_bytes()[..24]);
    let plaintext_bytes =
        crate::crypto::decrypt_payload(&key, &nonce, &envelope.ciphertext, &envelope.aad)
            .map_err(|_| INVALID_MESSAGE.to_string())?;
    let plaintext: SealedPlaintext =
        bincode_deserialize(&plaintext_bytes).map_err(|_| INVALID_MESSAGE.to_string())?;
    verify_sender_certificate(&plaintext, now_ms)?;
    let verifying_key = VerifyingKey::from_bytes(&plaintext.sender_ed25519_pub)
        .map_err(|_| INVALID_MESSAGE.to_string())?;
    let mut signature_data =
        Vec::with_capacity(envelope.aad.len() + plaintext.sender_cert.len() + plaintext.body.len());
    signature_data.extend_from_slice(&envelope.aad);
    signature_data.extend_from_slice(&plaintext.sender_cert);
    signature_data.extend_from_slice(&plaintext.body);
    verifying_key
        .verify(
            &signature_data,
            &Signature::from_bytes(&plaintext.sender_sig),
        )
        .map_err(|_| INVALID_MESSAGE.to_string())?;
    Ok(plaintext)
}

pub(crate) fn nonce_from_id(nonce_id: &[u8; 16]) -> Vec<u8> {
    blake3::hash(nonce_id).as_bytes()[..24].to_vec()
}
