#[cfg(test)]
#[allow(clippy::module_inception)]
mod tests {
    use crate::crypto::generate_prekey_bundle_with_secrets_wrapper;
    use crate::crypto::IdentityKeypair;
    use crate::session::SessionManager;
    use core_crypto::identity::HybridKyberKeyPair;
    use core_crypto::ratchet::DoubleRatchet;
    use core_crypto::x3dh::{initiate_hybrid_x3dh, respond_hybrid_x3dh, verify_prekey_bundle};
    use rand::RngCore;
    use std::sync::Arc;
    use x25519_dalek::{PublicKey, StaticSecret};
    use zeroize::Zeroize;

    fn initialize_session_test_db() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        crate::db::test_init_db(
            directory
                .path()
                .join("sessions.db")
                .to_string_lossy()
                .to_string(),
        );
        directory
    }

    fn paired_core(root: [u8; 32]) -> (DoubleRatchet, DoubleRatchet) {
        let bob = DoubleRatchet::new(root, false, None).unwrap();
        let bob_pub = bob.d_h_pub.to_bytes();
        let alice = DoubleRatchet::new(root, true, Some(bob_pub)).unwrap();
        (alice, bob)
    }

    #[test]
    fn mailbox_pairwise_slot_is_equal_for_both_x25519_endpoints() {
        let alice_private = [3u8; 32];
        let bob_private = [9u8; 32];
        let alice_secret = StaticSecret::from(alice_private);
        let bob_secret = StaticSecret::from(bob_private);
        let alice_public = PublicKey::from(&alice_secret);
        let bob_public = PublicKey::from(&bob_secret);

        let alice_shared =
            crate::crypto::x25519_shared_secret(&alice_private, bob_public.as_bytes()).unwrap();
        let bob_shared =
            crate::crypto::x25519_shared_secret(&bob_private, alice_public.as_bytes()).unwrap();
        assert_eq!(alice_shared, bob_shared);

        let alice_slot = p2p_network::mailbox::derive_mailbox_slot_default(&alice_shared).unwrap();
        let bob_slot = p2p_network::mailbox::derive_mailbox_slot_default(&bob_shared).unwrap();
        assert_eq!(alice_slot, bob_slot);
    }

    #[test]
    fn test_identity_generation() {
        let id = IdentityKeypair::new().unwrap();
        assert_eq!(id.ed_private.len(), 32);
        assert_eq!(id.x_public.len(), 32);
        assert_eq!(
            id.kyber_public.len(),
            crate::crypto::kyber::KYBER768_PUBLIC_KEY_BYTES
        );
        assert_eq!(id.ml_dsa_seed.len(), 32);
        assert_eq!(
            id.ml_dsa_public.len(),
            core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES
        );
        let kyber = HybridKyberKeyPair::from_bytes(&id.kyber_public, &id.kyber_private).unwrap();
        kyber.verify_consistency().unwrap();
    }

    #[test]
    fn ml_dsa_identity_is_independent_and_signs_verifiable_messages() {
        let first = IdentityKeypair::new().unwrap();
        let second = IdentityKeypair::new().unwrap();
        assert_ne!(first.ml_dsa_seed, second.ml_dsa_seed);
        assert_ne!(first.ml_dsa_public, second.ml_dsa_public);

        let seed: [u8; 32] = first.ml_dsa_seed.as_slice().try_into().unwrap();
        let key = core_crypto::MlDsaIdentityKeypair::from_seed(&seed).unwrap();
        let message = b"ghost:identity-test:v1";
        let signature = key.sign(message);
        core_crypto::MlDsaIdentityKeypair::verify(&first.ml_dsa_public, message, &signature)
            .unwrap();
        assert!(core_crypto::MlDsaIdentityKeypair::verify(
            &first.ml_dsa_public,
            b"altered",
            &signature
        )
        .is_err());
    }

    #[test]
    fn mnemonic_restore_recreates_classical_and_ml_dsa_keys_but_not_mlkem() {
        let seed = vec![53u8; 64];
        let first = crate::crypto::identity_from_seed(seed.clone()).unwrap();
        let restored = crate::crypto::identity_from_seed(seed).unwrap();
        let wrong_seed = crate::crypto::identity_from_seed(vec![54u8; 64]).unwrap();

        assert_eq!(first.ed_private, restored.ed_private);
        assert_eq!(first.ed_public, restored.ed_public);
        assert_eq!(first.x_private, restored.x_private);
        assert_eq!(first.x_public, restored.x_public);
        assert_eq!(first.ml_dsa_seed, restored.ml_dsa_seed);
        assert_eq!(first.ml_dsa_public, restored.ml_dsa_public);
        assert_ne!(first.kyber_public, restored.kyber_public);
        assert_ne!(first.ed_public, wrong_seed.ed_public);
        assert_ne!(first.x_public, wrong_seed.x_public);

        let first_kem =
            HybridKyberKeyPair::from_bytes(&first.kyber_public, &first.kyber_private).unwrap();
        let restored_kem =
            HybridKyberKeyPair::from_bytes(&restored.kyber_public, &restored.kyber_private)
                .unwrap();
        first_kem.verify_consistency().unwrap();
        restored_kem.verify_consistency().unwrap();
        let (first_secret, ciphertext) = first_kem.encapsulate().unwrap();
        assert_ne!(
            first_secret,
            restored_kem.decapsulate(&ciphertext).unwrap(),
            "mnemonic-only restore creates a different ML-KEM identity"
        );
    }

    #[test]
    fn mlkem_keypair_bytes_restore_and_reject_corruption() {
        let identity = IdentityKeypair::new().unwrap();
        let restored =
            HybridKyberKeyPair::from_bytes(&identity.kyber_public, &identity.kyber_private)
                .unwrap();

        assert_eq!(restored.public_key_bytes(), identity.kyber_public);
        let mut restored_secret = restored.secret_key_bytes().unwrap();
        assert_eq!(restored_secret, identity.kyber_private);
        restored_secret.zeroize();
        let (shared_secret, ciphertext) = restored.encapsulate().unwrap();
        assert_eq!(restored.decapsulate(&ciphertext).unwrap(), shared_secret);

        let mut corrupted_secret = identity.kyber_private.clone();
        let secret_middle = corrupted_secret.len() / 2;
        corrupted_secret[secret_middle] ^= 0x01;
        assert!(HybridKyberKeyPair::from_bytes(&identity.kyber_public, &corrupted_secret).is_err());

        let mut mismatched_public = identity.kyber_public.clone();
        mismatched_public[0] ^= 0x01;
        assert!(
            HybridKyberKeyPair::from_bytes(&mismatched_public, &identity.kyber_private).is_err()
        );
    }

    #[test]
    fn test_sign_verify() {
        let id = IdentityKeypair::new().unwrap();
        let msg = b"test message";
        let sig = id.sign(msg).unwrap();
        assert!(id.verify(msg, &sig).is_ok());
        assert!(id.verify(b"modified message", &sig).is_err());
    }

    #[test]
    fn test_authenticated_encryption_rejects_tampering_and_wrong_key() {
        let key = [7u8; 32];
        let wrong_key = [8u8; 32];
        let plaintext = b"secret message";

        let encrypted = crate::crypto::encrypt_payload(&key, plaintext, b"header").unwrap();
        let decrypted = crate::crypto::decrypt_payload(
            &key,
            &encrypted.nonce,
            &encrypted.ciphertext,
            b"header",
        )
        .unwrap();
        assert_eq!(decrypted, plaintext);

        assert!(crate::crypto::decrypt_payload(
            &wrong_key,
            &encrypted.nonce,
            &encrypted.ciphertext,
            b"header",
        )
        .is_err());

        let mut tampered_ciphertext = encrypted.ciphertext.clone();
        tampered_ciphertext[0] ^= 1;
        assert!(crate::crypto::decrypt_payload(
            &key,
            &encrypted.nonce,
            &tampered_ciphertext,
            b"header",
        )
        .is_err());

        assert!(crate::crypto::decrypt_payload(
            &key,
            &encrypted.nonce,
            &encrypted.ciphertext,
            b"changed header",
        )
        .is_err());
    }

    #[test]
    fn test_directional_ratchet_chains_are_complementary() {
        // asymmetric step (Signal-style). Bob is created first so Alice can
        // bind her send chain to his advertised DH key.
        let (mut alice, mut bob) = paired_core([42u8; 32]);
        let alice_pub = alice.d_h_pub.to_bytes();

        let (blob, n, pn) = alice.encrypt(b"directional", b"aad").unwrap();
        assert_eq!((n, pn), (0, 0));
        assert_eq!(
            bob.decrypt(&blob, &alice_pub, n, pn, b"aad").unwrap(),
            b"directional"
        );
        // A fresh ratchet with an unrelated DH key cannot decrypt: the DH
        // into the root key differs, so the message key differs.
        let (wrong_alice, _) = paired_core([99u8; 32]);
        let wrong_pub = wrong_alice.d_h_pub.to_bytes();
        assert!(bob.decrypt(&blob, &wrong_pub, n, pn, b"aad").is_err());
        let _ = wrong_alice;
    }

    #[test]
    fn test_x3dh_agreement() {
        let alice = IdentityKeypair::new().unwrap();
        let bob = IdentityKeypair::new().unwrap();

        let (bob_bundle, bob_secrets) = generate_prekey_bundle_with_secrets_wrapper(&bob).unwrap();
        let alice_x_sec: [u8; 32] = alice.x_private.as_slice().try_into().unwrap();
        let mut eph_sec = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut eph_sec);
        let (shared_alice, kyber_ciphertext) = initiate_hybrid_x3dh(
            &alice_x_sec,
            &eph_sec,
            &bob_bundle.identity_x25519_pk.as_slice().try_into().unwrap(),
            &bob_bundle.signed_prekey.as_slice().try_into().unwrap(),
            bob_bundle
                .one_time_prekey
                .as_ref()
                .map(|v| v.as_slice().try_into().unwrap()),
            bob_bundle.kyber_pk.as_ref().unwrap(),
        )
        .unwrap();
        let bob_x_sec: [u8; 32] = bob.x_private.as_slice().try_into().unwrap();
        let bob_spk_sec: [u8; 32] = bob_secrets
            .signed_prekey_secret
            .as_slice()
            .try_into()
            .unwrap();
        let bob_otp_sec: Option<[u8; 32]> = bob_secrets
            .one_time_prekey_secret
            .as_ref()
            .map(|v| v.as_slice().try_into().unwrap());
        let bob_kyber_keypair =
            HybridKyberKeyPair::from_bytes(&bob.kyber_public, &bob.kyber_private)
                .map_err(|_| anyhow::anyhow!("Failed to create Kyber keypair"))
                .unwrap();
        let alice_ephemeral_pub: [u8; 32] =
            *x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(eph_sec)).as_bytes();
        let shared_bob = respond_hybrid_x3dh(
            &bob_x_sec,
            &bob_spk_sec,
            bob_otp_sec.as_ref(),
            &alice.x_public.as_slice().try_into().unwrap(),
            &alice_ephemeral_pub,
            &bob_kyber_keypair,
            &kyber_ciphertext,
        )
        .unwrap();

        assert_eq!(shared_alice.root_key, shared_bob.root_key);
    }

    #[test]
    fn test_x3dh_rejects_modified_signed_prekey() {
        let identity = IdentityKeypair::new().unwrap();
        let (mut bundle, _) = generate_prekey_bundle_with_secrets_wrapper(&identity).unwrap();
        bundle.signed_prekey[0] ^= 1;
        assert!(verify_prekey_bundle(&bundle).is_err());
    }

    #[test]
    fn test_x3dh_rejects_modified_kyber_public_key() {
        let identity = IdentityKeypair::new().unwrap();
        let (mut bundle, _) = generate_prekey_bundle_with_secrets_wrapper(&identity).unwrap();
        bundle.kyber_pk.as_mut().unwrap()[0] ^= 1;
        assert!(verify_prekey_bundle(&bundle).is_err());
    }

    #[test]
    fn test_x3dh_rejects_ed25519_as_x25519_identity_key() {
        let identity = IdentityKeypair::new().unwrap();
        let (mut bundle, _) = generate_prekey_bundle_with_secrets_wrapper(&identity).unwrap();
        bundle.identity_x25519_pk = identity.ed_public.clone();
        assert!(verify_prekey_bundle(&bundle).is_err());
    }

    #[tokio::test]
    async fn test_session_encrypt_decrypt() {
        let _db_directory = initialize_session_test_db();
        let alice = IdentityKeypair::new().unwrap();
        let bob = IdentityKeypair::new().unwrap();
        let alice_sm = Arc::new(SessionManager::new(alice.clone()));
        let bob_sm = Arc::new(SessionManager::new(bob.clone()));

        let (bob_bundle, bob_secrets) = generate_prekey_bundle_with_secrets_wrapper(&bob).unwrap();
        alice_sm
            .create_outbound("bob", bob_bundle.clone())
            .await
            .unwrap();
        let ephemeral_public = alice_sm
            .ephemeral_public("bob")
            .await
            .expect("outbound session missing");
        let kyber_ct = alice_sm
            .sending_kyber_ciphertext("bob")
            .await
            .expect("outbound Kyber ciphertext missing");
        let bob_ratchet_public = bob_sm
            .process_incoming_authenticated(
                "alice",
                bob_bundle.clone(),
                &bob_secrets,
                &alice.x_public,
                &ephemeral_public,
                Some(kyber_ct),
            )
            .await
            .unwrap();
        alice_sm
            .complete_session_init("bob", &bob_ratchet_public)
            .await
            .unwrap();
        let sealed = alice_sm.encrypt("bob", b"hello", &[]).await.unwrap();
        let pt = bob_sm.decrypt("alice", &[], &sealed).await.unwrap();
        assert_eq!(pt, b"hello");
        assert!(bob_sm
            .process_incoming_authenticated(
                "alice-replay",
                bob_bundle,
                &bob_secrets,
                &alice.x_public,
                &ephemeral_public,
                Some(alice_sm.sending_kyber_ciphertext("bob").await.unwrap()),
            )
            .await
            .is_err());
    }

    #[test]
    fn test_double_ratchet_out_of_order_delivery_uses_skipped_keys() {
        let (mut alice, mut bob) = paired_core([9u8; 32]);
        let alice_pub = alice.d_h_pub.to_bytes();

        let (blob0, n0, pn0) = alice.encrypt(b"first", b"aad").unwrap();
        let (blob1, n1, pn1) = alice.encrypt(b"second", b"aad").unwrap();
        let (blob2, n2, pn2) = alice.encrypt(b"third", b"aad").unwrap();
        assert_eq!((n0, n1, n2), (0, 1, 2));

        // Third message arrives first: keys for messages 0 and 1 are cached.
        assert_eq!(
            bob.decrypt(&blob2, &alice_pub, n2, pn2, b"aad").unwrap(),
            b"third"
        );
        assert_eq!(bob.skipped_message_keys.len(), 2);

        // The delayed messages must decrypt from the cache.
        assert_eq!(
            bob.decrypt(&blob0, &alice_pub, n0, pn0, b"aad").unwrap(),
            b"first"
        );
        assert_eq!(
            bob.decrypt(&blob1, &alice_pub, n1, pn1, b"aad").unwrap(),
            b"second"
        );
        assert!(bob.skipped_message_keys.is_empty());

        // Replays are rejected.
        assert!(bob.decrypt(&blob0, &alice_pub, n0, pn0, b"aad").is_err());
    }

    #[tokio::test]
    async fn test_session_manager_delivers_out_of_order_messages() {
        let _db_directory = initialize_session_test_db();
        let alice = IdentityKeypair::new().unwrap();
        let bob = IdentityKeypair::new().unwrap();
        let alice_sm = Arc::new(SessionManager::new(alice.clone()));
        let bob_sm = Arc::new(SessionManager::new(bob.clone()));

        let (bob_bundle, bob_secrets) = generate_prekey_bundle_with_secrets_wrapper(&bob).unwrap();
        alice_sm
            .create_outbound("bob", bob_bundle.clone())
            .await
            .unwrap();

        let ephemeral_public = alice_sm.ephemeral_public("bob").await.unwrap();
        let kyber_ct = alice_sm.sending_kyber_ciphertext("bob").await.unwrap();
        let bob_ratchet_public = bob_sm
            .process_incoming_authenticated(
                "alice",
                bob_bundle,
                &bob_secrets,
                &alice.x_public,
                &ephemeral_public,
                Some(kyber_ct),
            )
            .await
            .unwrap();
        alice_sm
            .complete_session_init("bob", &bob_ratchet_public)
            .await
            .unwrap();

        let sealed0 = alice_sm.encrypt("bob", b"m0", &[]).await.unwrap();
        let sealed1 = alice_sm.encrypt("bob", b"m1", &[]).await.unwrap();
        let sealed2 = alice_sm.encrypt("bob", b"m2", &[]).await.unwrap();

        // Deliver out of order: 2, then the delayed 0 and 1.
        assert_eq!(bob_sm.decrypt("alice", &[], &sealed2).await.unwrap(), b"m2");
        assert_eq!(bob_sm.decrypt("alice", &[], &sealed0).await.unwrap(), b"m0");
        assert_eq!(bob_sm.decrypt("alice", &[], &sealed1).await.unwrap(), b"m1");
    }
}
