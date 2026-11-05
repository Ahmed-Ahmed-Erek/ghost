//!
//! The process-local `mailbox_store()` alone can never deliver across devices
//! (sender and recipient read different stores); it is the durable *cache*,
//! and this relay is the cross-device path. Everything here is best-effort:
//! DHT reachability depends on currently connected peers (no bootstrap), so
//! failures only warn and the local cache + sender-side SQLite spool remain.

use std::sync::Arc;
use tokio::sync::Mutex;

use libp2p::kad;
use once_cell::sync::OnceCell;

use crate::api::get_ghost_node;
use crate::dedup::DedupCache;

/// DHT record key for a blind-mailbox slot.
pub(crate) fn mailbox_dht_key(slot: &[u8; 32]) -> kad::RecordKey {
    kad::RecordKey::new(&format!("ghost-mailbox-{}", hex::encode(slot)))
}

/// Best-effort publish of a sealed envelope to the DHT relay.
pub(crate) async fn relay_envelope_to_dht(envelope: &p2p_network::mailbox::SealedEnvelope) {
    let bytes = match serde_json::to_vec(envelope) {
        Ok(bytes) => bytes,
        Err(error) => {
            log::warn!("Mailbox DHT relay serialization failed: {error}");
            return;
        }
    };
    let node = match get_ghost_node() {
        Some(node) => node,
        None => return,
    };
    let key = mailbox_dht_key(&envelope.slot);
    if let Err(error) = node.put_record(key, bytes).await {
        log::warn!("Mailbox DHT relay put failed (cached locally): {error}");
    }
}

/// IDs of DHT-relayed envelopes already delivered this session. Kademlia has
/// no delete primitive, so without this every poll would re-deliver the same
/// envelopes until their TTL expires. (Downstream layers — SQLite unique
/// constraints, `claim_received_message` — reject true duplicates anyway.)
static CONSUMED_MAILBOX_IDS: OnceCell<Arc<Mutex<DedupCache>>> = OnceCell::new();

fn mailbox_consumed() -> &'static Arc<Mutex<DedupCache>> {
    CONSUMED_MAILBOX_IDS.get_or_init(|| Arc::new(Mutex::new(DedupCache::new())))
}

/// Best-effort fetch of relayed envelopes for `slot` from the DHT.
/// Returns unpadded inner payloads, skipping expired/consumed envelopes.
pub(crate) async fn fetch_dht_envelopes_for_slot(slot: &[u8; 32]) -> Vec<Vec<u8>> {
    let node = match get_ghost_node() {
        Some(node) => node,
        None => return Vec::new(),
    };
    let bytes = match node.get_record(mailbox_dht_key(slot)).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Vec::new(),
        Err(error) => {
            log::debug!("Mailbox DHT poll missed: {error}");
            return Vec::new();
        }
    };
    let envelope: p2p_network::mailbox::SealedEnvelope = match serde_json::from_slice(&bytes) {
        Ok(envelope) => envelope,
        Err(error) => {
            log::warn!("Mailbox DHT poll got undecodable envelope: {error}");
            return Vec::new();
        }
    };
    if envelope.slot != *slot {
        log::warn!("Mailbox DHT poll got envelope for a different slot; ignoring");
        return Vec::new();
    }
    if envelope.expires_at_ms <= chrono::Utc::now().timestamp_millis() {
        return Vec::new();
    }
    let already_seen = mailbox_consumed()
        .lock()
        .await
        .check_and_insert(&envelope.envelope_id);
    if already_seen {
        return Vec::new();
    }
    match envelope.unpadded_ciphertext() {
        Ok(payload) => vec![payload],
        Err(error) => {
            log::warn!("Mailbox DHT envelope unpad failed: {error}");
            Vec::new()
        }
    }
}
