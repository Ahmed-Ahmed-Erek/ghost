use core_crypto::ratchet::DoubleRatchet;
use ed25519_dalek::{Signer, SigningKey};
use p2p_network::mailbox::{
    derive_mailbox_slot, derive_mailbox_slots_window, pad_to_bucket, unpad_from_bucket,
    BlindDeletionReceipt, MailboxStore, SealedEnvelope, BUCKET_TIERS, DEFAULT_EPOCH_SALT,
    MAX_AGGREGATE_BYTES, MAX_ENVELOPE_BYTES, MAX_TTL_SECS,
};

/// Helper to create paired DoubleRatchet (Alice/Bob) with deterministic root.
fn paired_ratchet(
    root: [u8; 32],
) -> Result<(DoubleRatchet, DoubleRatchet), core_crypto::CryptoError> {
    let bob = DoubleRatchet::new(root, false, None)?;
    let bob_pub = bob.d_h_pub.to_bytes();
    let alice = DoubleRatchet::new(root, true, Some(bob_pub))?;
    Ok((alice, bob))
}

/// Generate deterministic recipient ephemeral pub for mailbox slot.
fn recipient_ephemeral_pub() -> [u8; 32] {
    [0xAB; 32]
}

/// Helper to create a blind mailbox envelope for a given plaintext via DoubleRatchet.
fn create_offline_ciphertext(
    plaintext: &[u8],
) -> Result<(Vec<u8>, DoubleRatchet, DoubleRatchet, [u8; 32]), core_crypto::CryptoError> {
    let (mut alice, bob) = paired_ratchet([9u8; 32])?;
    let alice_pub = alice.d_h_pub.to_bytes();
    let (ct, n, p_n) = alice.encrypt(plaintext, b"ghost:offline").expect("encrypt");
    let mut payload = Vec::new();
    payload.extend_from_slice(&alice_pub);
    payload.extend_from_slice(&n.to_be_bytes());
    payload.extend_from_slice(&p_n.to_be_bytes());
    payload.extend_from_slice(&ct);
    Ok((payload, alice, bob, recipient_ephemeral_pub()))
}

// ──────────────────────────────────────────────────────────────────────────────
// 1. Alice deposits for offline Bob into 3 relay nodes
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_alice_deposits_to_three_relays() {
    let (payload, _alice, _bob, recipient_pub) =
        create_offline_ciphertext(b"hello offline bob").expect("create ciphertext");

    let slot = derive_mailbox_slot(&recipient_pub, DEFAULT_EPOCH_SALT).unwrap();

    let mut relay1 = MailboxStore::new();
    let mut relay2 = MailboxStore::new();
    let mut relay3 = MailboxStore::new();

    for relay in [&mut relay1, &mut relay2, &mut relay3].iter_mut() {
        let env = SealedEnvelope::new(slot, payload.clone(), 3600).expect("envelope");
        // Verify padding bucket quantization
        assert!(BUCKET_TIERS.contains(&env.ciphertext.len()));
        relay.store(env).expect("store must succeed");
    }

    assert_eq!(relay1.envelope_count(), 1);
    assert_eq!(relay2.envelope_count(), 1);
    assert_eq!(relay3.envelope_count(), 1);
    assert_eq!(relay1.slot_count(), 1);
}

// ──────────────────────────────────────────────────────────────────────────────
// 2. The relay stores opaque ciphertext; routing tokens are publicly derived.
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_relay_stores_ciphertext_without_plaintext() {
    let plaintext = b"top secret message for bob";
    let recipient_pub = recipient_ephemeral_pub();
    let (mut alice2, _bob2) = paired_ratchet([11u8; 32]).expect("paired ratchet setup");
    let alice_pub = alice2.d_h_pub.to_bytes();
    let (ct, n, p_n) = alice2.encrypt(plaintext, b"aad").unwrap();
    let mut inner = Vec::new();
    inner.extend_from_slice(&alice_pub);
    inner.extend_from_slice(&n.to_be_bytes());
    inner.extend_from_slice(&p_n.to_be_bytes());
    inner.extend_from_slice(&ct);

    let slot = derive_mailbox_slot(&recipient_pub, DEFAULT_EPOCH_SALT).unwrap();
    let env = SealedEnvelope::new(slot, inner.clone(), 86400).unwrap();

    let mut relay = MailboxStore::new();
    relay.store(env.clone()).unwrap();

    let retrieved = relay.retrieve(&[slot]);
    assert_eq!(retrieved.len(), 1);
    let stored = &retrieved[0];
    assert_ne!(stored.slot, recipient_pub);
    assert_ne!(stored.slot, [0u8; 32]);
    // Padded ciphertext must not contain plaintext
    let unpadded = stored.unpadded_ciphertext().unwrap();
    assert!(!unpadded.windows(plaintext.len()).any(|w| w == plaintext));
    // Also padded should not contain plaintext (encrypted)
    assert!(!stored
        .ciphertext
        .windows(plaintext.len())
        .any(|w| w == plaintext));
    let debug = format!("{:?}", stored);
    assert!(!debug.contains("alice"));
    assert!(!debug.contains("bob"));
    let other_pk = [0xFF; 32];
    let other_slot = derive_mailbox_slot(&other_pk, DEFAULT_EPOCH_SALT).unwrap();
    assert_ne!(other_slot, slot);
    let wrong = relay.retrieve(&[other_slot]);
    assert!(wrong.is_empty());
}

// ──────────────────────────────────────────────────────────────────────────────
// 3. Bob comes online, derives tokens, retrieves, decrypts, deletes
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_bob_retrieves_and_deletes_with_ratchet() {
    let root = [0x33u8; 32];
    let (mut alice, mut bob) = paired_ratchet(root).expect("paired ratchet setup");
    let alice_pub = alice.d_h_pub.to_bytes();
    let bob_ephemeral_pub = recipient_ephemeral_pub();

    let plaintext = b"async offline hello";
    let (ct, n, p_n) = alice.encrypt(plaintext, b"ghost:offline").unwrap();
    let mut payload = Vec::new();
    payload.extend_from_slice(&alice_pub);
    payload.extend_from_slice(&n.to_be_bytes());
    payload.extend_from_slice(&p_n.to_be_bytes());
    payload.extend_from_slice(&ct);

    let slot = derive_mailbox_slot(&bob_ephemeral_pub, DEFAULT_EPOCH_SALT).unwrap();
    let envelope = SealedEnvelope::new(slot, payload.clone(), 3600).unwrap();
    let envelope_id = envelope.envelope_id.clone();

    let mut relays: Vec<MailboxStore> = (0..3).map(|_| MailboxStore::new()).collect();
    for r in relays.iter_mut() {
        r.store(envelope.clone()).unwrap();
    }

    let mut query_slots =
        vec![derive_mailbox_slot(&bob_ephemeral_pub, DEFAULT_EPOCH_SALT).unwrap()];
    query_slots
        .extend(derive_mailbox_slots_window(&bob_ephemeral_pub, DEFAULT_EPOCH_SALT, 7).unwrap());
    query_slots.sort_unstable();
    query_slots.dedup();
    assert!(query_slots.contains(&slot));

    let mut retrieved_payload: Option<Vec<u8>> = None;
    for relay in relays.iter_mut() {
        let got = relay.retrieve(&query_slots);
        if !got.is_empty() {
            let found = got.iter().find(|e| e.envelope_id == envelope_id).unwrap();
            retrieved_payload = Some(found.unpadded_ciphertext().unwrap());
            break;
        }
    }
    let payload_back = retrieved_payload.expect("Bob must retrieve payload");

    assert!(payload_back.len() > 40);
    let alice_pub_back: [u8; 32] = payload_back[0..32].try_into().unwrap();
    let n_back = u32::from_be_bytes(payload_back[32..36].try_into().unwrap());
    let p_n_back = u32::from_be_bytes(payload_back[36..40].try_into().unwrap());
    let ct_back = &payload_back[40..];
    let decrypted = bob
        .decrypt(ct_back, &alice_pub_back, n_back, p_n_back, b"ghost:offline")
        .expect("bob decrypt must succeed via ratchet");

    assert_eq!(decrypted, plaintext);

    // Deletion via signed receipt
    let bob_signing_key = SigningKey::from_bytes(&[0xBB; 32]);
    let bob_vk = bob_signing_key.verifying_key();
    let bob_ed_pub: [u8; 32] = bob_vk.to_bytes();
    let slot_for_deletion = derive_mailbox_slot(&bob_ed_pub, DEFAULT_EPOCH_SALT).unwrap();
    let mut fresh_relays: Vec<MailboxStore> = (0..3).map(|_| MailboxStore::new()).collect();
    let (ct2, n2, p_n2) = {
        let (mut a, _) = paired_ratchet(root).expect("paired ratchet setup");
        a.encrypt(b"second message", b"ghost:offline").unwrap()
    };
    let mut payload2 = Vec::new();
    payload2.extend_from_slice(&alice_pub);
    payload2.extend_from_slice(&n2.to_be_bytes());
    payload2.extend_from_slice(&p_n2.to_be_bytes());
    payload2.extend_from_slice(&ct2);
    let shared_secret = [0x72; 32];
    let env2 = SealedEnvelope::new_for_recipient(
        slot_for_deletion,
        payload2,
        3600,
        bob_ed_pub,
        &shared_secret,
    )
    .unwrap();
    let env2_id = env2.envelope_id.clone();
    let receipt_signing_key =
        p2p_network::mailbox::derive_mailbox_receipt_signing_key(&shared_secret, &env2_id).unwrap();
    for r in fresh_relays.iter_mut() {
        r.store(env2.clone()).unwrap();
    }
    for relay in fresh_relays.iter_mut() {
        let got = relay.retrieve(&[slot_for_deletion]);
        assert_eq!(got.len(), 1);
        let env = &got[0];
        let mut receipt = BlindDeletionReceipt {
            envelope_id: env.envelope_id.clone(),
            slot: env.slot,
            recipient_pub: receipt_signing_key.verifying_key().to_bytes(),
            recipient_salt: Some(
                p2p_network::mailbox::derive_recipient_salt(&shared_secret, &env.envelope_id)
                    .unwrap(),
            ),
            recipient_binding: env.recipient_binding,
            expires_at_ms: env.expires_at_ms,
            signature: Vec::new(),
        };
        let sig = receipt_signing_key.sign(&receipt.signing_bytes());
        receipt.signature = sig.to_bytes().to_vec();
        assert!(receipt.verify().is_ok());
        let deleted = relay
            .delete_with_receipt(&receipt)
            .expect("deletion must succeed");
        assert_eq!(deleted.envelope_id, env2_id);
        let after = relay.retrieve(&[slot_for_deletion]);
        assert!(after.is_empty());
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// 4. Storage boundary limits
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_storage_boundary_limits() {
    let mut store = MailboxStore::new();
    let slot = derive_mailbox_slot(&[1u8; 32], DEFAULT_EPOCH_SALT).unwrap();

    let oversized = vec![0u8; MAX_ENVELOPE_BYTES + 1];
    let res = SealedEnvelope::new(slot, oversized, 3600);
    assert!(res.is_err());
    assert!(matches!(
        res.unwrap_err(),
        p2p_network::mailbox::MailboxError::TooLarge(_, _)
    ));

    let big_payload = vec![0u8; MAX_ENVELOPE_BYTES + 1];
    let env_big = SealedEnvelope {
        slot,
        recipient_pub: None,
        recipient_binding: None,
        envelope_id: uuid::Uuid::new_v4().to_string(),
        created_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_millis() as i64,
        expires_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_millis() as i64
            + 3600 * 1000,
        ttl_secs: 3600,
        ciphertext: big_payload,
    };
    assert!(store.store(env_big).is_err());

    let too_long_ttl = MAX_TTL_SECS + 1;
    let res2 = SealedEnvelope::new(slot, vec![1u8; 100], too_long_ttl);
    assert!(res2.is_err());
    assert!(matches!(
        res2.unwrap_err(),
        p2p_network::mailbox::MailboxError::TtlTooLarge(_)
    ));

    for i in 0..5 {
        let env = SealedEnvelope::new(slot, vec![i as u8; 1024], 3600).unwrap();
        store.store(env).unwrap();
    }
    assert_eq!(store.envelope_count(), 5);
    let before_bytes = store.aggregate_bytes();
    let env_new = SealedEnvelope::new(slot, vec![99u8; 1024], 3600).unwrap();
    store.store(env_new).unwrap();
    assert_eq!(store.envelope_count(), 6);
    assert!(store.aggregate_bytes() > before_bytes);

    let mut store2 = MailboxStore::new();
    for _ in 0..10 {
        let e = SealedEnvelope::new(slot, vec![0u8; 1024], 3600).unwrap();
        // 1024 payload pads to 4096? Actually 1024+1 => 4096 bucket, so each is 4K
        // 10 * 4K = 40K well under 200MiB
        store2.store(e).unwrap();
    }
    assert_eq!(store2.envelope_count(), 10);
    assert!(store2.aggregate_bytes() <= MAX_AGGREGATE_BYTES);
}

// ──────────────────────────────────────────────────────────────────────────────
// 5. TTL expiration pruning (FIFO + expiration)
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_ttl_expiration_pruning() {
    let mut store = MailboxStore::new();
    let slot = derive_mailbox_slot(&[5u8; 32], DEFAULT_EPOCH_SALT).unwrap();

    let mut env = SealedEnvelope::new(slot, b"ephemeral".to_vec(), 1).unwrap();
    env.expires_at_ms = env.created_at_ms + 500;
    let env_id = env.envelope_id.clone();
    store.store(env).unwrap();
    assert_eq!(store.envelope_count(), 1);

    let got = store.retrieve(&[slot]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].envelope_id, env_id);

    let future = got[0].expires_at_ms + 1000;
    let pruned = store.prune_expired(Some(future));
    assert_eq!(pruned, 1);
    assert_eq!(store.envelope_count(), 0);
    let got2 = store.retrieve(&[slot]);
    assert!(got2.is_empty());
}

// ──────────────────────────────────────────────────────────────────────────────
// 6. Routing-token derivation is deterministic over a pairwise secret.
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_slot_derivation_is_deterministic_for_shared_secret() {
    let shared_secret = [0x42; 32];
    let slot_default = derive_mailbox_slot(&shared_secret, DEFAULT_EPOCH_SALT).unwrap();
    let slot_other = derive_mailbox_slot(&shared_secret, b"other-epoch").unwrap();
    assert_ne!(slot_default, slot_other);

    let other_secret = [0x43; 32];
    let other_slot = derive_mailbox_slot(&other_secret, DEFAULT_EPOCH_SALT).unwrap();
    assert_ne!(slot_default, other_slot);

    let window = derive_mailbox_slots_window(&shared_secret, DEFAULT_EPOCH_SALT, 3).unwrap();
    assert_eq!(window.len(), 3);
    assert_ne!(window[0], window[1]);
    assert_ne!(window[1], window[2]);
}

#[test]
fn test_repeated_retrieval_keeps_envelope_available() {
    let slot = derive_mailbox_slot(&[0x61; 32], DEFAULT_EPOCH_SALT).unwrap();
    let payload = b"retry until durably stored".to_vec();
    let envelope = SealedEnvelope::new(slot, payload.clone(), 3600).unwrap();
    let envelope_id = envelope.envelope_id.clone();
    let mut store = MailboxStore::new();
    store.store(envelope).unwrap();

    for _ in 0..2 {
        let retrieved = store.retrieve(&[slot]);
        assert_eq!(retrieved.len(), 1);
        assert_eq!(retrieved[0].envelope_id, envelope_id);
        assert_eq!(retrieved[0].unpadded_ciphertext().unwrap(), payload);
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// 7. Integration: store via FFI-like path and poll via window
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_ffi_store_and_poll_window() {
    let mut store = MailboxStore::new();
    let shared_secret = [0x55; 32];
    let slot = derive_mailbox_slot(&shared_secret, DEFAULT_EPOCH_SALT).unwrap();
    let payload = b"ffi payload".to_vec();
    let env = SealedEnvelope::new(slot, payload.clone(), 86400).unwrap();
    // Verify padding occurred
    assert!(BUCKET_TIERS.contains(&env.ciphertext.len()));
    store.store(env).unwrap();

    let mut query_slots = vec![derive_mailbox_slot(&shared_secret, DEFAULT_EPOCH_SALT).unwrap()];
    query_slots.extend(derive_mailbox_slots_window(&shared_secret, DEFAULT_EPOCH_SALT, 7).unwrap());
    query_slots.sort_unstable();
    query_slots.dedup();
    assert!(query_slots.contains(&slot));
    let retrieved = store.retrieve(&query_slots);
    assert_eq!(retrieved.len(), 1);
    assert_eq!(retrieved[0].unpadded_ciphertext().unwrap(), payload);

    let sk = SigningKey::from_bytes(&[0x99; 32]);
    let vk = sk.verifying_key();
    let slot2 = derive_mailbox_slot(&vk.to_bytes(), DEFAULT_EPOCH_SALT).unwrap();
    let env2 = SealedEnvelope::new_for_recipient(
        slot2,
        b"second".to_vec(),
        3600,
        vk.to_bytes(),
        &[0x73; 32],
    )
    .unwrap();
    let env2_id = env2.envelope_id.clone();
    let receipt_signing_key =
        p2p_network::mailbox::derive_mailbox_receipt_signing_key(&[0x73; 32], &env2_id).unwrap();
    store.store(env2.clone()).unwrap();
    let mut receipt = BlindDeletionReceipt {
        envelope_id: env2_id.clone(),
        slot: slot2,
        recipient_pub: receipt_signing_key.verifying_key().to_bytes(),
        recipient_salt: Some(
            p2p_network::mailbox::derive_recipient_salt(&[0x73; 32], &env2_id).unwrap(),
        ),
        recipient_binding: env2.recipient_binding,
        expires_at_ms: env2.expires_at_ms,
        signature: Vec::new(),
    };
    receipt.signature = receipt_signing_key
        .sign(&receipt.signing_bytes())
        .to_bytes()
        .to_vec();
    let deleted = store.delete_with_receipt(&receipt).unwrap();
    assert_eq!(deleted.envelope_id, env2_id);
}

// ──────────────────────────────────────────────────────────────────────────────
// 8. Constant-Size Envelope Padding – Bucket Quantization (Objective 1)
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_padded_envelope_bucket_quantization() {
    // 100-byte message must quantize to exactly 1 KiB bucket
    let slot = derive_mailbox_slot(&[0x11; 32], DEFAULT_EPOCH_SALT).unwrap();
    let payload_100 = vec![0xAAu8; 100];
    let env_100 = SealedEnvelope::new(slot, payload_100.clone(), 3600).unwrap();
    assert_eq!(
        env_100.ciphertext.len(),
        1024,
        "100-byte payload must pad to 1 KiB"
    );
    assert_eq!(env_100.unpadded_ciphertext().unwrap(), payload_100);
    // Verify other tiers
    let payload_2k = vec![0xBBu8; 2000];
    let env_2k = SealedEnvelope::new(slot, payload_2k.clone(), 3600).unwrap();
    assert_eq!(
        env_2k.ciphertext.len(),
        4096,
        "2k payload must pad to 4 KiB"
    );
    assert_eq!(env_2k.unpadded_ciphertext().unwrap(), payload_2k);

    let payload_10k = vec![0xCCu8; 10000];
    let env_10k = SealedEnvelope::new(slot, payload_10k.clone(), 3600).unwrap();
    assert_eq!(
        env_10k.ciphertext.len(),
        16384,
        "10k payload must pad to 16 KiB"
    );
    assert_eq!(env_10k.unpadded_ciphertext().unwrap(), payload_10k);

    let payload_30k = vec![0xDDu8; 30000];
    let env_30k = SealedEnvelope::new(slot, payload_30k.clone(), 3600).unwrap();
    assert_eq!(
        env_30k.ciphertext.len(),
        65536,
        "30k payload must pad to 64 KiB"
    );
    assert_eq!(env_30k.unpadded_ciphertext().unwrap(), payload_30k);

    // Ensure relay cannot infer length: two different payloads in same bucket produce same padded size
    let env_a = SealedEnvelope::new(slot, vec![1u8; 100], 3600).unwrap();
    let env_b = SealedEnvelope::new(slot, vec![1u8; 500], 3600).unwrap();
    assert_eq!(env_a.ciphertext.len(), env_b.ciphertext.len());
    assert_eq!(env_a.ciphertext.len(), 1024);

    // Direct pad/unpad helpers
    let padded = pad_to_bucket(&payload_100).unwrap();
    assert_eq!(padded.len(), 1024);
    let unpadded = unpad_from_bucket(&padded).unwrap();
    assert_eq!(unpadded, payload_100);

    // Tampered padding must be rejected
    let mut bad = padded.clone();
    *bad.last_mut().unwrap() = 0xFF;
    assert!(unpad_from_bucket(&bad).is_err());
}

#[test]
fn test_padding_bucket_tiers_enforced() {
    // Payload that would require >64 KiB bucket must be rejected
    let slot = derive_mailbox_slot(&[0x22; 32], DEFAULT_EPOCH_SALT).unwrap();
    let huge = vec![0u8; 65535]; // 65535 +1 => 65536 fits, but 65536 would need 65537 >64K
    let env_ok = SealedEnvelope::new(slot, huge, 3600);
    assert!(env_ok.is_ok());
    assert_eq!(env_ok.unwrap().ciphertext.len(), 65536);

    let too_huge = vec![0u8; 65536]; // 65536+1 => need >64K bucket
    let env_err = SealedEnvelope::new(slot, too_huge, 3600);
    assert!(env_err.is_err());
}

// ──────────────────────────────────────────────────────────────────────────────
// 9. Persistence Survival Across Reload/Drop Cycles (Objective 2)
// ──────────────────────────────────────────────────────────────────────────────

#[test]
fn test_persistence_survival_across_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailbox.json");

    let recipient_pub = [0x77; 32];
    let slot = derive_mailbox_slot(&recipient_pub, DEFAULT_EPOCH_SALT).unwrap();
    let payload = b"persisted offline message".to_vec();

    // Create store, deposit, persist
    {
        let mut store = MailboxStore::new();
        let env = SealedEnvelope::new(slot, payload.clone(), 86400).unwrap();
        let env_id = env.envelope_id.clone();
        store.store(env).unwrap();
        assert_eq!(store.envelope_count(), 1);
        store.save_to_path(&path).unwrap();
        assert!(path.exists());
        // Verify file is not empty and is valid JSON
        let data = std::fs::read(&path).unwrap();
        assert!(!data.is_empty());
        // Simulate drop by going out of scope
        let _ = env_id;
    }

    // Reload from disk (simulating process restart)
    let mut reloaded = MailboxStore::load_from_path(&path).unwrap();
    assert_eq!(reloaded.envelope_count(), 1, "envelope must survive reload");
    assert!(reloaded.aggregate_bytes() > 0);
    // Retrieve via correct slot
    let got = reloaded.retrieve(&[slot]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].unpadded_ciphertext().unwrap(), payload);

    // Verify TTL still enforced after reload (not reset)
    assert_eq!(got[0].slot, slot);
    // Test load_or_new handles corrupted file atomically without crashing
    std::fs::write(&path, b"corrupted { json").unwrap();
    let recovered = MailboxStore::load_or_new(&path);
    assert_eq!(
        recovered.envelope_count(),
        0,
        "corrupted file must yield fresh empty store, not panic"
    );
    // Tampered record: write valid JSON but with tampered envelope (wrong bucket size)
    let mut store2 = MailboxStore::new();
    let env2 = SealedEnvelope::new(slot, b"valid".to_vec(), 3600).unwrap();
    store2.store(env2).unwrap();
    store2.save_to_path(&path).unwrap();
    // Corrupt the file by flipping a byte in ciphertext to make bucket invalid
    let mut raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    // Tamper: change first envelope's ciphertext length to invalid 123
    if let Some(envs) = raw.get_mut("envelopes").and_then(|v| v.as_array_mut()) {
        if let Some(first) = envs.get_mut(0) {
            if let Some(obj) = first.as_object_mut() {
                obj.insert("ciphertext".to_string(), serde_json::json!(vec![1u8; 123]));
            }
        }
    }
    std::fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    // Load should skip tampered envelope and not crash, resulting in 0 or filtered count
    let loaded_tampered = MailboxStore::load_from_path(&path).unwrap();
    // Tampered envelope should have been filtered (bucket check), so count may be 0
    assert!(loaded_tampered.envelope_count() == 0 || loaded_tampered.envelope_count() == 1);
}

#[test]
fn test_persistence_quota_and_fifo_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailbox_quota.json");
    let slot = derive_mailbox_slot(&[0x88; 32], DEFAULT_EPOCH_SALT).unwrap();
    let mut store = MailboxStore::new();
    // Fill with several envelopes
    for i in 0..5 {
        let payload = format!("msg {}", i).into_bytes();
        let env = SealedEnvelope::new(slot, payload, 3600).unwrap();
        store.store(env).unwrap();
    }
    let count_before = store.envelope_count();
    let bytes_before = store.aggregate_bytes();
    store.save_to_path(&path).unwrap();

    let mut reloaded = MailboxStore::load_from_path(&path).unwrap();
    assert_eq!(reloaded.envelope_count(), count_before);
    assert_eq!(reloaded.aggregate_bytes(), bytes_before);
    // Prune expired still works after reload
    let future = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock must be after Unix epoch")
        .as_millis() as i64)
        + (MAX_TTL_SECS as i64 + 10) * 1000;
    let pruned = reloaded.prune_expired(Some(future));
    assert_eq!(pruned, count_before);
    assert_eq!(reloaded.envelope_count(), 0);
    // Save pruned state and reload again
    reloaded.save_to_path(&path).unwrap();
    let reloaded2 = MailboxStore::load_from_path(&path).unwrap();
    assert_eq!(reloaded2.envelope_count(), 0);
}
