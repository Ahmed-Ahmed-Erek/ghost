//! Phase 2B blocking tests (a)-(f) from `docs/PHASE_2B_SCOPE.md`.
//!
//! Transport note for (a): the publisher encodes, the receiver decodes, then
//! the handler stores — the exact gossip payload bytes cross the boundary. No
//! socket is involved on purpose: gossipsub mesh formation is timing-sensitive
//! (a flake risk this repo has already paid for), delivery itself is libp2p's
//! tested responsibility, and everything Ghost owns (encode, decode, anchor
//! check, signature verify, store) runs here deterministically.

use std::collections::HashMap;

use ed25519_dalek::SigningKey;
use sha2::{Digest, Sha256};

use p2p_network::events::NetworkEvent;
use p2p_network::kt_anchors::Anchor;
use p2p_network::kt_gossip::{handle_sth_event, KtGossipError, KtStore};
use p2p_network::protocol::{decode_kt_envelope, encode_kt_envelope, KtSthEnvelope, StoredSth};

struct MemKtStore {
    heads: HashMap<(Vec<u8>, u64), StoredSth>,
    quarantine: HashMap<Vec<u8>, String>,
    seen: HashMap<Vec<u8>, u64>,
}

impl MemKtStore {
    fn new() -> Self {
        Self {
            heads: HashMap::new(),
            quarantine: HashMap::new(),
            seen: HashMap::new(),
        }
    }

    fn row_count(&self) -> usize {
        self.heads.len()
    }
}

impl KtStore for MemKtStore {
    fn max_tree_size(&self, mirror_id: &[u8]) -> Result<Option<u64>, KtGossipError> {
        Ok(self
            .heads
            .keys()
            .filter(|(id, _)| id.as_slice() == mirror_id)
            .map(|(_, size)| *size)
            .max())
    }

    fn load_sth(
        &self,
        mirror_id: &[u8],
        tree_size: u64,
    ) -> Result<Option<StoredSth>, KtGossipError> {
        Ok(self.heads.get(&(mirror_id.to_vec(), tree_size)).cloned())
    }

    fn store_sth(&mut self, mirror_id: &[u8], sth: &StoredSth) -> Result<(), KtGossipError> {
        self.heads
            .insert((mirror_id.to_vec(), sth.tree_size), sth.clone());
        Ok(())
    }

    fn quarantine_mirror(&mut self, mirror_id: &[u8], reason: &str) -> Result<(), KtGossipError> {
        self.quarantine
            .insert(mirror_id.to_vec(), reason.to_string());
        Ok(())
    }

    fn is_quarantined(&self, mirror_id: &[u8]) -> Result<bool, KtGossipError> {
        Ok(self.quarantine.contains_key(mirror_id))
    }

    fn last_seen_ms(&self, mirror_id: &[u8]) -> Result<Option<u64>, KtGossipError> {
        Ok(self.seen.get(mirror_id).copied())
    }

    fn record_seen(&mut self, mirror_id: &[u8], now_ms: u64) -> Result<(), KtGossipError> {
        self.seen.insert(mirror_id.to_vec(), now_ms);
        Ok(())
    }
}

struct TestMirror {
    anchor: Anchor,
    signing: SigningKey,
}

fn test_mirrors() -> Vec<TestMirror> {
    let defs: [(&'static [u8], u8); 3] = [(b"test-eu", 11), (b"test-us", 22), (b"test-ap", 33)];
    defs.into_iter()
        .map(|(id, seed)| {
            let signing = SigningKey::from_bytes(&[seed; 32]);
            let anchor = Anchor {
                id,
                pubkey: signing.verifying_key().to_bytes(),
            };
            TestMirror { anchor, signing }
        })
        .collect()
}

fn det_root(mirror_id: &[u8], size: u64) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(mirror_id);
    hasher.update(size.to_be_bytes());
    hasher.finalize().into()
}

fn make_envelope(mirror: &TestMirror, size: u64, root: [u8; 32], ts: u64) -> KtSthEnvelope {
    let sth = core_crypto::kt::sth::sign_sth(&mirror.signing, size, &root, ts);
    KtSthEnvelope {
        mirror_id: mirror.anchor.id.to_vec(),
        sth: StoredSth::from_core(&sth),
    }
}

/// Full gossip path: encode (publish) → bytes → decode (receive) → handle.
/// `now_ms` advances past the rate-limit window on every call.
async fn submit(
    store: &mut MemKtStore,
    anchors: &[Anchor],
    envelope: &KtSthEnvelope,
    now_ms: &mut u64,
) -> Result<Option<NetworkEvent>, KtGossipError> {
    let bytes = encode_kt_envelope(envelope).expect("encode");
    let received = decode_kt_envelope(&bytes).expect("decode");
    *now_ms += 61_000;
    handle_sth_event(received, anchors, store, *now_ms).await
}

fn anchors_of(mirrors: &[TestMirror]) -> Vec<Anchor> {
    mirrors.iter().map(|mirror| mirror.anchor).collect()
}

#[tokio::test]
async fn two_nodes_publish_and_store() {
    let mirrors = test_mirrors();
    let anchors = anchors_of(&mirrors);
    let publisher = &mirrors[0];
    let mut store_b = MemKtStore::new();
    let now = 1_000_000_000u64;

    // Node A publishes: the gossip payload bytes.
    let envelope = make_envelope(publisher, 1, det_root(publisher.anchor.id, 1), now);
    let bytes = encode_kt_envelope(&envelope).unwrap();
    // Node B receives: decode, handle, store.
    let received = decode_kt_envelope(&bytes).unwrap();
    let event = handle_sth_event(received, &anchors, &mut store_b, now)
        .await
        .unwrap();
    assert!(event.is_none());
    assert_eq!(store_b.max_tree_size(publisher.anchor.id).unwrap(), Some(1));
    let stored = store_b.load_sth(publisher.anchor.id, 1).unwrap().unwrap();
    assert_eq!(stored, envelope.sth);
}

#[tokio::test]
async fn divergent_sth_quarantines_mirror() {
    let mirrors = test_mirrors();
    let anchors = anchors_of(&mirrors);
    let mirror = &mirrors[1];
    let mut store = MemKtStore::new();
    let mut now = 1_000_000_000u64;

    let first = make_envelope(mirror, 100, det_root(mirror.anchor.id, 100), now);
    assert!(submit(&mut store, &anchors, &first, &mut now)
        .await
        .unwrap()
        .is_none());
    let mut bad_root = det_root(mirror.anchor.id, 100);
    bad_root[0] ^= 0xff;
    let second = make_envelope(mirror, 100, bad_root, now);
    let event = submit(&mut store, &anchors, &second, &mut now)
        .await
        .unwrap();
    match event {
        Some(NetworkEvent::KtMirrorDiverged {
            mirror_id,
            expected_size: 100,
            received_size: 100,
        }) => assert_eq!(mirror_id, mirror.anchor.id),
        _ => panic!("expected divergence event"),
    }
    assert!(store.is_quarantined(mirror.anchor.id).unwrap());
    // Quarantined mirrors are ignored, not re-processed.
    let third = make_envelope(mirror, 101, det_root(mirror.anchor.id, 101), now);
    assert!(submit(&mut store, &anchors, &third, &mut now)
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.max_tree_size(mirror.anchor.id).unwrap(), Some(100));
}

#[tokio::test]
async fn unanchored_mirror_rejected() {
    let mirrors = test_mirrors();
    let anchors = anchors_of(&mirrors);
    let mut store = MemKtStore::new();
    let mut now = 1_000_000_000u64;

    let rogue_signing = SigningKey::from_bytes(&[0x99; 32]);
    let sth = core_crypto::kt::sth::sign_sth(&rogue_signing, 1, &[0x77; 32], now);
    let envelope = KtSthEnvelope {
        mirror_id: b"rogue".to_vec(),
        sth: StoredSth::from_core(&sth),
    };
    let result = submit(&mut store, &anchors, &envelope, &mut now).await;
    assert!(matches!(result, Err(KtGossipError::Rejected(_))));
    assert_eq!(store.max_tree_size(b"rogue").unwrap(), None);
}

#[tokio::test]
async fn regression_rejected_and_quarantined() {
    let mirrors = test_mirrors();
    let anchors = anchors_of(&mirrors);
    let mirror = &mirrors[2];
    let mut store = MemKtStore::new();
    let mut now = 1_000_000_000u64;

    let first = make_envelope(mirror, 100, det_root(mirror.anchor.id, 100), now);
    assert!(submit(&mut store, &anchors, &first, &mut now)
        .await
        .unwrap()
        .is_none());
    let second = make_envelope(mirror, 50, det_root(mirror.anchor.id, 50), now);
    let event = submit(&mut store, &anchors, &second, &mut now)
        .await
        .unwrap();
    match event {
        Some(NetworkEvent::KtMirrorDiverged {
            mirror_id,
            expected_size: 100,
            received_size: 50,
        }) => assert_eq!(mirror_id, mirror.anchor.id),
        _ => panic!("expected regression event"),
    }
    assert!(store.is_quarantined(mirror.anchor.id).unwrap());
}

#[test]
fn malformed_bincode_rejected_without_panic() {
    let mirrors = test_mirrors();
    let envelope = make_envelope(&mirrors[0], 1, det_root(b"test-eu", 1), 1_000_000_000);
    let bytes = encode_kt_envelope(&envelope).unwrap();

    assert!(decode_kt_envelope(&[]).is_err());
    assert!(decode_kt_envelope(&bytes[..bytes.len() - 1]).is_err());
    let mut trailing = bytes.clone();
    trailing.extend_from_slice(&[0x00; 4]);
    assert!(decode_kt_envelope(&trailing).is_err());
    assert!(decode_kt_envelope(&vec![0u8; 256 * 1024 + 1]).is_err());

    let mut long_id = envelope.clone();
    long_id.mirror_id = vec![0x41; 65];
    assert!(encode_kt_envelope(&long_id).is_err());

    let mut short_sig = envelope;
    short_sig.sth.signature = vec![0x00; 63];
    // The public encoder must reject malformed signatures. Serialize directly
    // only to exercise the receive-side decoder against hostile wire bytes.
    assert!(encode_kt_envelope(&short_sig).is_err());
    let wire = bincode::serde::encode_to_vec(&short_sig, bincode::config::standard()).unwrap();
    assert!(decode_kt_envelope(&wire).is_err());
}

#[tokio::test]
async fn hundred_sths_dedup_by_mirror_and_size() {
    let mirrors = test_mirrors();
    let anchors = anchors_of(&mirrors);
    let mut store = MemKtStore::new();
    let mut now = 1_000_000_000u64;
    let mut submitted = 0u32;

    for mirror in &mirrors {
        for size in 1..=30u64 {
            let envelope = make_envelope(mirror, size, det_root(mirror.anchor.id, size), now);
            assert!(submit(&mut store, &anchors, &envelope, &mut now)
                .await
                .unwrap()
                .is_none());
            submitted += 1;
        }
    }
    // 10 replays of the current head: same (mirror, size, root) must be
    // ignored, not duplicated. (Resubmitting an OLDER size would be a genuine
    // regression signal and must quarantine — covered by the test above.)
    for _ in 0..10u32 {
        let envelope = make_envelope(&mirrors[0], 30, det_root(b"test-eu", 30), now);
        assert!(submit(&mut store, &anchors, &envelope, &mut now)
            .await
            .unwrap()
            .is_none());
        submitted += 1;
    }
    assert_eq!(submitted, 100);
    assert_eq!(store.row_count(), 90);
    for mirror in &mirrors {
        assert_eq!(store.max_tree_size(mirror.anchor.id).unwrap(), Some(30));
    }
}
