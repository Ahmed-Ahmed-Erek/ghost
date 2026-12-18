//! Sealed Sender: sender-anonymous 1:1 envelope construction and validation.
//!
//! All failures on the receive path collapse to [`INVALID_MESSAGE`] so callers
//! cannot distinguish padding, signature, token, or routing failures.

#![allow(clippy::type_complexity)]

mod seal;
mod token;
mod wire;

pub(crate) use seal::{seal_message, SealMessageInput};
pub(crate) use token::{validate_sealed_delivery_token, verify_sealed_delivery_token};
pub(crate) use wire::{decode_sealed_json, open_sealed_message, sender_certificate_signing_data};

#[cfg(test)]
pub(crate) use token::sealed_token_signing_data;
#[cfg(test)]
pub(crate) use wire::sealed_aad;

use crate::db;
use crate::protocol::SealedWireEnvelope;
use blake3;
use once_cell::sync::OnceCell;
use std::collections::{HashMap, HashSet};

pub(crate) const INVALID_MESSAGE: &str = "Invalid message";

static OUTBOUND_SEALED_TOKENS: OnceCell<tokio::sync::Mutex<HashMap<String, Vec<u8>>>> =
    OnceCell::new();
static SEALED_SUBSCRIBED_TOPICS: OnceCell<tokio::sync::Mutex<HashSet<String>>> = OnceCell::new();

pub(crate) fn outbound_sealed_tokens() -> &'static tokio::sync::Mutex<HashMap<String, Vec<u8>>> {
    OUTBOUND_SEALED_TOKENS.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

fn subscribed_topics() -> &'static tokio::sync::Mutex<HashSet<String>> {
    SEALED_SUBSCRIBED_TOPICS.get_or_init(|| tokio::sync::Mutex::new(HashSet::new()))
}

pub(crate) fn sealed_sender_topic(recipient_id: &str, epoch_bucket: u64) -> String {
    let input = format!("ghost-anon:v1:{recipient_id}:{epoch_bucket}");
    blake3::hash(input.as_bytes()).to_hex().to_string()
}

pub(crate) async fn subscribe_sealed_sender_topics(recipient_id: &str) -> Result<(), String> {
    let node = crate::api::GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let current_bucket = ((crate::unix_timestamp_millis() / 1000) / 300) as u64;
    let desired = (0..=2)
        .map(|offset| sealed_sender_topic(recipient_id, current_bucket.saturating_sub(offset)))
        .collect::<HashSet<_>>();
    let previous = subscribed_topics().lock().await.clone();
    for topic in previous.difference(&desired) {
        node.unsubscribe(topic.clone())
            .await
            .map_err(|error| format!("Failed to unsubscribe from sealed sender topic: {error}"))?;
    }
    for topic in desired.difference(&previous) {
        node.subscribe(topic.clone())
            .await
            .map_err(|error| format!("Failed to subscribe to sealed sender topic: {error}"))?;
    }
    *subscribed_topics().lock().await = desired;
    Ok(())
}

pub(crate) fn sealed_contact_allowed<'a>(
    sender_id: &str,
    allow_non_contacts: bool,
    contact_ids: impl Iterator<Item = &'a str>,
) -> bool {
    allow_non_contacts || contact_ids.into_iter().any(|contact| contact == sender_id)
}

pub(crate) fn sealed_sender_required_for_conversation(conversation_id: Option<&str>) -> bool {
    if db::get_sealed_sender_config()
        .map(|config| config.is_some_and(|(enabled, _, _)| enabled != 0))
        .unwrap_or(true)
    {
        return true;
    }
    conversation_id.is_some_and(|conversation_id| {
        db::get_conversation_privacy_settings(conversation_id)
            .map(|settings| settings.is_some_and(|settings| settings.5 != 0))
            .unwrap_or(true)
    })
}

pub(crate) async fn receive_sealed_envelope(
    envelope: SealedWireEnvelope,
    local_id: &str,
) -> Result<Option<String>, String> {
    let now_ms = crate::unix_timestamp_millis();
    let (plaintext, local_ed25519_pub) = {
        let identity_lock = crate::api::IDENTITY
            .get()
            .ok_or_else(|| "Local identity unavailable".to_string())?;
        let guard = identity_lock
            .read()
            .map_err(|_| "Local identity unavailable".to_string())?;
        let identity = guard
            .as_ref()
            .ok_or_else(|| "Local identity unavailable".to_string())?;
        let plaintext = open_sealed_message(&envelope, local_id, identity)?;
        let local_ed25519_pub: [u8; 32] = identity
            .ed_public
            .as_slice()
            .try_into()
            .map_err(|_| INVALID_MESSAGE.to_string())?;
        (plaintext, local_ed25519_pub)
    };
    verify_sealed_delivery_token(
        &envelope.delivery_token,
        &plaintext.sender_id,
        &local_ed25519_pub,
        now_ms,
    )
    .await?;
    if crate::api::should_drop_blocked_sender(&plaintext.sender_id, "sealed 1:1 message") {
        return Ok(None);
    }
    let (_, allow_non_contacts, _) = db::get_sealed_sender_config()?
        .map(|(enabled, allow, updated)| (enabled != 0, allow != 0, updated))
        .unwrap_or((false, false, 0));
    let contacts = db::get_contacts()?;
    if !sealed_contact_allowed(
        &plaintext.sender_id,
        allow_non_contacts,
        contacts.iter().map(|(peer_id, _, _, _)| peer_id.as_str()),
    ) {
        return Ok(None);
    }

    let message_id = uuid::Uuid::from_bytes(envelope.nonce_id).to_string();
    if crate::api::is_duplicate_message(&message_id).await
        || !db::claim_received_message(&message_id)?
    {
        return Ok(None);
    }
    let conversation_id = format!("conv_{}", plaintext.sender_id);
    let message = serde_json::json!({
        "type": "message",
        "messageId": &message_id,
        "senderId": &plaintext.sender_id,
        "recipientId": local_id,
        "conversationId": &conversation_id,
        "timestamp": now_ms,
        "sequenceNumber": 0,
        "sessionKeyId": "sealed-v1",
        "text": String::from_utf8_lossy(&plaintext.body),
    })
    .to_string();
    db::store_message_envelope(
        message_id,
        plaintext.sender_id,
        local_id.to_string(),
        conversation_id,
        now_ms,
        0,
        envelope.ciphertext,
        wire::nonce_from_id(&envelope.nonce_id),
        plaintext.sender_sig.to_vec(),
        "sealed-v1".to_string(),
    )?;
    Ok(Some(message))
}
