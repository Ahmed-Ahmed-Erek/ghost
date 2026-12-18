use super::wire::sealed_aad;
use crate::crypto::IdentityKeypair;
use crate::protocol::{bincode_serialize, SealedPlaintext, SealedWireEnvelope};
use base64::engine::general_purpose;
use base64::Engine;
use blake3;
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use std::time::Duration;
use zeroize::Zeroizing;

pub(crate) struct SealMessageInput<'a> {
    pub recipient_id: &'a str,
    pub recipient_x25519_pub: &'a [u8; 32],
    pub sender_id: &'a str,
    pub body: &'a [u8],
    pub sender_cert: &'a [u8],
    pub delivery_token: &'a [u8],
    pub ttl: Duration,
    pub identity: &'a IdentityKeypair,
}

pub(crate) fn seal_message(input: SealMessageInput<'_>) -> Result<SealedWireEnvelope, String> {
    let SealMessageInput {
        recipient_id,
        recipient_x25519_pub,
        sender_id,
        body,
        sender_cert,
        delivery_token,
        ttl,
        identity,
    } = input;
    if ttl.is_zero() || ttl > Duration::from_millis(SealedWireEnvelope::MAX_TTL_MS as u64) {
        return Err("Sealed message TTL must be between 1 ms and 5 minutes".to_string());
    }
    if delivery_token.is_empty() {
        return Err("Sealed Sender requires a recipient-issued delivery token".to_string());
    }
    let now_ms = crate::unix_timestamp_millis();
    let expires_at_ms = now_ms
        .checked_add(i64::try_from(ttl.as_millis()).map_err(|_| "Invalid sealed TTL")?)
        .ok_or_else(|| "Invalid sealed message expiry".to_string())?;
    let epoch_bucket = (now_ms / 1000 / 300) as u64;
    let nonce_id = *uuid::Uuid::new_v4().as_bytes();
    let mut envelope = SealedWireEnvelope {
        version: SealedWireEnvelope::VERSION,
        recipient_id: recipient_id.to_string(),
        epoch_bucket,
        ephemeral_x25519: [0; 32],
        expires_at_ms,
        nonce_id,
        delivery_token: delivery_token.to_vec(),
        aad: Vec::new(),
        ciphertext: Vec::new(),
    };
    envelope.aad = sealed_aad(&envelope);

    let sender_public: [u8; 32] = identity
        .ed_public
        .as_slice()
        .try_into()
        .map_err(|_| "Invalid local Ed25519 public key")?;
    if general_purpose::URL_SAFE_NO_PAD.encode(sender_public) != sender_id {
        return Err("Local profile ID does not match the unlocked identity".to_string());
    }
    let signature = identity
        .sign(&[envelope.aad.as_slice(), sender_cert, body].concat())
        .map_err(|_| "Could not sign sealed message")?;
    let sender_sig: [u8; 64] = signature
        .as_slice()
        .try_into()
        .map_err(|_| "Invalid local Ed25519 signature")?;
    let plaintext = SealedPlaintext {
        sender_id: sender_id.to_string(),
        sender_ed25519_pub: sender_public,
        sender_cert: sender_cert.to_vec(),
        sender_sig,
        body: body.to_vec(),
    };
    let plaintext_bytes = bincode_serialize(&plaintext)?;

    // Wrap the ephemeral private key in `Zeroizing` so every return path (including
    // AEAD/HKDF failures) scrubs it as soon as this scope exits, immediately after
    // the ciphertext has been produced.
    let mut ephemeral_seed = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut ephemeral_seed[..]);
    let ephemeral_secret = x25519_dalek::StaticSecret::from(*ephemeral_seed);
    let ephemeral_public = x25519_dalek::PublicKey::from(&ephemeral_secret);
    envelope.ephemeral_x25519 = *ephemeral_public.as_bytes();
    let recipient_public = x25519_dalek::PublicKey::from(*recipient_x25519_pub);
    let shared_secret = Zeroizing::new(ephemeral_secret.diffie_hellman(&recipient_public));
    let hkdf = Hkdf::<Sha256>::new(Some(b"ghost:sealed-sender:v1"), shared_secret.as_bytes());
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf.expand(&envelope.aad, key.as_mut())
        .map_err(|_| "Could not derive sealed message key")?;
    let nonce_hash = blake3::hash(&envelope.nonce_id);
    let mut nonce = [0u8; 24];
    nonce.copy_from_slice(&nonce_hash.as_bytes()[..24]);
    envelope.ciphertext =
        crate::crypto::encrypt_with_nonce(key.as_ref(), &plaintext_bytes, &nonce, &envelope.aad)
            .map_err(|_| "Could not encrypt sealed message")?;
    envelope
        .validate()
        .map_err(|_| "Invalid sealed envelope".to_string())?;
    Ok(envelope)
}
