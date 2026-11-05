#![allow(clippy::type_complexity)]

use super::INVALID_MESSAGE;
use crate::protocol::{bincode_deserialize, SealedSenderToken, SealedWireEnvelope};
use blake3;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use once_cell::sync::OnceCell;
use std::collections::HashMap;

static SEALED_TOKEN_USES: OnceCell<tokio::sync::Mutex<HashMap<[u8; 32], (u32, i64)>>> =
    OnceCell::new();

fn sealed_token_uses() -> &'static tokio::sync::Mutex<HashMap<[u8; 32], (u32, i64)>> {
    SEALED_TOKEN_USES.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

pub(crate) fn sealed_token_signing_data(sender_id: &str, token: &SealedSenderToken) -> Vec<u8> {
    format!(
        "ghost:ss-token:v1:{sender_id}:{}:{}",
        token.expires_at_ms, token.remaining_uses
    )
    .into_bytes()
}

pub(crate) async fn verify_sealed_delivery_token(
    encoded: &[u8],
    sender_id: &str,
    recipient_ed25519_pub: &[u8; 32],
    now_ms: i64,
) -> Result<(), String> {
    verify_sealed_delivery_token_inner(encoded, sender_id, recipient_ed25519_pub, now_ms)
        .await
        .map_err(|_| INVALID_MESSAGE.to_string())
}

async fn verify_sealed_delivery_token_inner(
    encoded: &[u8],
    sender_id: &str,
    recipient_ed25519_pub: &[u8; 32],
    now_ms: i64,
) -> Result<(), String> {
    let token = validate_sealed_delivery_token(encoded, sender_id, recipient_ed25519_pub, now_ms)?;
    let token_hash = *blake3::hash(encoded).as_bytes();
    let mut uses = sealed_token_uses().lock().await;
    uses.retain(|_, (_, expires_at_ms)| *expires_at_ms >= now_ms);
    let (consumed, _) = uses.entry(token_hash).or_insert((0, token.expires_at_ms));
    if *consumed >= token.remaining_uses {
        return Err("Sealed delivery token use limit reached".to_string());
    }
    *consumed += 1;
    Ok(())
}

pub(crate) fn validate_sealed_delivery_token(
    encoded: &[u8],
    sender_id: &str,
    recipient_ed25519_pub: &[u8; 32],
    now_ms: i64,
) -> Result<SealedSenderToken, String> {
    if encoded.is_empty() || encoded.len() > SealedWireEnvelope::MAX_TOKEN_BYTES {
        return Err(INVALID_MESSAGE.to_string());
    }
    let token: SealedSenderToken =
        bincode_deserialize(encoded).map_err(|_| INVALID_MESSAGE.to_string())?;
    if token.expires_at_ms < now_ms || token.remaining_uses == 0 {
        return Err(INVALID_MESSAGE.to_string());
    }
    let verifying_key =
        VerifyingKey::from_bytes(recipient_ed25519_pub).map_err(|_| INVALID_MESSAGE.to_string())?;
    verifying_key
        .verify(
            &sealed_token_signing_data(sender_id, &token),
            &Signature::from_bytes(&token.signature),
        )
        .map_err(|_| INVALID_MESSAGE.to_string())?;
    Ok(token)
}
