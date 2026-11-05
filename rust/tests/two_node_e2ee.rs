//! Hybrid X3DH and ratchet integration test between independent identities.
//!
//! The live P2P integration tests cover transport; this test verifies the
//! authenticated key agreement and bidirectional encrypted session behavior.

use ghost_sovereign_core::crypto::{generate_prekey_bundle_with_secrets_wrapper, IdentityKeypair};
use ghost_sovereign_core::session::SessionManager;

#[tokio::test]
async fn independent_identities_complete_hybrid_x3dh_and_ratchet_roundtrip() {
    let db_dir = std::env::temp_dir().join(format!(
        "ghost_two_node_e2ee_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&db_dir).expect("db dir");
    let db_path = db_dir.join("session_store.db");
    // Initialize SQLCipher before creating session managers.
    ghost_sovereign_core::api::init_database(db_path.to_string_lossy().to_string(), vec![0x42; 32])
        .await
        .expect("database must initialize for the session manager");

    let alice = IdentityKeypair::new().expect("alice identity");
    let bob = IdentityKeypair::new().expect("bob identity");
    assert_ne!(alice.ed_public, bob.ed_public);
    assert_ne!(alice.x_public, bob.x_public);

    let alice_sessions = SessionManager::new(alice.clone());
    let bob_sessions = SessionManager::new(bob.clone());
    let (bob_bundle, bob_secrets) =
        generate_prekey_bundle_with_secrets_wrapper(&bob).expect("bob prekey bundle");

    alice_sessions
        .create_outbound("bob-device", bob_bundle.clone())
        .await
        .expect("alice hybrid X3DH initiate");
    let alice_ephemeral = alice_sessions
        .ephemeral_public("bob-device")
        .await
        .expect("alice X3DH ephemeral");
    let kyber_ciphertext = alice_sessions
        .sending_kyber_ciphertext("bob-device")
        .await
        .expect("alice ML-KEM ciphertext");

    let aad = b"ghost:e2e-two-node";
    let plaintext = b"hello bob: hybrid X3DH + double ratchet";
    let sealed = alice_sessions
        .encrypt("bob-device", plaintext, aad)
        .await
        .expect("alice encrypt");
    assert_eq!(sealed.first(), Some(&0x43));

    let bob_ratchet_public = bob_sessions
        .process_incoming_authenticated(
            "alice-device",
            bob_bundle,
            &bob_secrets,
            &alice.x_public,
            &alice_ephemeral,
            Some(kyber_ciphertext),
        )
        .await
        .expect("bob hybrid X3DH respond");
    alice_sessions
        .complete_session_init("bob-device", &bob_ratchet_public)
        .await
        .expect("alice ratchet initialization");

    let decrypted = bob_sessions
        .decrypt("alice-device", aad, &sealed)
        .await
        .expect("bob decrypt");
    assert_eq!(decrypted, plaintext);

    let reply = b"ack alice: bidirectional ratchet works";
    let sealed_reply = bob_sessions
        .encrypt("alice-device", reply, aad)
        .await
        .expect("bob encrypt");
    assert_eq!(sealed_reply.first(), Some(&0x43));
    let decrypted_reply = alice_sessions
        .decrypt("bob-device", aad, &sealed_reply)
        .await
        .expect("alice decrypt");
    assert_eq!(decrypted_reply, reply);
}
