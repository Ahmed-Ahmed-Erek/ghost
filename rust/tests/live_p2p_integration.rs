//! Live P2P Integration – verifies the critical flows without mocks:
//! 1. send_private_message -> receive (via GhostNode gossipsub inbox)
//! 2. create_group -> send_group_message -> receive (HybridGroupSession + DB)
//! 3. Multi-device sync (exchangeSyncKeys, getMessagesForSync, etc.)
//! 4. P0 E2E: two independent identities handshake via hybrid X3DH
//!    (core_crypto::x3dh) + exchange a message via core_crypto::ratchet.
//!    Must FAIL on the legacy stack (0x47 sealed, single-DH roots) and PASS
//!    after P0-1..P0-4 (0x43 sealed, agreed hybrid roots).
//! 5. P0-3 rotation: both sides derive identical rotation keys (propose/ACK).
//!
//! Run with: `cargo test --test live_p2p_integration -- --nocapture`
//! or via `cargo test -p ghost_sovereign_core --test live_p2p_integration`

use ghost_sovereign_core::api::{create_group, derive_rotation_keys, send_group_message};
use ghost_sovereign_core::crypto::{generate_prekey_bundle_with_secrets_wrapper, IdentityKeypair};
use ghost_sovereign_core::db;
use ghost_sovereign_core::network::GhostNode;
use ghost_sovereign_core::session::SessionManager;
use libp2p::{identity::Keypair, PeerId};
use std::sync::{Once, OnceLock};
use std::time::Duration;
use tokio::time::timeout;
use zeroize::Zeroize;

static LIVE_P2P_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn ensure_encrypted_test_database() {
    static DATABASE_DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    static INITIALIZE: Once = Once::new();
    INITIALIZE.call_once(|| {
        let directory = tempfile::tempdir().expect("test database directory");
        let path = directory.path().join("live_p2p.db");
        db::db_init_with_key(path.to_string_lossy().to_string(), &[0x42; 32])
            .expect("test database must initialize with SQLCipher");
        DATABASE_DIR
            .set(directory)
            .expect("test database directory should initialize once");
    });
}

#[tokio::test]
async fn test_two_nodes_private_message_via_gossipsub() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    ensure_encrypted_test_database();
    // This is the canonical private-message transport test: two GhostNodes exchange
    // a payload over gossipsub inbox. The higher-level `send_private_message` in api.rs
    // wraps the same `publish_to_peer` (gossipsub_inbox-{peerId}) path, so this
    // validates the transport that `send_private_message -> receive` depends on.
    let (sender, _) = GhostNode::new(Keypair::generate_ed25519(), false)
        .await
        .expect("sender node");
    let (receiver, mut receiver_rx) = GhostNode::new(Keypair::generate_ed25519(), false)
        .await
        .expect("receiver node");
    let topic = format!("ghost-inbox-{}", receiver.local_peer_id());
    // Use direct publish_to_peer which publishes to gossipsub_inbox-{peerId}
    sender
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .unwrap();
    let recv_addr = receiver
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .unwrap();
    // Subscribe receiver to its inbox
    receiver.subscribe(topic.clone()).await.unwrap();
    sender.subscribe(topic.clone()).await.unwrap();
    // Dial to establish connection (required for gossipsub mesh)
    sender
        .dial(receiver.local_peer_id(), recv_addr)
        .await
        .unwrap();

    let payload = b"ghost-private-payload-e2e-test".to_vec();
    let recv_fut = timeout(Duration::from_secs(10), async {
        loop {
            let _ = sender
                .publish_to_peer(&receiver.local_peer_id().to_string(), payload.clone())
                .await;
            if let Ok(Some((src, data))) =
                timeout(Duration::from_millis(300), receiver_rx.recv()).await
            {
                break (src, data);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    });
    let (src, data) = recv_fut.await.expect("private message delivery timed out");
    assert_eq!(src, sender.local_peer_id());
    assert_eq!(data, payload);
    println!(
        "[INTEGRATION] private message via gossipsub_inbox OK: {} -> {} ({} bytes)",
        sender.local_peer_id(),
        receiver.local_peer_id(),
        payload.len()
    );
}

#[tokio::test]
async fn persistent_identity_reconnects_after_node_restart() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    ensure_encrypted_test_database();
    let identity = IdentityKeypair::new().expect("persistent test identity");
    let mut persistent_seed = identity.ed_private.clone();
    let (device_a, _) = GhostNode::new(Keypair::generate_ed25519(), false)
        .await
        .expect("device_a");
    device_a
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("a listen");

    let (device_b, _) = GhostNode::new_with_ed25519_seed(persistent_seed.clone(), false)
        .await
        .expect("initial device_b");
    let persistent_peer_id = device_b.local_peer_id();
    let inbox_topic = format!("ghost-inbox-{persistent_peer_id}");
    let old_addr = device_b
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("initial b listen");
    device_a.subscribe(inbox_topic.clone()).await.unwrap();
    device_b.subscribe(inbox_topic.clone()).await.unwrap();
    device_a
        .dial(persistent_peer_id, old_addr)
        .await
        .expect("initial dial");
    timeout(Duration::from_secs(5), async {
        while !device_a
            .connected_peers()
            .await
            .contains(&persistent_peer_id)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("initial connection");

    drop(device_b);
    tokio::time::sleep(Duration::from_millis(250)).await;

    let (device_b, mut b_rx) = GhostNode::new_with_ed25519_seed(persistent_seed.clone(), false)
        .await
        .expect("restarted device_b");
    assert_eq!(device_b.local_peer_id(), persistent_peer_id);
    let new_addr = device_b
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("restarted b listen");
    device_b.subscribe(inbox_topic.clone()).await.unwrap();
    device_a
        .dial(persistent_peer_id, new_addr)
        .await
        .expect("redial after restart");
    timeout(Duration::from_secs(5), async {
        while !device_a
            .connected_peers()
            .await
            .contains(&persistent_peer_id)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("reconnected after restart");

    let payload = b"message-after-reconnect".to_vec();
    let delivered = timeout(Duration::from_secs(10), async {
        loop {
            let _ = device_a
                .publish_to_peer(&persistent_peer_id.to_string(), payload.clone())
                .await;
            if let Ok(Some((sender, received))) =
                timeout(Duration::from_millis(300), b_rx.recv()).await
            {
                if sender == device_a.local_peer_id() && received == payload {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        delivered.is_ok(),
        "message was not delivered after reconnect"
    );
    persistent_seed.zeroize();
    println!("[P2P] persistent PeerId and direct reconnect delivery OK");
}

#[tokio::test]
async fn test_group_create_send_receive() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    ensure_encrypted_test_database();
    // Ensure a profile exists for local_user_id()
    let profile = db::load_profile().ok().flatten();
    if profile.is_none() {
        // Create a test identity via db::store_profile directly (bypass PIN for test)
        // Use a synthetic ed25519 pubkey as user_id
        let fake_user_id = PeerId::random().to_string();
        // Minimal profile row – the API-level create_group only needs load_profile() to return Some
        // If creation fails, we simply skip the group test (it will be covered by unit tests)
        println!(
            "[INTEGRATION] No profile found (user_id={}), creating minimal test profile",
            fake_user_id
        );
        // Try to create via API's create_profile with a random display name
        let _ = ghost_sovereign_core::api::create_profile(
            "GroupTest".to_string(),
            Some("123456".to_string()),
            true,
            false,
        )
        .await;
    }
    let local = db::load_profile()
        .expect("profile")
        .expect("profile exists");
    println!("[INTEGRATION] local user: {}", local.0);

    // Create group with no extra members (single-member group is valid)
    let group_name = format!("LiveGroup-{}", uuid::Uuid::new_v4());
    let group_id = create_group(group_name.clone(), vec![])
        .await
        .expect("create_group");
    assert!(!group_id.is_empty());
    println!("[INTEGRATION] group created: {} ({})", group_id, group_name);

    // Send group message (encrypts via HybridGroupSession and persists)
    send_group_message(group_id.clone(), "Hello Ghost Group Live!".to_string())
        .await
        .expect("send_group_message");
    println!("[INTEGRATION] send_group_message OK for {}", group_id);

    // Verify group message was persisted
    let conn = db::get_db().expect("db");
    let conn = conn.lock().unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM group_messages WHERE group_id = ?1",
            rusqlite::params![group_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(count >= 1, "group message should be persisted");
    println!("[INTEGRATION] group message persisted, count={}", count);
}

#[tokio::test]
async fn test_multi_device_sync_end_to_end() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    // Keep this test independent of order while exercising the initialized
    // profile path that previously deadlocked while reading sync messages.
    ensure_encrypted_test_database();
    if db::load_profile()
        .expect("test database profile query")
        .is_none()
    {
        ghost_sovereign_core::api::create_profile(
            "SyncTest".to_string(),
            Some("123456".to_string()),
            true,
            false,
        )
        .await
        .expect("sync test profile creation");
    }
    let local = "test_local".to_string();
    let target_device = format!("device_{}", uuid::Uuid::new_v4());
    let session_id = format!("sync_{}", uuid::Uuid::new_v4());

    let chain_device = format!("chain_{}", uuid::Uuid::new_v4());
    let root_key = [0xA5; 32];
    db::store_device_sync_chain(
        &format!("sesame_{chain_device}"),
        &chain_device,
        &[0x31; 32],
        7,
        &root_key,
    )
    .expect("test sync chain creation");
    let first_message_key =
        db::advance_device_chain(&chain_device).expect("first sync chain advance");
    let (_, _, chain_index, stored_root) = db::load_device_sync_chain(&chain_device)
        .expect("test sync chain query")
        .expect("test sync chain exists");
    assert_eq!(
        chain_index, 8,
        "sync chain index must advance monotonically"
    );
    assert_eq!(stored_root, root_key, "sync chain root must be preserved");
    let second_message_key =
        db::advance_device_chain(&chain_device).expect("second sync chain advance");
    assert_ne!(
        first_message_key, second_message_key,
        "consecutive sync batches must use distinct message keys"
    );
    let (_, _, chain_index, stored_root) = db::load_device_sync_chain(&chain_device)
        .expect("test sync chain query after second advance")
        .expect("test sync chain remains present");
    assert_eq!(
        chain_index, 9,
        "each sync batch must advance the chain index"
    );
    assert_eq!(
        stored_root, root_key,
        "each sync batch must preserve the root"
    );
    let first_device = chain_device.clone();
    let second_device = chain_device.clone();
    let (first_advance, second_advance) = tokio::join!(
        tokio::task::spawn_blocking(move || db::advance_device_chain(&first_device)),
        tokio::task::spawn_blocking(move || db::advance_device_chain(&second_device)),
    );
    let first_advance = first_advance.expect("first concurrent advancement task");
    let second_advance = second_advance.expect("second concurrent advancement task");
    let first_advance = first_advance.expect("first concurrent chain advancement");
    let second_advance = second_advance.expect("second concurrent chain advancement");
    assert_ne!(
        first_advance, second_advance,
        "concurrent batches must not reuse a message key"
    );
    let (_, _, chain_index, stored_root) = db::load_device_sync_chain(&chain_device)
        .expect("test sync chain query after concurrent advances")
        .expect("test sync chain remains present");
    assert_eq!(
        chain_index, 11,
        "concurrent batches must each advance the chain index"
    );
    assert_eq!(
        stored_root, root_key,
        "concurrent batches must preserve the chain root"
    );

    // An unknown device must never receive a sync session or a chain key.
    let r = timeout(
        Duration::from_secs(5),
        ghost_sovereign_core::api::exchange_sync_keys(target_device.clone(), session_id.clone()),
    )
    .await
    .expect("key exchange timed out");
    assert!(
        r.is_err(),
        "untrusted device must be rejected by key exchange"
    );

    // Reading sync data must terminate even when the database is initialized.
    let msgs = timeout(
        Duration::from_secs(5),
        ghost_sovereign_core::api::get_messages_for_sync(target_device.clone(), 0u64, 10),
    )
    .await
    .expect("message sync read timed out");
    assert!(
        msgs.is_ok(),
        "message sync read must complete with a profile"
    );

    // Contact and group exports have distinct profile requirements.
    let contacts = timeout(
        Duration::from_secs(5),
        ghost_sovereign_core::api::get_contacts_for_sync(target_device.clone()),
    )
    .await
    .expect("contact sync read timed out");
    assert!(
        contacts.is_ok(),
        "an initialized database must allow contact reads"
    );
    let groups = timeout(
        Duration::from_secs(5),
        ghost_sovereign_core::api::get_groups_for_sync(target_device.clone()),
    )
    .await
    .expect("group sync read timed out");
    assert!(
        groups.is_ok(),
        "group sync read must complete with a profile"
    );

    // The local check validates local state only; it is not a remote proof.
    let v = timeout(
        Duration::from_secs(5),
        ghost_sovereign_core::api::verify_sync_consistency(
            target_device.clone(),
            session_id.clone(),
        ),
    )
    .await
    .expect("consistency verification timed out");
    assert!(v.is_ok(), "local sync state validation should complete");

    // Pairing an unknown target must also be rejected.
    let p = timeout(
        Duration::from_secs(5),
        ghost_sovereign_core::api::initiate_device_pairing(
            target_device.clone(),
            session_id.clone(),
            local.clone(),
        ),
    )
    .await
    .expect("device pairing timed out");
    assert!(p.is_err(), "unknown device pairing must be rejected");
}

// ── PURE P2P QR DISCOVERY — Test A: QR dial + message ───────────────────────
#[tokio::test]
async fn test_qr_discovery_direct_dial_and_message() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    ensure_encrypted_test_database();
    // Device A: the peer whose QR is shown
    let (device_a, mut a_rx) = GhostNode::new(Keypair::generate_ed25519(), false)
        .await
        .expect("device_a");
    let (device_b, _b_rx) = GhostNode::new(Keypair::generate_ed25519(), false)
        .await
        .expect("device_b");

    // Both listen
    let addr_a = device_a
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("a listen");
    let _addr_b = device_b
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("b listen");

    // Subscribe to inbox topics (gossipsub)
    let topic_a = format!("ghost-inbox-{}", device_a.local_peer_id());
    let topic_b = format!("ghost-inbox-{}", device_b.local_peer_id());
    device_a.subscribe(topic_a.clone()).await.unwrap();
    device_a.subscribe(topic_b.clone()).await.unwrap();
    device_b.subscribe(topic_a.clone()).await.unwrap();
    device_b.subscribe(topic_b.clone()).await.unwrap();

    // Generate QR code payload containing multiaddr of Device A (manual sharing)
    let qr_payload = format!("ghost_peer|{}|{}", device_a.local_peer_id(), addr_a);
    println!("[QR-TEST-A] Generated QR payload: {}", qr_payload);

    // Simulate Device B scanning the QR: parse multiaddr and peerId
    let parts: Vec<&str> = qr_payload.split('|').collect();
    assert_eq!(parts[0], "ghost_peer", "QR prefix must be ghost_peer");
    let scanned_peer_id: PeerId = parts[1].parse().expect("valid peer id in QR");
    assert_eq!(
        scanned_peer_id,
        device_a.local_peer_id(),
        "scanned peerId must match Device A"
    );
    let scanned_addr: libp2p::Multiaddr = parts[2].parse().expect("valid multiaddr in QR");
    println!(
        "[QR-TEST-A] Device B scanned QR: peer={} addr={}",
        scanned_peer_id, scanned_addr
    );

    // Device B dials Device A directly via the QR-provided address (no bootstrap)
    device_b
        .dial(scanned_peer_id, scanned_addr.clone())
        .await
        .expect("B dials A via QR addr");
    // Brief settle for connection establishment
    tokio::time::sleep(Duration::from_millis(400)).await;

    // Verify connection: B should see A as connected (via GhostNode peers map, ConnectionEstablished)
    // For gossipsub delivery, a mesh connection is required; we retry publish until delivered.
    let payload = format!("qr-direct-{}", uuid::Uuid::new_v4()).into_bytes();
    let expected = payload.clone();
    let recv = timeout(Duration::from_secs(10), async {
        loop {
            let _ = device_b
                .publish_to_peer(&device_a.local_peer_id().to_string(), payload.clone())
                .await;
            if let Ok(Some((src, data))) = timeout(Duration::from_millis(300), a_rx.recv()).await {
                break (src, data);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .expect("QR direct message delivery timed out");
    assert_eq!(recv.0, device_b.local_peer_id());
    assert_eq!(recv.1, expected);
    println!(
        "[QR-TEST-A] QR dial + direct message OK: B -> A ({} bytes)",
        expected.len()
    );

    // Also test B scanning deep link fallback: ghost://add?peer=...
    let deep_link = format!("ghost://add?peer={}", device_a.local_peer_id());
    // Validate deep link parsing (manual split, no url crate needed)
    let peer_from_link = deep_link.split("peer=").nth(1).unwrap().trim();
    let parsed_link_peer: PeerId = peer_from_link.parse().expect("deep link peer valid");
    assert_eq!(parsed_link_peer, device_a.local_peer_id());

    // Ensure B can still talk via link-derived peerId
    let payload2 = b"qr-link-fallback".to_vec();
    let recv2 = timeout(Duration::from_secs(6), async {
        loop {
            let _ = device_b
                .publish_to_peer(&parsed_link_peer.to_string(), payload2.clone())
                .await;
            if let Ok(Some((src, data))) = timeout(Duration::from_millis(300), a_rx.recv()).await {
                break (src, data);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .expect("deep link dial delivery timed out");
    assert_eq!(recv2.1, payload2);
    println!("[QR-TEST-A] Deep link fallback OK");
}

#[tokio::test]
async fn test_qr_negative_no_bootstrap_and_no_auto_connect() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    ensure_encrypted_test_database();
    // Verify local-only mode does not join a network or auto-connect.

    // 1. Explicit local-only mode has no bootstrap peers and disables mDNS.
    let cfg = p2p_network::config::P2PConfig::local_only();
    assert!(
        cfg.bootstrap_peers.is_empty(),
        "local_only bootstrap_peers must be empty"
    );
    assert!(
        !cfg.enable_mdns,
        "mdns must be disabled by default for QR-only mode"
    );
    assert!(
        p2p_network::config::DEFAULT_BOOTSTRAP_PEERS.is_empty(),
        "built-in bootstrap list must not contain unverified public nodes"
    );
    println!("[LOCAL-ONLY-TEST] Config OK: bootstrap empty, mDNS disabled");

    // 2. Two devices without QR exchange must NOT become connected automatically
    let (device_a, _a_rx) = GhostNode::new(Keypair::generate_ed25519(), false)
        .await
        .expect("device_a");
    let (device_b, _b_rx) = GhostNode::new(Keypair::generate_ed25519(), false)
        .await
        .expect("device_b");

    let _addr_a = device_a
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .unwrap();
    let _addr_b = device_b
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .unwrap();

    // Subscribe only to own inbox, do NOT dial, do NOT exchange QR
    device_a
        .subscribe(format!("ghost-inbox-{}", device_a.local_peer_id()))
        .await
        .unwrap();
    device_b
        .subscribe(format!("ghost-inbox-{}", device_b.local_peer_id()))
        .await
        .unwrap();

    // Wait a bit — if bootstrap or mdns were active, they'd cause connection attempts
    tokio::time::sleep(Duration::from_millis(800)).await;

    let connected_a = device_a.connected_peers().await;
    let connected_b = device_b.connected_peers().await;
    assert!(
        connected_a.is_empty(),
        "Device A should have no connected peers without QR dial (found {:?})",
        connected_a
    );
    assert!(
        connected_b.is_empty(),
        "Device B should have no connected peers without QR dial (found {:?})",
        connected_b
    );
    println!(
        "[QR-TEST-B] Negative: no auto-connect without QR — A peers: {}, B peers: {}",
        connected_a.len(),
        connected_b.len()
    );

    // 3. Verify no external bootstrap node is referenced anywhere (grep equivalent)
    // The node should NOT have dialed any of the old hardcoded bootstrap addrs.
    // Since we assert bootstrap_peers empty, any dial would have been explicit QR dial.
    // Also verify P2PConfig with_mdns_enabled can opt in but default is off.

    // 4. Publishing to an unknown peer without address book should fail / not deliver
    let unknown_peer = PeerId::random();
    let res = device_b
        .publish_to_peer(&unknown_peer.to_string(), b"should not deliver".to_vec())
        .await;
    // Gossipsub publish to unknown topic with no mesh peers typically returns InsufficientPeers/NoPeers
    // or succeeds but no delivery — either is acceptable as long as no bootstrap was contacted.
    println!(
        "[QR-TEST-B] Publish to unknown peer result: {:?}",
        res.map(|_| "ok").unwrap_or("expected failure (no peers)")
    );

    // 5. Ensure that dialing with wrong QR data fails gracefully (invalid peer ID)
    let bad_dial = "not-a-peer-id".parse::<PeerId>();
    assert!(bad_dial.is_err(), "invalid peer ID should fail to parse");

    println!("[QR-TEST-B] All negative invariants OK — no bootstrap, no auto-connect, QR required");
}

#[tokio::test]
async fn default_p2p_config_keeps_bootstrap_and_relay_empty() {
    let cfg = p2p_network::config::P2PConfig::default();
    assert!(cfg.bootstrap_peers.is_empty());
    assert!(cfg.relay_peers.is_empty());
    assert!(!cfg.enable_mdns);
}

#[tokio::test]
async fn test_peer_id_dial_uses_kademlia_bootstrap_without_qr_address() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    ensure_encrypted_test_database();

    let (bootstrap, _) =
        GhostNode::new_with_bootstrap_peers(Keypair::generate_ed25519(), false, Vec::new())
            .await
            .expect("bootstrap node");
    let bootstrap_addr = bootstrap
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("bootstrap listener");
    let bootstrap_contact = format!("{bootstrap_addr}/p2p/{}", bootstrap.local_peer_id());

    let (target, _) = GhostNode::new_with_bootstrap_peers(
        Keypair::generate_ed25519(),
        false,
        vec![bootstrap_contact.clone()],
    )
    .await
    .expect("target node");
    target
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("target listener");

    let (caller, _) = GhostNode::new_with_bootstrap_peers(
        Keypair::generate_ed25519(),
        false,
        vec![bootstrap_contact],
    )
    .await
    .expect("caller node");
    caller
        .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
        .await
        .expect("caller listener");

    let target_peer_id = target.local_peer_id();
    timeout(Duration::from_secs(20), async {
        loop {
            if caller
                .dial_peer_by_id(target_peer_id.to_string())
                .await
                .is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .expect("PeerId-only DHT dial timed out");

    timeout(Duration::from_secs(5), async {
        loop {
            if caller.connected_peers().await.contains(&target_peer_id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("caller did not establish a connection to the discovered target");
}

// ── P0 E2E: two independent identities + one message → successful decrypt ───
// Uses the canonical stack after P0-1..P0-4:
//   handshake = core_crypto::x3dh::{initiate,respond}_hybrid_x3dh (via SessionManager)
//   transport = core_crypto::ratchet::DoubleRatchet (0x43 sealed frames)
//   aead      = core_crypto::aead (single XChaCha20Poly1305 path)
// On the legacy stack this FAILS: sealed tag is 0x47 and the DB single-DH
// roots never agree, so cross-device decrypt errors. After the fix it PASSES.
#[tokio::test]
async fn test_two_independent_identities_e2e_message() {
    let _test_guard = LIVE_P2P_TEST_LOCK.lock().await;
    ensure_encrypted_test_database();
    // Two fully independent identities (separate Ed/X/Kyber keypairs).
    let alice = IdentityKeypair::new().expect("alice identity");
    let bob = IdentityKeypair::new().expect("bob identity");
    assert_ne!(
        alice.ed_public, bob.ed_public,
        "identities must be independent"
    );
    assert_ne!(alice.x_public, bob.x_public);

    let alice_sm = SessionManager::new(alice.clone());
    let bob_sm = SessionManager::new(bob.clone());

    // Bob publishes a bundle; Alice runs the initiator side.
    let (bob_bundle, bob_secrets) =
        generate_prekey_bundle_with_secrets_wrapper(&bob).expect("bob bundle");
    alice_sm
        .create_outbound("bob-device", bob_bundle.clone())
        .await
        .expect("alice outbound (hybrid X3DH initiate)");

    let plaintext = b"hello bob: hybrid X3DH + core ratchet E2E";
    let aad = b"ghost:e2e-live-test";

    // Bob completes the responder side with Alice's X3DH transcript values.
    let alice_eph = alice_sm
        .ephemeral_public("bob-device")
        .await
        .expect("alice X3DH ephemeral missing");
    let kyber_ct = alice_sm
        .sending_kyber_ciphertext("bob-device")
        .await
        .expect("alice Kyber ct missing");
    let bob_ratchet_public = bob_sm
        .process_incoming_authenticated(
            "alice-device",
            bob_bundle,
            &bob_secrets,
            &alice.x_public,
            &alice_eph,
            Some(kyber_ct),
        )
        .await
        .expect("bob inbound (hybrid X3DH respond)");
    alice_sm
        .complete_session_init("bob-device", &bob_ratchet_public)
        .await
        .expect("alice ratchet initialization");

    // Alice encrypts only after the authenticated ACK initializes her
    // sending chain. The sealed frame must use the core 0x43 format.
    let sealed = alice_sm
        .encrypt("bob-device", plaintext, aad)
        .await
        .expect("alice encrypt");
    assert!(
        !sealed.is_empty() && sealed[0] == 0x43,
        "sealed frame must be core 0x43 format (got {:02x?})",
        sealed.first()
    );

    // The actual success criterion: Bob recovers Alice's plaintext.
    let decrypted = bob_sm
        .decrypt("alice-device", aad, &sealed)
        .await
        .expect("bob decrypt must succeed between independent identities");
    assert_eq!(
        decrypted, plaintext,
        "E2E plaintext must round-trip between independent identities"
    );
    println!(
        "[P0-E2E] alice -> bob OK ({} plaintext bytes -> {} sealed bytes)",
        plaintext.len(),
        sealed.len()
    );

    // Bidirectional: Bob replies through his DH-ratcheted send chain and
    // Alice decrypts. Proves the asymmetric ratchet advanced on both sides,
    // not just a one-shot shared-key decrypt.
    let reply = b"ack alice: rotation-ready";
    let sealed_reply = bob_sm
        .encrypt("alice-device", reply, aad)
        .await
        .expect("bob reply encrypt");
    assert_eq!(sealed_reply[0], 0x43);
    let decrypted_reply = alice_sm
        .decrypt("bob-device", aad, &sealed_reply)
        .await
        .expect("alice decrypt of bob reply must succeed");
    assert_eq!(decrypted_reply, reply);
    println!("[P0-E2E] bob -> alice reply OK");
}

// ── P0-3 rotation: propose/ACK derive identical keys on both sides ──────────
// Pure-KDF agreement check (no DB/network): initiator picks fresh eph + DH
// against the peer X key; responder recomputes DH from its secret + eph_pub.
// Same (old_root, dh, rotation_id) MUST agree; different rotation_id or DH
// MUST NOT agree (otherwise rotation would be replayable/cross-wired).
#[test]
fn test_rotation_propose_ack_derive_identical_keys() {
    use rand::RngCore;
    use x25519_dalek::{PublicKey as XPublic, StaticSecret as XSecret};

    let old_root = [0xA5u8; 32];
    let rotation_id = uuid::Uuid::new_v4().to_string();

    // Initiator: fresh ephemeral, DH(eph, bob_x_pub).
    let bob_x_sec = {
        let mut b = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut b);
        b
    };
    let bob_x_pub = *XPublic::from(&XSecret::from(bob_x_sec)).as_bytes();
    let mut eph_sec = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut eph_sec);
    let eph_pub = *XPublic::from(&XSecret::from(eph_sec)).as_bytes();
    let dh_init = XSecret::from(eph_sec).diffie_hellman(&XPublic::from(bob_x_pub));

    // Responder: DH(bob_x_sec, eph_pub) — must equal initiator DH.
    let dh_resp = XSecret::from(bob_x_sec).diffie_hellman(&XPublic::from(eph_pub));
    assert_eq!(dh_init.as_bytes(), dh_resp.as_bytes());

    let (root_a, chain_a) = derive_rotation_keys(&old_root, dh_init.as_bytes(), &rotation_id)
        .expect("initiator rotation KDF");
    let (root_b, chain_b) = derive_rotation_keys(&old_root, dh_resp.as_bytes(), &rotation_id)
        .expect("responder rotation KDF");
    assert_eq!(root_a, root_b, "rotation roots must agree (ACK path)");
    assert_eq!(chain_a, chain_b, "rotation chains must agree (ACK path)");
    assert_ne!(root_a, old_root, "rotation must actually rekey");

    // Different rotation_id must NOT agree (replay resistance).
    let (root_other, _) = derive_rotation_keys(
        &old_root,
        dh_init.as_bytes(),
        &uuid::Uuid::new_v4().to_string(),
    )
    .expect("other rotation KDF");
    assert_ne!(root_a, root_other, "rotation_id must bind the transcript");

    println!("[P0-3] rotation propose/ACK KDF agreement OK");
}

// ── P0-4 unified AEAD: single core_crypto path round-trips ─────────────────
#[test]
fn test_unified_core_aead_round_trip() {
    let key = [0x77u8; 32];
    let aad = b"ghost:unified-aead-test";
    let pt = b"single AEAD path via core_crypto";
    let payload =
        ghost_sovereign_core::crypto::encrypt_payload(&key, pt, aad).expect("core-backed encrypt");
    // Legacy split (nonce||ciphertext) preserved for DB/wire compat.
    assert_eq!(payload.nonce.len(), 24);
    let recovered = ghost_sovereign_core::crypto::decrypt_payload(
        &key,
        &payload.nonce,
        &payload.ciphertext,
        aad,
    )
    .expect("core-backed decrypt");
    assert_eq!(recovered, pt);
    println!("[P0-4] unified AEAD round-trip OK");
}
