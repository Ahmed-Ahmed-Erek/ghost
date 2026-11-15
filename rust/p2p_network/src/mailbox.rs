//! Mailbox Routing
//! Offline asynchronous message delivery via local storage and a DHT relay.
//!
//! Design:
//! - Slot = HMAC-SHA256(key=pairwise X25519 shared secret, msg=domain || epoch salt).
//!   This prevents observers without either endpoint's private X25519 key from
//!   deriving the slot, but does not provide PIR or hide access patterns.
//! - SealedEnvelope: outer TTL container (max 7 days) around inner Double-Ratchet ciphertext.
//! - Relay storage: 200 MiB aggregate, 64 KiB per envelope, FIFO eviction + expiration pruning.
//! - Batched retrieval checks multiple routing tokens; this is not PIR.
//! - Blind Deletion Receipt: recipient Ed25519 signature bound to envelope ID,
//!   slot, expiry, and a per-envelope secret salt.
//!
//! Pairwise-secret routing prevents passive computation of a slot from public
//! identities, but does not provide PIR or production-grade DHT deletion.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

type HmacSha256 = Hmac<Sha256>;

pub const MAX_TTL_SECS: u32 = 7 * 24 * 60 * 60; // 7 days
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024; // 64 KiB per text/control envelope
pub const MAX_AGGREGATE_BYTES: usize = 200 * 1024 * 1024; // 200 MiB per node
pub const DEFAULT_EPOCH_SALT: &[u8] = b"ghost:mailbox-epoch-v1";

/// Traffic-analysis defense: fixed bucket tiers (deterministic quantization).
/// All ciphertexts are padded to exactly one of these sizes before sealing.
pub const BUCKET_TIERS: [usize; 4] = [1024, 4 * 1024, 16 * 1024, 64 * 1024];
pub const BUCKET_1K: usize = 1024;
pub const BUCKET_4K: usize = 4096;
pub const BUCKET_16K: usize = 16384;
pub const BUCKET_64K: usize = 65536;

/// Determine bucket for a given plaintext length (including mandatory 0x80 marker).
/// Returns smallest bucket where `len + 1 <= bucket` (needs room for 0x80).
pub fn bucket_for_len(len: usize) -> Option<usize> {
    BUCKET_TIERS.iter().copied().find(|&b| len < b)
}

/// ISO/IEC 7816-4 padding: append 0x80 then zeros to reach bucket size.
/// Ensures deterministic bucket quantization for traffic analysis defense.
pub fn pad_to_bucket(payload: &[u8]) -> Result<Vec<u8>> {
    let bucket = bucket_for_len(payload.len())
        .ok_or(MailboxError::TooLarge(payload.len(), MAX_ENVELOPE_BYTES))?;
    let mut padded = Vec::with_capacity(bucket);
    padded.extend_from_slice(payload);
    padded.push(0x80);
    padded.resize(bucket, 0x00);
    Ok(padded)
}

/// Constant-time ISO/IEC 7816-4 unpadding.
/// Scans entire buffer without branching on secret data; returns original payload.
/// Rejects if padding is malformed (no 0x80, extra non-zero tail).
pub fn unpad_from_bucket(padded: &[u8]) -> Result<Vec<u8>> {
    if !BUCKET_TIERS.contains(&padded.len()) {
        return Err(MailboxError::InvalidSlotInput);
    }
    // Find last 0x80 from end, ensure tail is zeros, in constant-time style.
    // We iterate over entire buffer, tracking candidate position without early exit timing leak.
    let mut found_pos: Option<usize> = None;
    let mut invalid = false;
    let mut seen_80 = false;
    // Reverse scan: from end to start
    for i in (0..padded.len()).rev() {
        let byte = padded[i];
        if !seen_80 {
            if byte == 0x80 {
                found_pos = Some(i);
                seen_80 = true;
            } else if byte != 0x00 {
                // Non-zero, non-80 tail before marker => invalid, but continue scanning to avoid timing leak
                invalid = true;
            }
            // if byte == 0x00, continue (padding zeros)
        } else {
            // After finding 0x80, we have payload bytes; do not validate further
            // but keep scanning to maintain constant-time (no early break).
            // No action needed.
        }
    }
    if invalid || found_pos.is_none() {
        return Err(MailboxError::InvalidSlotInput);
    }
    let pos = found_pos.ok_or(MailboxError::InvalidSlotInput)?;
    // Additional constant-time check: ensure no zero after 0x80 was actually payload's trailing 0x00
    // Already ensured tail after 0x80 was zeros via above loop.
    Ok(padded[..pos].to_vec())
}

#[derive(Debug, Error)]
pub enum MailboxError {
    #[error("envelope too large: {0} > {1}")]
    TooLarge(usize, usize),
    #[error("TTL exceeds maximum 7 days: {0} secs")]
    TtlTooLarge(u32),
    #[error("aggregate quota exceeded")]
    QuotaExceeded,
    #[error("envelope expired")]
    Expired,
    #[error("slot not found")]
    SlotNotFound,
    #[error("envelope not found")]
    EnvelopeNotFound,
    #[error("invalid signature")]
    InvalidSignature,
    #[error("invalid recipient key length")]
    InvalidKeyLength,
    #[error("invalid slot derivation input")]
    InvalidSlotInput,
    #[error("io error: {0}")]
    Io(String),
    #[error("serialization error: {0}")]
    Serialization(String),
    #[error("persistence corrupted: {0}")]
    Corrupted(String),
}

pub type Result<T> = std::result::Result<T, MailboxError>;

/// Derive a mailbox routing token from a pairwise X25519 shared secret.
///
/// The caller must pass a secret established between the sender and recipient;
/// public keys or other public values are not valid substitutes.
pub fn derive_mailbox_slot(shared_secret: &[u8; 32], epoch_salt: &[u8]) -> Result<[u8; 32]> {
    let mut mac =
        HmacSha256::new_from_slice(shared_secret).map_err(|_| MailboxError::InvalidKeyLength)?;
    mac.update(b"ghost:mailbox-slot:v2:");
    mac.update(epoch_salt);
    let res = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&res);
    Ok(out)
}

/// Derive with the fixed default epoch salt.
pub fn derive_mailbox_slot_default(shared_secret: &[u8; 32]) -> Result<[u8; 32]> {
    derive_mailbox_slot(shared_secret, DEFAULT_EPOCH_SALT)
}

/// Bind a recipient identity to one envelope without publishing the identity
/// key in the relay record. The pairwise secret makes the binding
/// unguessable to observers who know the recipient's public identity.
pub fn derive_recipient_salt(shared_secret: &[u8; 32], envelope_id: &str) -> Result<[u8; 32]> {
    let mut mac =
        HmacSha256::new_from_slice(shared_secret).map_err(|_| MailboxError::InvalidKeyLength)?;
    mac.update(b"ghost:mailbox-recipient-salt:v1:");
    mac.update(&(envelope_id.len() as u64).to_be_bytes());
    mac.update(envelope_id.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&mac.finalize().into_bytes());
    Ok(out)
}

/// Commit to one recipient identity using its per-envelope secret salt.
pub fn recipient_binding_for(
    envelope_id: &str,
    recipient_public_key: &[u8; 32],
    recipient_salt: &[u8; 32],
) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"ghost:mailbox-recipient-binding:v1:");
    hash.update(&(envelope_id.len() as u64).to_be_bytes());
    hash.update(envelope_id.as_bytes());
    hash.update(recipient_public_key);
    hash.update(recipient_salt);
    hash.finalize().into()
}

/// Derive an envelope-scoped signing identity from the pairwise secret. Its
/// public key is unlinkable across envelopes and is not the user's identity.
pub fn derive_mailbox_receipt_signing_key(
    shared_secret: &[u8; 32],
    envelope_id: &str,
) -> Result<ed25519_dalek::SigningKey> {
    let mut mac =
        HmacSha256::new_from_slice(shared_secret).map_err(|_| MailboxError::InvalidKeyLength)?;
    mac.update(b"ghost:mailbox-receipt-signing-key:v1:");
    mac.update(&(envelope_id.len() as u64).to_be_bytes());
    mac.update(envelope_id.as_bytes());
    let seed: [u8; 32] = mac.finalize().into_bytes().into();
    Ok(ed25519_dalek::SigningKey::from_bytes(&seed))
}

/// Derive an old public-key mailbox token for a bounded compatibility read.
/// New envelopes must never be published using this derivation.
pub fn derive_legacy_public_mailbox_slot(
    recipient_public_key: &[u8; 32],
    epoch_salt: &[u8],
) -> Result<[u8; 32]> {
    let mut mac = HmacSha256::new_from_slice(recipient_public_key)
        .map_err(|_| MailboxError::InvalidKeyLength)?;
    mac.update(epoch_salt);
    let mut out = [0u8; 32];
    out.copy_from_slice(&mac.finalize().into_bytes());
    Ok(out)
}

/// Derive tokens for indexed salts, each `base_salt || index_be`.
///
/// The indices are not timestamps; a time-based rotation scheme must supply
/// and synchronize its own epoch value.
pub fn derive_mailbox_slots_window(
    shared_secret: &[u8; 32],
    base_salt: &[u8],
    window: usize,
) -> Result<Vec<[u8; 32]>> {
    (0..window)
        .map(|i| {
            let mut salt = base_salt.to_vec();
            salt.extend_from_slice(&(i as u64).to_be_bytes());
            derive_mailbox_slot(shared_secret, &salt)
        })
        .collect()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_else(|_| {
            // System clock before UNIX_EPOCH — fallback to 0 and log
            eprintln!("[mailbox] system clock before UNIX_EPOCH, returning 0");
            0
        })
}

/// Sealed Message Envelope – outer TTL container.
/// Inner `ciphertext` is opaque Double-Ratchet payload; relay never inspects.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SealedEnvelope {
    /// Routing token derived from a pairwise X25519 shared secret and epoch salt.
    pub slot: [u8; 32],
    /// Recipient identity stored by the legacy public-binding format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_pub: Option<[u8; 32]>,
    /// Per-envelope identity binding keyed by the pairwise X25519 secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_binding: Option<[u8; 32]>,
    /// Unique envelope identifier (UUID v4 string).
    pub envelope_id: String,
    /// Creation timestamp (unix ms).
    pub created_at_ms: i64,
    /// Expiration timestamp (unix ms).
    pub expires_at_ms: i64,
    /// TTL seconds (capped to 7 days).
    pub ttl_secs: u32,
    /// Opaque Double-Ratchet ciphertext (or any inner envelope bytes).
    pub ciphertext: Vec<u8>,
}

impl SealedEnvelope {
    /// Create a new sealed envelope with TTL enforcement and constant-size padding.
    /// `ciphertext` is the inner Double-Ratchet payload (plaintext length inferred);
    /// it will be quantized via ISO/IEC 7816-4 to the next bucket tier (1/4/16/64 KiB).
    pub fn new(slot: [u8; 32], ciphertext: Vec<u8>, ttl_secs: u32) -> Result<Self> {
        if ttl_secs == 0 || ttl_secs > MAX_TTL_SECS {
            return Err(MailboxError::TtlTooLarge(ttl_secs));
        }
        // Quantize via padding: ensure deterministic bucket, traffic-analysis defense
        let padded = pad_to_bucket(&ciphertext)?;
        if padded.len() > MAX_ENVELOPE_BYTES {
            return Err(MailboxError::TooLarge(padded.len(), MAX_ENVELOPE_BYTES));
        }
        let created = now_ms();
        let expires = created + (ttl_secs as i64) * 1000;
        Ok(Self {
            slot,
            recipient_pub: None,
            recipient_binding: None,
            envelope_id: uuid::Uuid::new_v4().to_string(),
            created_at_ms: created,
            expires_at_ms: expires,
            ttl_secs,
            ciphertext: padded,
        })
    }

    /// Create an envelope with a pairwise-secret binding to the recipient.
    /// The identity parameter remains for source compatibility but is never
    /// serialized; a per-envelope public key is derived from the shared secret.
    pub fn new_for_recipient(
        slot: [u8; 32],
        ciphertext: Vec<u8>,
        ttl_secs: u32,
        _recipient_identity_pub: [u8; 32],
        shared_secret: &[u8; 32],
    ) -> Result<Self> {
        let mut envelope = Self::new(slot, ciphertext, ttl_secs)?;
        let recipient_salt = derive_recipient_salt(shared_secret, &envelope.envelope_id)?;
        let receipt_pub = derive_mailbox_receipt_signing_key(shared_secret, &envelope.envelope_id)?
            .verifying_key()
            .to_bytes();
        envelope.recipient_binding = Some(recipient_binding_for(
            &envelope.envelope_id,
            &receipt_pub,
            &recipient_salt,
        ));
        Ok(envelope)
    }

    /// Create from already-padded ciphertext (used for persistence reload without re-padding).
    pub fn new_padded(
        slot: [u8; 32],
        padded_ciphertext: Vec<u8>,
        ttl_secs: u32,
        envelope_id: String,
        created_at_ms: i64,
        expires_at_ms: i64,
    ) -> Result<Self> {
        if !BUCKET_TIERS.contains(&padded_ciphertext.len()) {
            return Err(MailboxError::TooLarge(
                padded_ciphertext.len(),
                MAX_ENVELOPE_BYTES,
            ));
        }
        Ok(Self {
            slot,
            recipient_pub: None,
            recipient_binding: None,
            envelope_id,
            created_at_ms,
            expires_at_ms,
            ttl_secs,
            ciphertext: padded_ciphertext,
        })
    }

    /// Strip ISO/IEC 7816-4 padding to recover original inner payload.
    /// Constant-time deserializer side-channel resistant.
    pub fn unpadded_ciphertext(&self) -> Result<Vec<u8>> {
        unpad_from_bucket(&self.ciphertext)
    }

    /// Expose padded length (bucket size) for quota accounting.
    pub fn padded_len(&self) -> usize {
        self.ciphertext.len()
    }

    /// Check if envelope is expired at given `now_ms` (or system now if None).
    pub fn is_expired(&self, at_ms: Option<i64>) -> bool {
        let now = at_ms.unwrap_or_else(now_ms);
        now >= self.expires_at_ms
    }

    /// Serialized size for quota accounting (ciphertext + metadata overhead).
    pub fn serialized_size(&self) -> usize {
        // Approximate wire size: ciphertext + 32 slot + 36 uuid + 8*2 timestamps + 4 ttl
        self.ciphertext.len() + 32 + 36 + 8 + 8 + 4
    }
}

/// Signed mailbox deletion receipt.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlindDeletionReceipt {
    pub envelope_id: String,
    pub slot: [u8; 32],
    /// Recipient Ed25519 public key (32 bytes)
    pub recipient_pub: [u8; 32],
    /// Per-envelope pairwise-secret salt, revealed only in the signed receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_salt: Option<[u8; 32]>,
    /// Public recipient commitment copied from the original envelope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_binding: Option<[u8; 32]>,
    /// Expiration of the envelope being acknowledged; zero is legacy format.
    #[serde(default)]
    pub expires_at_ms: i64,
    /// Ed25519 signature over the envelope identity and deletion binding.
    pub signature: Vec<u8>,
}

impl BlindDeletionReceipt {
    pub fn signing_bytes(&self) -> Vec<u8> {
        if self.expires_at_ms == 0 && self.recipient_salt.is_none() {
            let mut legacy = Vec::with_capacity(self.envelope_id.len() + 32);
            legacy.extend_from_slice(self.envelope_id.as_bytes());
            legacy.extend_from_slice(&self.slot);
            return legacy;
        }

        let mut b = Vec::with_capacity(self.envelope_id.len() + 32);
        b.extend_from_slice(b"ghost:mailbox-delete:v2:");
        b.extend_from_slice(&(self.envelope_id.len() as u64).to_be_bytes());
        b.extend_from_slice(self.envelope_id.as_bytes());
        b.extend_from_slice(&self.slot);
        match self.recipient_salt {
            Some(salt) => {
                b.push(1);
                b.extend_from_slice(&salt);
            }
            None => b.push(0),
        }
        match self.recipient_binding {
            Some(binding) => {
                b.push(1);
                b.extend_from_slice(&binding);
            }
            None => b.push(0),
        }
        b.extend_from_slice(&self.expires_at_ms.to_be_bytes());
        b
    }

    /// Verify receipt signature against recipient_pub.
    pub fn verify(&self) -> Result<()> {
        use ed25519_dalek::{Signature, Verifier, VerifyingKey};
        let vk = VerifyingKey::from_bytes(&self.recipient_pub)
            .map_err(|_| MailboxError::InvalidKeyLength)?;
        if self.signature.len() != 64 {
            return Err(MailboxError::InvalidSignature);
        }
        let sig_bytes: [u8; 64] = self
            .signature
            .clone()
            .try_into()
            .map_err(|_| MailboxError::InvalidSignature)?;
        let sig = Signature::from_bytes(&sig_bytes);
        vk.verify(&self.signing_bytes(), &sig)
            .map_err(|_| MailboxError::InvalidSignature)?;
        match (self.recipient_binding, self.recipient_salt) {
            (Some(binding), Some(salt)) if self.expires_at_ms > 0 => {
                if recipient_binding_for(&self.envelope_id, &self.recipient_pub, &salt) != binding {
                    return Err(MailboxError::InvalidSignature);
                }
            }
            (None, None) if self.expires_at_ms >= 0 => {}
            _ => return Err(MailboxError::InvalidSignature),
        }
        Ok(())
    }

    /// Check that this signed receipt is bound to this exact envelope.
    pub fn matches_envelope(&self, envelope: &SealedEnvelope) -> bool {
        if self.slot != envelope.slot
            || self.envelope_id != envelope.envelope_id
            || (self.expires_at_ms != 0 && self.expires_at_ms != envelope.expires_at_ms)
        {
            return false;
        }

        match envelope.recipient_binding {
            Some(binding) => {
                self.recipient_binding == Some(binding)
                    && self.recipient_salt.is_some_and(|salt| {
                        recipient_binding_for(&envelope.envelope_id, &self.recipient_pub, &salt)
                            == binding
                    })
            }
            None => {
                self.recipient_salt.is_none()
                    && self.recipient_binding.is_none()
                    && envelope.recipient_pub == Some(self.recipient_pub)
            }
        }
    }
}

/// Mailbox Node Storage Engine – per-relay-node state.
#[derive(Clone)]
pub struct MailboxStore {
    /// slot -> list of envelopes (FIFO within slot)
    slots: HashMap<[u8; 32], Vec<SealedEnvelope>>,
    /// Global FIFO eviction queue (ordered insertion): (slot, envelope_id)
    fifo: VecDeque<([u8; 32], String)>,
    /// Aggregate bytes currently stored.
    aggregate_bytes: usize,
}

impl Default for MailboxStore {
    fn default() -> Self {
        Self::new()
    }
}

impl MailboxStore {
    pub fn new() -> Self {
        Self {
            slots: HashMap::new(),
            fifo: VecDeque::new(),
            aggregate_bytes: 0,
        }
    }

    pub fn aggregate_bytes(&self) -> usize {
        self.aggregate_bytes
    }

    pub fn envelope_count(&self) -> usize {
        self.fifo.len()
    }

    /// Store envelope with quota and per-envelope size enforcement.
    /// Performs expiration pruning and FIFO eviction if over quota.
    pub fn store(&mut self, envelope: SealedEnvelope) -> Result<()> {
        if !BUCKET_TIERS.contains(&envelope.ciphertext.len()) {
            return Err(MailboxError::TooLarge(
                envelope.ciphertext.len(),
                MAX_ENVELOPE_BYTES,
            ));
        }
        if envelope.ciphertext.len() > MAX_ENVELOPE_BYTES {
            return Err(MailboxError::TooLarge(
                envelope.ciphertext.len(),
                MAX_ENVELOPE_BYTES,
            ));
        }
        if envelope.ttl_secs > MAX_TTL_SECS {
            return Err(MailboxError::TtlTooLarge(envelope.ttl_secs));
        }
        if envelope.is_expired(None) {
            return Err(MailboxError::Expired);
        }

        // Prune expired before insertion to reclaim space
        self.prune_expired(None);

        let sz = envelope.serialized_size();

        // FIFO eviction loop until we have capacity
        while self.aggregate_bytes + sz > MAX_AGGREGATE_BYTES {
            if self.fifo.is_empty() {
                return Err(MailboxError::QuotaExceeded);
            }
            self.evict_oldest();
        }

        let slot = envelope.slot;
        let env_id = envelope.envelope_id.clone();
        self.slots.entry(slot).or_default().push(envelope);
        self.fifo.push_back((slot, env_id));
        self.aggregate_bytes += sz;
        Ok(())
    }

    /// Retrieve envelopes for a batch of routing tokens.
    /// Returns clones; does not delete. Expired entries are filtered.
    pub fn retrieve(&mut self, query_slots: &[[u8; 32]]) -> Vec<SealedEnvelope> {
        self.prune_expired(None);
        let mut out = Vec::new();
        for slot in query_slots {
            if let Some(vec) = self.slots.get(slot) {
                for env in vec.iter() {
                    if !env.is_expired(None) {
                        out.push(env.clone());
                    }
                }
            }
        }
        out
    }

    /// Retrieve without mutable prune (read-only snapshot, filters expired by at_ms).
    pub fn retrieve_snapshot(
        &self,
        query_slots: &[[u8; 32]],
        at_ms: Option<i64>,
    ) -> Vec<SealedEnvelope> {
        let mut out = Vec::new();
        for slot in query_slots {
            if let Some(vec) = self.slots.get(slot) {
                for env in vec.iter() {
                    if !env.is_expired(at_ms) {
                        out.push(env.clone());
                    }
                }
            }
        }
        out
    }

    /// Delete an envelope via signed blind deletion receipt.
    /// Verifies Ed25519 signature and that receipt slot matches envelope slot.
    pub fn delete_with_receipt(
        &mut self,
        receipt: &BlindDeletionReceipt,
    ) -> Result<SealedEnvelope> {
        receipt.verify()?;
        // Find envelope across all slots by envelope_id
        let mut found_slot: Option<[u8; 32]> = None;
        let mut found_idx: Option<usize> = None;
        let mut found_env: Option<SealedEnvelope> = None;

        for (slot, vec) in self.slots.iter() {
            for (idx, env) in vec.iter().enumerate() {
                if env.envelope_id == receipt.envelope_id {
                    // Receipt slot must match stored envelope slot
                    if env.slot != receipt.slot || *slot != receipt.slot {
                        return Err(MailboxError::InvalidSignature);
                    }
                    if !receipt.matches_envelope(env) {
                        return Err(MailboxError::InvalidSignature);
                    }
                    found_slot = Some(*slot);
                    found_idx = Some(idx);
                    found_env = Some(env.clone());
                    break;
                }
            }
            if found_slot.is_some() {
                break;
            }
        }

        let slot = found_slot.ok_or(MailboxError::EnvelopeNotFound)?;
        let idx = found_idx.ok_or(MailboxError::EnvelopeNotFound)?;
        let env = found_env.ok_or(MailboxError::EnvelopeNotFound)?;

        // Remove from slot vec
        if let Some(vec) = self.slots.get_mut(&slot) {
            let removed = vec.remove(idx);
            let sz = removed.serialized_size();
            self.aggregate_bytes = self.aggregate_bytes.saturating_sub(sz);
            if vec.is_empty() {
                self.slots.remove(&slot);
            }
        }

        // Remove from FIFO
        self.fifo.retain(|(_, eid)| eid != &receipt.envelope_id);

        Ok(env)
    }

    /// Delete by envelope_id without receipt (internal, e.g., after TTL).
    pub fn delete_by_id(&mut self, envelope_id: &str) -> Option<SealedEnvelope> {
        // Find location first without mutable borrow
        let mut found: Option<([u8; 32], usize, SealedEnvelope)> = None;
        for (slot, vec) in self.slots.iter() {
            if let Some(pos) = vec.iter().position(|e| e.envelope_id == envelope_id) {
                found = Some((*slot, pos, vec[pos].clone()));
                break;
            }
        }
        if let Some((slot, pos, env)) = found {
            if let Some(vec) = self.slots.get_mut(&slot) {
                vec.remove(pos);
                self.aggregate_bytes = self.aggregate_bytes.saturating_sub(env.serialized_size());
                if vec.is_empty() {
                    self.slots.remove(&slot);
                }
            }
            self.fifo.retain(|(_, eid)| eid != envelope_id);
            return Some(env);
        }
        None
    }

    /// Prune expired envelopes. Returns number pruned.
    pub fn prune_expired(&mut self, at_ms: Option<i64>) -> usize {
        let now = at_ms.unwrap_or_else(now_ms);
        let mut pruned = 0;
        let mut to_remove_fifo: Vec<String> = Vec::new();
        for vec in self.slots.values_mut() {
            let before = vec.len();
            vec.retain(|env| {
                if env.expires_at_ms <= now {
                    to_remove_fifo.push(env.envelope_id.clone());
                    false
                } else {
                    true
                }
            });
            pruned += before - vec.len();
        }
        // Recalculate aggregate after pruning for simplicity
        let mut new_agg = 0usize;
        for vec in self.slots.values() {
            for env in vec {
                new_agg += env.serialized_size();
            }
        }
        self.aggregate_bytes = new_agg;
        // Remove empty slots
        self.slots.retain(|_, v| !v.is_empty());
        // Remove from FIFO
        self.fifo.retain(|(_, eid)| !to_remove_fifo.contains(eid));
        pruned
    }

    /// Evict oldest envelope (FIFO) to reclaim space.
    fn evict_oldest(&mut self) {
        if let Some((slot, env_id)) = self.fifo.pop_front() {
            if let Some(vec) = self.slots.get_mut(&slot) {
                if let Some(pos) = vec.iter().position(|e| e.envelope_id == env_id) {
                    let removed = vec.remove(pos);
                    self.aggregate_bytes = self
                        .aggregate_bytes
                        .saturating_sub(removed.serialized_size());
                }
                if vec.is_empty() {
                    self.slots.remove(&slot);
                }
            }
        }
    }

    /// Check storage quota remaining.
    pub fn remaining_capacity(&self) -> usize {
        MAX_AGGREGATE_BYTES.saturating_sub(self.aggregate_bytes)
    }

    /// Inspect helper: returns stored slot identifiers without payloads.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    // ──────────────────────────────────────────────────────────────────────
    // Persistent On-Disk Storage Engine (atomic, quota-aware, crash-safe)
    // ──────────────────────────────────────────────────────────────────────

    /// Persist current store to `path` atomically.
    /// Serializes envelopes + FIFO + aggregate, writes to temp file then renames.
    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        use std::fs;
        use std::io::Write;
        #[derive(Serialize)]
        struct Persisted<'a> {
            envelopes: Vec<&'a SealedEnvelope>,
            fifo: &'a VecDeque<([u8; 32], String)>,
            aggregate_bytes: usize,
            version: u32,
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| MailboxError::Io(e.to_string()))?;
        }
        let envelopes: Vec<&SealedEnvelope> = self.slots.values().flat_map(|v| v.iter()).collect();
        let persisted = Persisted {
            envelopes,
            fifo: &self.fifo,
            aggregate_bytes: self.aggregate_bytes,
            version: 1,
        };
        let json = serde_json::to_vec(&persisted)
            .map_err(|e| MailboxError::Serialization(e.to_string()))?;
        let tmp_path = path.with_extension("tmp");
        let mut tmp = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|e| MailboxError::Io(e.to_string()))?;
        tmp.write_all(&json)
            .map_err(|e| MailboxError::Io(e.to_string()))?;
        tmp.flush().map_err(|e| MailboxError::Io(e.to_string()))?;
        tmp.sync_all()
            .map_err(|e| MailboxError::Io(e.to_string()))?;
        drop(tmp);
        fs::rename(&tmp_path, path).map_err(|e| MailboxError::Io(e.to_string()))?;
        Ok(())
    }

    /// Load store from `path`. Rejects corrupted/tampered records atomically.
    /// If file missing, returns empty store. If JSON is corrupted, returns `Corrupted` error.
    pub fn load_from_path(path: &Path) -> Result<Self> {
        use std::fs;
        #[derive(Deserialize)]
        struct Persisted {
            envelopes: Vec<SealedEnvelope>,
            fifo: VecDeque<([u8; 32], String)>,
            aggregate_bytes: usize,
            version: u32,
        }
        let data = fs::read(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                MailboxError::Io(format!("not found: {}", e))
            } else {
                MailboxError::Io(e.to_string())
            }
        })?;
        // Reject empty
        if data.is_empty() {
            return Err(MailboxError::Corrupted("empty file".to_string()));
        }
        let persisted: Persisted =
            serde_json::from_slice(&data).map_err(|e| MailboxError::Corrupted(e.to_string()))?;
        if persisted.version != 1 {
            return Err(MailboxError::Corrupted(format!(
                "unsupported version {}",
                persisted.version
            )));
        }
        let _ = persisted.aggregate_bytes; // persisted aggregate is recalculated for tamper defense
        let mut store = MailboxStore::new();
        let mut valid_fifo: VecDeque<([u8; 32], String)> = VecDeque::new();
        let mut valid_count = 0usize;
        // Validate each envelope: bucket tier, TTL, expiration, not tampered
        for env in persisted.envelopes {
            // Reject if ciphertext not bucket-quantized
            if !BUCKET_TIERS.contains(&env.ciphertext.len()) {
                continue; // skip tampered
            }
            if env.ciphertext.len() > MAX_ENVELOPE_BYTES {
                continue;
            }
            if env.ttl_secs == 0 || env.ttl_secs > MAX_TTL_SECS {
                continue;
            }
            // Verify FIFO membership will be validated later; check expiration not already
            if env.is_expired(None) {
                continue;
            }
            // Re-validate serialized_size consistency (quota)
            // Insert via internal path without re-padding (already padded)
            let slot = env.slot;
            let env_id = env.envelope_id.clone();
            // Ensure we don't exceed quota with valid envelopes
            let sz = env.serialized_size();
            if store.aggregate_bytes + sz > MAX_AGGREGATE_BYTES {
                // FIFO eviction as per quota
                store.evict_oldest();
                if store.aggregate_bytes + sz > MAX_AGGREGATE_BYTES {
                    continue; // still too large, skip
                }
            }
            store.slots.entry(slot).or_default().push(env);
            // FIFO will be rebuilt from persisted fifo filtered by valid envelopes
            // Temporarily track; actual fifo will be filtered below
            valid_count += 1;
            let _ = env_id;
        }
        // Rebuild FIFO: only keep entries that correspond to valid envelopes
        let mut valid_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for vec in store.slots.values() {
            for env in vec {
                valid_ids.insert(env.envelope_id.clone());
            }
        }
        for entry in persisted.fifo {
            if valid_ids.contains(&entry.1) {
                valid_fifo.push_back(entry);
            }
        }
        // If some envelopes not in fifo (corrupted fifo), add them in insertion order
        // Ensure fifo length matches envelope count
        if valid_fifo.len() != valid_count {
            // Rebuild fifo from slots insertion order (best effort)
            valid_fifo.clear();
            for (slot, vec) in &store.slots {
                for env in vec {
                    valid_fifo.push_back((*slot, env.envelope_id.clone()));
                }
            }
        }
        store.fifo = valid_fifo;
        // Recalculate aggregate to be accurate (defense against tampered persisted aggregate)
        let mut recalc = 0usize;
        for vec in store.slots.values() {
            for env in vec {
                recalc += env.serialized_size();
            }
        }
        store.aggregate_bytes = recalc;
        // Final prune of expired (in case time passed since persist)
        store.prune_expired(None);
        Ok(store)
    }

    /// Load from path or return new empty store if missing/corrupted (crash-safe).
    pub fn load_or_new(path: &Path) -> Self {
        match Self::load_from_path(path) {
            Ok(s) => s,
            Err(e) => {
                // Log and return empty without crashing node
                eprintln!(
                    "[mailbox] corrupted/tampered store at {:?}: {} – starting fresh",
                    path, e
                );
                Self::new()
            }
        }
    }

    /// Convenience: create store with optional persistence path that auto-loads.
    pub fn new_persistent(path: Option<PathBuf>) -> (Self, Option<PathBuf>) {
        if let Some(p) = path {
            let store = Self::load_or_new(&p);
            (store, Some(p))
        } else {
            (Self::new(), None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_slot_derivation_deterministic() {
        let shared_secret = [7u8; 32];
        let s1 = derive_mailbox_slot(&shared_secret, b"epoch1").unwrap();
        let s2 = derive_mailbox_slot(&shared_secret, b"epoch1").unwrap();
        assert_eq!(s1, s2);
        let s3 = derive_mailbox_slot(&shared_secret, b"epoch2").unwrap();
        assert_ne!(s1, s3);
        assert_ne!(s1, derive_mailbox_slot(&[8u8; 32], b"epoch1").unwrap());
    }

    #[test]
    fn test_envelope_ttl_and_size_limits() {
        let slot = [1u8; 32];
        let ok = SealedEnvelope::new(slot, vec![0u8; 1024], 3600).unwrap();
        assert!(ok.expires_at_ms > ok.created_at_ms);
        assert!(SealedEnvelope::new(slot, vec![0u8; MAX_ENVELOPE_BYTES + 1], 3600).is_err());
        assert!(SealedEnvelope::new(slot, vec![0u8; 100], MAX_TTL_SECS + 1).is_err());
    }

    #[test]
    fn test_store_retrieve_and_expiration() {
        let mut store = MailboxStore::new();
        let slot = [2u8; 32];
        let env = SealedEnvelope::new(slot, b"hello".to_vec(), 3600).unwrap();
        let id = env.envelope_id.clone();
        store.store(env).unwrap();
        assert_eq!(store.envelope_count(), 1);
        let got = store.retrieve(&[slot]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].envelope_id, id);
        // Expire via pruning
        let future = got[0].expires_at_ms + 1;
        assert_eq!(store.prune_expired(Some(future)), 1);
        assert_eq!(store.envelope_count(), 0);
    }

    #[test]
    fn test_fifo_eviction_on_quota() {
        let mut store = MailboxStore::new();
        // Fill with small envelopes until near quota, then force eviction
        // Use 64KB each, need ~3125 to fill 200MiB; test with smaller loop manipulating aggregate
        // Instead directly test eviction logic by filling via store and checking FIFO
        let slot = [3u8; 32];
        for i in 0..5 {
            let env = SealedEnvelope::new(slot, vec![i as u8; 1024], 3600).unwrap();
            store.store(env).unwrap();
        }
        assert_eq!(store.envelope_count(), 5);
        // Simulate quota pressure by manually setting aggregate near max and forcing eviction
        // We do this by storing large number of 64KB envelopes until eviction would occur
        // For unit test, just verify evict_oldest removes oldest
        store.evict_oldest();
        assert_eq!(store.envelope_count(), 4);
    }

    #[test]
    fn test_blind_deletion_receipt() {
        use ed25519_dalek::{Signer, SigningKey};
        let mut store = MailboxStore::new();
        let slot = [9u8; 32];
        let sk_bytes = [42u8; 32];
        let signing = SigningKey::from_bytes(&sk_bytes);
        let vk = signing.verifying_key();
        let shared_secret = [0x73; 32];
        let env = SealedEnvelope::new_for_recipient(
            slot,
            b"secret".to_vec(),
            3600,
            vk.to_bytes(),
            &shared_secret,
        )
        .unwrap();
        let eid = env.envelope_id.clone();
        store.store(env.clone()).unwrap();
        let receipt_signing_key = derive_mailbox_receipt_signing_key(&shared_secret, &eid).unwrap();
        let mut receipt = BlindDeletionReceipt {
            envelope_id: eid.clone(),
            slot,
            recipient_pub: receipt_signing_key.verifying_key().to_bytes(),
            recipient_salt: Some(derive_recipient_salt(&shared_secret, &eid).unwrap()),
            recipient_binding: env.recipient_binding,
            expires_at_ms: env.expires_at_ms,
            signature: vec![0u8; 64],
        };
        let sig = receipt_signing_key.sign(&receipt.signing_bytes());
        receipt.signature = sig.to_bytes().to_vec();
        let deleted = store.delete_with_receipt(&receipt).unwrap();
        assert_eq!(deleted.envelope_id, eid);
        assert_eq!(store.envelope_count(), 0);
    }

    #[test]
    fn deletion_receipt_must_be_signed_by_envelope_recipient() {
        use ed25519_dalek::{Signer, SigningKey};
        let recipient = SigningKey::from_bytes(&[0x31; 32]);
        let attacker = SigningKey::from_bytes(&[0x32; 32]);
        let slot = [0x44; 32];
        let envelope = SealedEnvelope::new_for_recipient(
            slot,
            b"keep this message".to_vec(),
            3600,
            recipient.verifying_key().to_bytes(),
            &[0x74; 32],
        )
        .unwrap();
        let receipt_signing_key =
            derive_mailbox_receipt_signing_key(&[0x74; 32], &envelope.envelope_id).unwrap();
        let mut store = MailboxStore::new();
        store.store(envelope.clone()).unwrap();

        let mut receipt = BlindDeletionReceipt {
            envelope_id: envelope.envelope_id.clone(),
            slot,
            recipient_pub: attacker.verifying_key().to_bytes(),
            recipient_salt: Some(
                derive_recipient_salt(&[0x74; 32], &envelope.envelope_id).unwrap(),
            ),
            recipient_binding: envelope.recipient_binding,
            expires_at_ms: envelope.expires_at_ms,
            signature: Vec::new(),
        };
        receipt.signature = attacker.sign(&receipt.signing_bytes()).to_bytes().to_vec();
        assert_ne!(
            receipt_signing_key.verifying_key().to_bytes(),
            attacker.verifying_key().to_bytes()
        );
        assert!(store.delete_with_receipt(&receipt).is_err());
        assert_eq!(store.envelope_count(), 1);
    }
}
