//!
//! The process-local `mailbox_store()` alone cannot deliver across devices.
//! Kademlia stores one value per key, so each DHT value is a bounded mailbox
//! record containing multiple envelopes and per-envelope deletion receipts.
//! Records are merged on read, but concurrent writers and unreachable peers
//! can still leave divergent replicas; expiration remains the final cleanup.

use std::collections::{HashMap, HashSet};

use libp2p::kad;
use serde::{Deserialize, Serialize};

use crate::api::get_ghost_node;

const MAILBOX_RECORD_VERSION: u8 = 1;
const MAX_ENVELOPES_PER_DHT_RECORD: usize = 128;
const MAX_DELETION_RECEIPTS_PER_DHT_RECORD: usize = 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct DhtMailboxRecord {
    version: u8,
    envelopes: Vec<p2p_network::mailbox::SealedEnvelope>,
    deletion_receipts: Vec<p2p_network::mailbox::BlindDeletionReceipt>,
}

/// DHT record key for a pairwise mailbox slot.
pub(crate) fn mailbox_dht_key(slot: &[u8; 32]) -> kad::RecordKey {
    kad::RecordKey::new(&format!("ghost-mailbox-{}", hex::encode(slot)))
}

fn merge_records(
    records: impl IntoIterator<Item = Vec<u8>>,
    slot: &[u8; 32],
) -> Result<DhtMailboxRecord, String> {
    let now = chrono::Utc::now().timestamp_millis();
    let mut envelopes = HashMap::new();
    let mut receipts = HashMap::new();

    for bytes in records {
        let parsed = serde_json::from_slice::<DhtMailboxRecord>(&bytes)
            .ok()
            .filter(|record| record.version == MAILBOX_RECORD_VERSION);
        if let Some(record) = parsed {
            for envelope in record.envelopes {
                if envelope.slot == *slot
                    && envelope.expires_at_ms > now
                    && envelope.unpadded_ciphertext().is_ok()
                {
                    envelopes
                        .entry(envelope.envelope_id.clone())
                        .or_insert(envelope);
                }
            }
            for receipt in record.deletion_receipts {
                if receipt.slot == *slot && receipt.verify().is_ok() {
                    receipts
                        .entry(receipt.envelope_id.clone())
                        .or_insert(receipt);
                }
            }
            continue;
        }

        if let Ok(envelope) = serde_json::from_slice::<p2p_network::mailbox::SealedEnvelope>(&bytes)
        {
            if envelope.slot == *slot
                && envelope.expires_at_ms > now
                && envelope.unpadded_ciphertext().is_ok()
            {
                envelopes
                    .entry(envelope.envelope_id.clone())
                    .or_insert(envelope);
            }
            continue;
        }

        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            if value["record_type"].as_str() == Some("deletion") {
                if let Ok(receipt) = serde_json::from_value::<
                    p2p_network::mailbox::BlindDeletionReceipt,
                >(value["receipt"].clone())
                {
                    if receipt.slot == *slot && receipt.verify().is_ok() {
                        receipts
                            .entry(receipt.envelope_id.clone())
                            .or_insert(receipt);
                    }
                }
            }
        }
    }

    receipts.retain(|envelope_id, receipt| {
        if receipt.expires_at_ms == 0 {
            return envelopes
                .get(envelope_id)
                .is_some_and(|envelope| receipt.matches_envelope(envelope));
        }
        receipt.expires_at_ms > now
            && envelopes
                .get(envelope_id)
                .is_none_or(|envelope| receipt.matches_envelope(envelope))
    });
    if receipts.len() > MAX_DELETION_RECEIPTS_PER_DHT_RECORD {
        return Err(format!(
            "Merged mailbox record exceeds {MAX_DELETION_RECEIPTS_PER_DHT_RECORD} deletion receipts"
        ));
    }

    // Keep old receipts next to their envelopes for compatibility. New receipts
    // carry their own expiry and can replace the full envelope with a tombstone.
    envelopes.retain(|envelope_id, _| {
        receipts
            .get(envelope_id)
            .is_none_or(|receipt| receipt.expires_at_ms == 0)
    });
    let mut envelopes: Vec<_> = envelopes.into_values().collect();
    envelopes.sort_unstable_by(|a, b| a.envelope_id.cmp(&b.envelope_id));
    let mut deletion_receipts: Vec<_> = receipts.into_values().collect();
    deletion_receipts.sort_unstable_by(|a, b| a.envelope_id.cmp(&b.envelope_id));
    Ok(DhtMailboxRecord {
        version: MAILBOX_RECORD_VERSION,
        envelopes,
        deletion_receipts,
    })
}

fn active_record_expiry(record: &DhtMailboxRecord) -> Option<i64> {
    record
        .envelopes
        .iter()
        .map(|envelope| envelope.expires_at_ms)
        .chain(
            record
                .deletion_receipts
                .iter()
                .map(|receipt| receipt.expires_at_ms),
        )
        .max()
}

fn pending_envelope_count(record: &DhtMailboxRecord) -> usize {
    let deleted_ids: HashSet<_> = record
        .deletion_receipts
        .iter()
        .map(|receipt| receipt.envelope_id.as_str())
        .collect();
    record
        .envelopes
        .iter()
        .filter(|envelope| !deleted_ids.contains(envelope.envelope_id.as_str()))
        .count()
}

async fn publish_merged_record(
    node: &crate::network::GhostNode,
    key: kad::RecordKey,
    record: &DhtMailboxRecord,
) -> Result<(), String> {
    let pending_count = pending_envelope_count(record);
    if pending_count > MAX_ENVELOPES_PER_DHT_RECORD {
        return Err(format!(
            "Merged mailbox record exceeds {MAX_ENVELOPES_PER_DHT_RECORD} pending messages"
        ));
    }
    let now = chrono::Utc::now().timestamp_millis();
    let expires_at = active_record_expiry(record)
        .ok_or_else(|| "Mailbox record has no unexpired envelopes".to_string())?;
    let ttl_ms = expires_at.saturating_sub(now);
    if ttl_ms <= 0 {
        return Err("Mailbox record has expired".to_string());
    }
    let bytes = serde_json::to_vec(record)
        .map_err(|error| format!("Mailbox DHT record serialization failed: {error}"))?;
    if bytes.len() > crate::protocol::MAX_PACKET_BYTES {
        return Err("Merged mailbox record exceeds the DHT record size limit".to_string());
    }
    node.put_record_with_ttl(key, bytes, std::time::Duration::from_millis(ttl_ms as u64))
        .await
        .map_err(|error| format!("Mailbox DHT relay did not reach quorum: {error}"))
}

/// Merge and publish a sealed envelope without replacing other messages in the
/// same pairwise mailbox slot. The bounded record fails closed when full.
pub(crate) async fn relay_envelope_to_dht(
    envelope: &p2p_network::mailbox::SealedEnvelope,
) -> Result<(), String> {
    let node = get_ghost_node().ok_or_else(|| "P2P node is unavailable".to_string())?;
    let key = mailbox_dht_key(&envelope.slot);
    let existing = node
        .get_records(key.clone())
        .await
        .map_err(|error| format!("Could not inspect existing mailbox DHT records: {error}"))?;
    let mut record = merge_records(existing, &envelope.slot)?;

    if record
        .deletion_receipts
        .iter()
        .any(|stored| stored.envelope_id == envelope.envelope_id)
        || record
            .envelopes
            .iter()
            .any(|stored| stored.envelope_id == envelope.envelope_id)
    {
        return Ok(());
    }
    let pending_count = pending_envelope_count(&record);
    if pending_count >= MAX_ENVELOPES_PER_DHT_RECORD {
        return Err(format!(
            "Mailbox DHT record is full ({MAX_ENVELOPES_PER_DHT_RECORD} pending messages); retry after delivery or expiration"
        ));
    }
    record.envelopes.push(envelope.clone());
    publish_merged_record(node, key, &record).await
}

/// Retrieve the merged, unexpired envelope set returned by this Kademlia
/// query. This is best-effort: disconnected or unavailable replicas are not
/// observable, so callers must retain durable local state and retry.
pub(crate) async fn fetch_dht_envelopes_for_slot(
    slot: &[u8; 32],
) -> Vec<p2p_network::mailbox::SealedEnvelope> {
    let node = match get_ghost_node() {
        Some(node) => node,
        None => return Vec::new(),
    };
    let records = match node.get_records(mailbox_dht_key(slot)).await {
        Ok(records) => records,
        Err(error) => {
            log::debug!("Mailbox DHT poll missed: {error}");
            return Vec::new();
        }
    };
    match merge_records(records, slot) {
        Ok(record) => record.envelopes,
        Err(error) => {
            log::warn!("Mailbox DHT record could not be merged safely: {error}");
            Vec::new()
        }
    }
}

/// Merge a signed per-envelope receipt into the mailbox record after the
/// receiver has durably saved the message. Replication is quorum-based and
/// cannot prove deletion from unavailable peers; TTL bounds their lifetime.
pub(crate) async fn acknowledge_dht_envelope(
    receipt: &p2p_network::mailbox::BlindDeletionReceipt,
) -> Result<(), String> {
    receipt.verify().map_err(|error| error.to_string())?;
    let node = get_ghost_node().ok_or_else(|| "P2P node is unavailable".to_string())?;
    let key = mailbox_dht_key(&receipt.slot);
    let existing = node
        .get_records(key.clone())
        .await
        .map_err(|error| error.to_string())?;
    let mut record = merge_records(existing, &receipt.slot)?;

    if record
        .deletion_receipts
        .iter()
        .any(|stored| stored.envelope_id == receipt.envelope_id)
    {
        return Ok(());
    }
    let stored_envelope = record
        .envelopes
        .iter()
        .find(|stored| stored.envelope_id == receipt.envelope_id);
    let Some(stored_envelope) = stored_envelope else {
        return Err("Deletion receipt does not match any stored DHT envelope".to_string());
    };
    if !receipt.matches_envelope(stored_envelope) {
        return Err("Deletion receipt signer does not match the envelope recipient".to_string());
    }
    record.deletion_receipts.push(receipt.clone());
    if receipt.expires_at_ms > 0 {
        record
            .envelopes
            .retain(|stored| stored.envelope_id != receipt.envelope_id);
    }
    publish_merged_record(node, key, &record).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn merging_replica_records_preserves_each_message_and_selective_receipts() {
        let slot = [0x51; 32];
        let recipient = SigningKey::from_bytes(&[0x82; 32]);
        let recipient_pub = recipient.verifying_key().to_bytes();
        let first = p2p_network::mailbox::SealedEnvelope::new_for_recipient(
            slot,
            b"first".to_vec(),
            3600,
            recipient_pub,
            &[0x91; 32],
        )
        .unwrap();
        let second = p2p_network::mailbox::SealedEnvelope::new_for_recipient(
            slot,
            b"second".to_vec(),
            3600,
            recipient_pub,
            &[0x91; 32],
        )
        .unwrap();
        let first_id = first.envelope_id.clone();
        let second_id = second.envelope_id.clone();
        let first_signing_key =
            p2p_network::mailbox::derive_mailbox_receipt_signing_key(&[0x91; 32], &first_id)
                .unwrap();
        let mut receipt = p2p_network::mailbox::BlindDeletionReceipt {
            envelope_id: first_id.clone(),
            slot,
            recipient_pub: first_signing_key.verifying_key().to_bytes(),
            recipient_salt: Some(
                p2p_network::mailbox::derive_recipient_salt(&[0x91; 32], &first_id).unwrap(),
            ),
            recipient_binding: first.recipient_binding,
            expires_at_ms: first.expires_at_ms,
            signature: Vec::new(),
        };
        receipt.signature = first_signing_key
            .sign(&receipt.signing_bytes())
            .to_bytes()
            .to_vec();
        let attacker = SigningKey::from_bytes(&[0x83; 32]);
        let mut forged_receipt = p2p_network::mailbox::BlindDeletionReceipt {
            envelope_id: second_id.clone(),
            slot,
            recipient_pub: attacker.verifying_key().to_bytes(),
            recipient_salt: Some(
                p2p_network::mailbox::derive_recipient_salt(&[0x91; 32], &second_id).unwrap(),
            ),
            recipient_binding: second.recipient_binding,
            expires_at_ms: second.expires_at_ms,
            signature: Vec::new(),
        };
        forged_receipt.signature = attacker
            .sign(&forged_receipt.signing_bytes())
            .to_bytes()
            .to_vec();

        let replica_a = DhtMailboxRecord {
            version: MAILBOX_RECORD_VERSION,
            envelopes: vec![first.clone()],
            deletion_receipts: vec![receipt, forged_receipt],
        };
        let replica_b = DhtMailboxRecord {
            version: MAILBOX_RECORD_VERSION,
            envelopes: vec![first, second],
            deletion_receipts: Vec::new(),
        };
        let merged = merge_records(
            [
                serde_json::to_vec(&replica_a).unwrap(),
                serde_json::to_vec(&replica_b).unwrap(),
            ],
            &slot,
        )
        .unwrap();

        assert_eq!(merged.envelopes.len(), 1);
        assert_eq!(pending_envelope_count(&merged), 1);
        assert_eq!(merged.deletion_receipts.len(), 1);
        let deleted_ids: HashSet<_> = merged
            .deletion_receipts
            .iter()
            .map(|item| item.envelope_id.as_str())
            .collect();
        let visible_ids: HashSet<_> = merged
            .envelopes
            .iter()
            .map(|item| item.envelope_id.as_str())
            .collect();
        assert_eq!(visible_ids, HashSet::from([second_id.as_str()]));
        assert!(deleted_ids.contains(first_id.as_str()));
    }

    #[test]
    fn merge_accepts_legacy_single_envelope_records() {
        let slot = [0x33; 32];
        let envelope =
            p2p_network::mailbox::SealedEnvelope::new(slot, b"legacy".to_vec(), 3600).unwrap();
        let merged = merge_records(vec![serde_json::to_vec(&envelope).unwrap()], &slot).unwrap();
        assert_eq!(merged.envelopes, vec![envelope]);
        assert!(merged.deletion_receipts.is_empty());
    }

    #[test]
    fn new_envelopes_do_not_publish_the_recipient_identity_and_tombstones_survive_stale_copies() {
        let slot = [0x33; 32];
        let shared_secret = [0x42; 32];
        let recipient = SigningKey::from_bytes(&[0x82; 32]);
        let recipient_pub = recipient.verifying_key().to_bytes();
        let envelope = p2p_network::mailbox::SealedEnvelope::new_for_recipient(
            slot,
            b"private".to_vec(),
            3600,
            recipient_pub,
            &shared_secret,
        )
        .unwrap();
        let serialized = serde_json::to_value(&envelope).unwrap();
        assert!(serialized.get("recipient_pub").is_none());
        assert!(serialized.get("recipient_binding").is_some());

        let recipient_salt =
            p2p_network::mailbox::derive_recipient_salt(&shared_secret, &envelope.envelope_id)
                .unwrap();
        let recipient_signing_key = p2p_network::mailbox::derive_mailbox_receipt_signing_key(
            &shared_secret,
            &envelope.envelope_id,
        )
        .unwrap();
        let mut receipt = p2p_network::mailbox::BlindDeletionReceipt {
            envelope_id: envelope.envelope_id.clone(),
            slot,
            recipient_pub: recipient_signing_key.verifying_key().to_bytes(),
            recipient_salt: Some(recipient_salt),
            recipient_binding: envelope.recipient_binding,
            expires_at_ms: envelope.expires_at_ms,
            signature: Vec::new(),
        };
        assert_ne!(receipt.recipient_pub, recipient_pub);
        receipt.signature = recipient_signing_key
            .sign(&receipt.signing_bytes())
            .to_bytes()
            .to_vec();
        let tombstone_record = DhtMailboxRecord {
            version: MAILBOX_RECORD_VERSION,
            envelopes: Vec::new(),
            deletion_receipts: vec![receipt],
        };
        let stale_replica = DhtMailboxRecord {
            version: MAILBOX_RECORD_VERSION,
            envelopes: vec![envelope.clone()],
            deletion_receipts: Vec::new(),
        };
        let merged = merge_records(
            [
                serde_json::to_vec(&tombstone_record).unwrap(),
                serde_json::to_vec(&stale_replica).unwrap(),
            ],
            &slot,
        )
        .unwrap();

        assert!(merged.envelopes.is_empty());
        assert_eq!(merged.deletion_receipts.len(), 1);
    }
}
