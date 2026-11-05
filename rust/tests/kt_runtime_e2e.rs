//! Phase 2C runtime wiring: KtStore over SQLCipher + real 2-node KT gossip.
//!
//! (a)-(d) exercise the runtime store against a temp database. (e) runs two
//! real GhostNodes on loopback: node A publishes an STH envelope, node B's
//! swarm arm verifies it through the shared KtStore, and the test asserts the
//! stored row plus the KtMirrorUpdated event. B's loop uses per-node test
//! anchors (`new_with_kt_anchors`), so production ANCHORS are untouched.

use std::sync::Once;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use libp2p::identity::Keypair;
use tokio::time::timeout;

use ghost_sovereign_core::api::get_kt_mirror_status;
use ghost_sovereign_core::db;
use ghost_sovereign_core::kt_store::KtStore;
use ghost_sovereign_core::network::GhostNode;
use p2p_network::events::NetworkEvent;
use p2p_network::kt_anchors::Anchor;
use p2p_network::kt_gossip::KT_GOSSIP_TOPIC;
use p2p_network::protocol::{encode_kt_envelope, KtSthEnvelope, StoredSth};

fn init_db() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let dir = std::env::temp_dir().join(format!("ghost_kt_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        db::db_init_with_key(
            dir.join("kt_store.db").to_string_lossy().to_string(),
            &[0x42; 32],
        )
        .expect("db init");
    });
}

fn test_signing(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn det_root(mirror_id: &[u8], size: u64) -> [u8; 32] {
    let mut root = [0u8; 32];
    for (i, byte) in root.iter_mut().enumerate() {
        *byte = mirror_id[i % mirror_id.len()] ^ size.to_be_bytes()[i % 8];
    }
    root
}

fn make_envelope(mirror_id: &[u8], signing: &SigningKey, size: u64) -> (KtSthEnvelope, [u8; 32]) {
    let root = det_root(mirror_id, size);
    let sth = core_crypto::kt::sth::sign_sth(signing, size, &root, 1_700_000_000_000 + size);
    let wire = KtSthEnvelope {
        mirror_id: mirror_id.to_vec(),
        sth: StoredSth::from_core(&sth),
    };
    (wire, root)
}

#[tokio::test]
async fn kt_store_upserts_three_heads_same_mirror() {
    init_db();
    let store = KtStore::new().unwrap();
    let mirror = b"kt-a";
    let signing = test_signing(0xA0);
    for size in 1..=3u64 {
        let (envelope, _) = make_envelope(mirror, &signing, size);
        store.upsert_sth(&envelope).unwrap();
    }
    assert_eq!(store.stored_tree_size(mirror).unwrap(), Some(3));
}

#[tokio::test]
async fn kt_store_rejects_duplicate_insert() {
    init_db();
    let store = KtStore::new().unwrap();
    let mirror = b"kt-b";
    let (envelope, _) = make_envelope(mirror, &test_signing(0xB0), 5);
    store.upsert_sth(&envelope).unwrap();
    assert!(store.upsert_sth(&envelope).is_err());
    assert_eq!(store.stored_tree_size(mirror).unwrap(), Some(5));
}

#[tokio::test]
async fn kt_store_records_quarantine() {
    init_db();
    let store = KtStore::new().unwrap();
    let mirror = b"kt-c";
    assert!(!store.is_quarantined(mirror).unwrap());
    store
        .quarantine(mirror, 100, 50, 1_700_000_000_000)
        .unwrap();
    assert!(store.is_quarantined(mirror).unwrap());
}

#[tokio::test]
async fn kt_mirror_status_lists_three_mirrors() {
    init_db();
    let store = KtStore::new().unwrap();
    let mirrors: [(&[u8], u8, u64); 3] = [
        (b"kt-d-1", 0xD1, 5),
        (b"kt-d-2", 0xD2, 6),
        (b"kt-d-3", 0xD3, 7),
    ];
    for (mirror, seed, size) in mirrors {
        let (envelope, _) = make_envelope(mirror, &test_signing(seed), size);
        store.upsert_sth(&envelope).unwrap();
    }
    let status = get_kt_mirror_status().await.unwrap();
    let ours: Vec<_> = status
        .iter()
        .filter(|(id, _, _)| id.starts_with(b"kt-d-"))
        .collect();
    assert_eq!(ours.len(), 3);
    for (mirror, _, size) in mirrors {
        assert!(
            ours.iter()
                .any(|(id, s, q)| id.as_slice() == mirror && *s == size && !*q),
            "missing status for {mirror:?}"
        );
    }
}

#[tokio::test]
async fn two_ghost_nodes_gossip_sth_end_to_end() {
    init_db();
    const MIRROR: &[u8] = b"test-e2e-loop";
    let signing = test_signing(0xE2);
    let anchor = Anchor {
        id: MIRROR,
        pubkey: signing.verifying_key().to_bytes(),
    };
    let anchors = vec![anchor];

    let (node_a, _) =
        GhostNode::new_with_kt_anchors(Keypair::generate_ed25519(), false, anchors.clone())
            .await
            .unwrap();
    let (node_b, _) = GhostNode::new_with_kt_anchors(Keypair::generate_ed25519(), false, anchors)
        .await
        .unwrap();
    let mut kt_rx_b = node_b.take_kt_event_rx().unwrap();

    node_a
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .unwrap();
    let addr_b = node_b
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .unwrap();
    assert!(node_a
        .subscribed_topics()
        .await
        .contains(&KT_GOSSIP_TOPIC.to_string()));
    node_a.dial(node_b.local_peer_id(), addr_b).await.unwrap();

    timeout(Duration::from_secs(15), async {
        loop {
            if !node_a.connected_peers().await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("nodes did not connect");

    let (envelope, expected_root) = make_envelope(MIRROR, &signing, 5);
    let bytes = encode_kt_envelope(&envelope).unwrap();
    timeout(Duration::from_secs(30), async {
        loop {
            let _ = node_a
                .publish(KT_GOSSIP_TOPIC.to_string(), bytes.clone())
                .await;
            let store = KtStore::new().unwrap();
            if store.stored_tree_size(MIRROR).unwrap() == Some(5) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("KT gossip was not stored");

    let store = KtStore::new().unwrap();
    let loaded = p2p_network::kt_gossip::KtStore::load_sth(&store, MIRROR, 5)
        .unwrap()
        .expect("stored STH");
    assert_eq!(loaded.root, expected_root);

    let mut updated = 0u32;
    while let Ok(Some(event)) = timeout(Duration::from_secs(5), kt_rx_b.recv()).await {
        match event {
            NetworkEvent::KtMirrorUpdated {
                mirror_id,
                tree_size,
            } => {
                assert_eq!(mirror_id, MIRROR);
                assert_eq!(tree_size, 5);
                updated += 1;
            }
            other => panic!("unexpected KT event: {other:?}"),
        }
        if updated >= 1 {
            break;
        }
    }
    assert_eq!(updated, 1, "exactly one head-update expected");
}
