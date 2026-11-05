//! KT STH gossip handler: anchor-first, rate-limited, fail-closed.
//!
//! The handler never touches storage directly. Persistence goes through
//! [`KtStore`], which the application implements over its single SQLCipher
//! connection — `p2p_network` cannot name the app crate's `db` module
//! (dependency direction forbids it), so the trait is the seam. No locks are
//! held here and no lock crosses an `.await`; the caller owns synchronization.

use ed25519_dalek::VerifyingKey;
use thiserror::Error;

use crate::events::NetworkEvent;
use crate::kt_anchors::{lookup_anchor, Anchor};
use crate::protocol::{KtSthEnvelope, StoredSth, MAX_MIRROR_ID_BYTES};

/// Gossipsub topic carrying mirror STHs (scope §1).
pub const KT_GOSSIP_TOPIC: &str = "ghost-kt-sth-v1";
/// Receive-side rate limit: one STH per mirror per window (scope §3).
pub const STH_RATE_LIMIT_MS: u64 = 60_000;

/// Errors from STH gossip handling.
#[derive(Debug, Error)]
pub enum KtGossipError {
    /// The envelope failed validation; it is dropped.
    #[error("KT gossip rejected: {0}")]
    Rejected(String),
    /// The store call failed; the envelope is dropped.
    #[error("KT gossip storage failed: {0}")]
    Store(String),
}

/// Persistent state backing STH gossip (scope §4).
///
/// The application implements this over its SQLCipher tables
/// (`kt_tree_heads`, `kt_quarantine`); tests use an in-memory fake. All
/// methods are synchronous: the application runs them in short critical
/// sections, never across `.await`.
pub trait KtStore {
    /// Largest stored `tree_size` for `mirror_id`, if any.
    fn max_tree_size(&self, mirror_id: &[u8]) -> Result<Option<u64>, KtGossipError>;
    /// Exact STH stored at `(mirror_id, tree_size)`, if any.
    fn load_sth(
        &self,
        mirror_id: &[u8],
        tree_size: u64,
    ) -> Result<Option<StoredSth>, KtGossipError>;
    /// Persist an STH at `(mirror_id, tree_size)`.
    fn store_sth(&mut self, mirror_id: &[u8], sth: &StoredSth) -> Result<(), KtGossipError>;
    /// Record a mirror quarantine with a reason.
    fn quarantine_mirror(&mut self, mirror_id: &[u8], reason: &str) -> Result<(), KtGossipError>;
    /// Whether the mirror is currently quarantined.
    fn is_quarantined(&self, mirror_id: &[u8]) -> Result<bool, KtGossipError>;
    /// Last accepted-STH timestamp per mirror, for the receive rate limit.
    fn last_seen_ms(&self, mirror_id: &[u8]) -> Result<Option<u64>, KtGossipError>;
    /// Record an accepted STH's timestamp.
    fn record_seen(&mut self, mirror_id: &[u8], now_ms: u64) -> Result<(), KtGossipError>;
}

/// Handle one gossip envelope. Returns `Some(event)` only on divergence.
///
/// Order, each step fail-closed: (a) structural checks, (b) anchor lookup
/// before any cryptography so unknown mirrors cost ~0, (c) quarantine + rate
/// limit gates, (d) STH signature against the anchor key, (e) head comparison,
/// (f) quarantine on regression/conflict with [`NetworkEvent::KtMirrorDiverged`],
/// (g) upsert. Same `(mirror, size, root)` replays are ignored, never errors.
pub async fn handle_sth_event(
    envelope: KtSthEnvelope,
    anchors: &[Anchor],
    store: &mut impl KtStore,
    now_ms: u64,
) -> Result<Option<NetworkEvent>, KtGossipError> {
    if envelope.mirror_id.is_empty() || envelope.mirror_id.len() > MAX_MIRROR_ID_BYTES {
        return Err(KtGossipError::Rejected("mirror id length".to_string()));
    }
    let anchor_pub = lookup_anchor(anchors, &envelope.mirror_id)
        .ok_or_else(|| KtGossipError::Rejected("unanchored mirror".to_string()))?;
    if store.is_quarantined(&envelope.mirror_id)? {
        return Ok(None);
    }
    // The window extends only on accept (below), so flooding cannot suppress a
    // legitimate later STH; it only costs the sender bandwidth.
    if let Some(last) = store.last_seen_ms(&envelope.mirror_id)? {
        if now_ms.saturating_sub(last) < STH_RATE_LIMIT_MS {
            return Ok(None);
        }
    }
    let core_sth = envelope.sth.to_core().map_err(KtGossipError::Rejected)?;
    let anchor_key = VerifyingKey::from_bytes(anchor_pub)
        .map_err(|_| KtGossipError::Rejected("bad anchor key".to_string()))?;
    core_crypto::kt::sth::verify_sth(&core_sth, &anchor_key)
        .map_err(|_| KtGossipError::Rejected("bad STH signature".to_string()))?;
    if let Some(stored_max) = store.max_tree_size(&envelope.mirror_id)? {
        if core_sth.tree_size < stored_max {
            return quarantine(
                store,
                &envelope.mirror_id,
                "tree size regression",
                stored_max,
                core_sth.tree_size,
            );
        }
        if core_sth.tree_size == stored_max {
            match store.load_sth(&envelope.mirror_id, stored_max)? {
                // Same root: replay of a known head, ignore. Timestamps may
                // differ on re-sign; the tree state is identical, so there is
                // nothing to distrust.
                Some(existing) if existing.root == envelope.sth.root => return Ok(None),
                _ => {
                    return quarantine(
                        store,
                        &envelope.mirror_id,
                        "conflicting STH",
                        stored_max,
                        core_sth.tree_size,
                    );
                }
            }
        }
    }
    store.store_sth(&envelope.mirror_id, &envelope.sth)?;
    store.record_seen(&envelope.mirror_id, now_ms)?;
    Ok(None)
}

fn quarantine(
    store: &mut impl KtStore,
    mirror_id: &[u8],
    reason: &str,
    expected_size: u64,
    received_size: u64,
) -> Result<Option<NetworkEvent>, KtGossipError> {
    store.quarantine_mirror(mirror_id, reason)?;
    Ok(Some(NetworkEvent::KtMirrorDiverged {
        mirror_id: mirror_id.to_vec(),
        expected_size,
        received_size,
    }))
}
