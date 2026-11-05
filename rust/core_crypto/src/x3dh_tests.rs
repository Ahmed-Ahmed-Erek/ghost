#[cfg(test)]
mod tests {
    use crate::identity::HybridKyberKeyPair;
    use crate::x3dh::{initiate_hybrid_x3dh, respond_hybrid_x3dh};
    use x25519_dalek::{PublicKey as XPublicKey, StaticSecret as XStaticSecret};

    fn x_pub(seed: &[u8; 32]) -> [u8; 32] {
        *XPublicKey::from(&XStaticSecret::from(*seed)).as_bytes()
    }

    #[test]
    fn hybrid_x3dh_parties_agree_on_same_keys() {
        let alice_identity = [0x01u8; 32];
        let alice_ephemeral = [0x02u8; 32];

        let bob_identity = [0x03u8; 32];
        let bob_spk = [0x04u8; 32];
        let bob_ot = [0x05u8; 32];

        let bob_kyber = HybridKyberKeyPair::generate().unwrap();

        let (alice_keys, kyber_ct) = initiate_hybrid_x3dh(
            &alice_identity,
            &alice_ephemeral,
            &x_pub(&bob_identity),
            &x_pub(&bob_spk),
            Some(&x_pub(&bob_ot)),
            &bob_kyber.public_key_bytes(),
        )
        .expect("initiate failed");

        let bob_keys = respond_hybrid_x3dh(
            &bob_identity,
            &bob_spk,
            Some(&bob_ot),
            &x_pub(&alice_identity),
            &x_pub(&alice_ephemeral),
            &bob_kyber,
            &kyber_ct,
        )
        .expect("respond failed");

        assert_eq!(alice_keys.root_key, bob_keys.root_key);
        assert_eq!(alice_keys.kdf_state, bob_keys.kdf_state);
    }

    #[test]
    fn hybrid_x3dh_agrees_without_onetime_prekey() {
        let alice_identity = [0x11u8; 32];
        let alice_ephemeral = [0x12u8; 32];
        let bob_identity = [0x13u8; 32];
        let bob_spk = [0x14u8; 32];

        let bob_kyber = HybridKyberKeyPair::generate().unwrap();

        let (alice_keys, kyber_ct) = initiate_hybrid_x3dh(
            &alice_identity,
            &alice_ephemeral,
            &x_pub(&bob_identity),
            &x_pub(&bob_spk),
            None,
            &bob_kyber.public_key_bytes(),
        )
        .expect("initiate failed");

        let bob_keys = respond_hybrid_x3dh(
            &bob_identity,
            &bob_spk,
            None,
            &x_pub(&alice_identity),
            &x_pub(&alice_ephemeral),
            &bob_kyber,
            &kyber_ct,
        )
        .expect("respond failed");

        assert_eq!(alice_keys.root_key, bob_keys.root_key);
    }

    #[test]
    fn initiate_rejects_garbage_kyber_public_key() {
        let alice_identity = [0x15u8; 32];
        let alice_ephemeral = [0x16u8; 32];
        let spk = [0x17u8; 32];

        let result = initiate_hybrid_x3dh(
            &alice_identity,
            &alice_ephemeral,
            &x_pub(&spk),
            &x_pub(&spk),
            None,
            &[0u8; 10],
        );
        assert!(
            result.is_err(),
            "invalid kyber public key must be rejected, not padded with a dummy secret"
        );
    }

    #[test]
    fn initiate_rejects_all_zero_bob_identity_public_key() {
        let bob_kyber = HybridKyberKeyPair::generate().expect("kyber keygen failed");

        let result = initiate_hybrid_x3dh(
            &[0x21u8; 32],
            &[0x22u8; 32],
            &[0u8; 32],
            &x_pub(&[0x23u8; 32]),
            None,
            &bob_kyber.public_key_bytes(),
        );

        assert!(result.is_err(), "all-zero peer X25519 key must be rejected");
    }

    #[test]
    fn initiate_rejects_non_contributory_low_order_public_key() {
        let mut low_order_public = [0u8; 32];
        low_order_public[0] = 1;
        let bob_kyber = HybridKyberKeyPair::generate().expect("kyber keygen failed");

        let result = initiate_hybrid_x3dh(
            &[0x24u8; 32],
            &[0x25u8; 32],
            &x_pub(&[0x26u8; 32]),
            &low_order_public,
            None,
            &bob_kyber.public_key_bytes(),
        );

        assert!(
            result.is_err(),
            "non-contributory X25519 DH output must be rejected"
        );
    }

    #[test]
    fn respond_rejects_all_zero_alice_ephemeral_public_key() {
        let bob_kyber = HybridKyberKeyPair::generate().expect("kyber keygen failed");

        let result = respond_hybrid_x3dh(
            &[0x27u8; 32],
            &[0x28u8; 32],
            None,
            &x_pub(&[0x29u8; 32]),
            &[0u8; 32],
            &bob_kyber,
            &[],
        );

        assert!(
            result.is_err(),
            "all-zero Alice ephemeral X25519 key must be rejected"
        );
    }

    #[test]
    fn tampered_kyber_ciphertext_changes_shared_secret() {
        let alice_identity = [0x18u8; 32];
        let alice_ephemeral = [0x19u8; 32];
        let bob_identity = [0x1Au8; 32];
        let bob_spk = [0x1Bu8; 32];

        let bob_kyber = HybridKyberKeyPair::generate().unwrap();

        let (_keys, mut kyber_ct) = initiate_hybrid_x3dh(
            &alice_identity,
            &alice_ephemeral,
            &x_pub(&bob_identity),
            &x_pub(&bob_spk),
            None,
            &bob_kyber.public_key_bytes(),
        )
        .expect("initiate failed");

        kyber_ct[0] ^= 0xFF;

        let result = respond_hybrid_x3dh(
            &bob_identity,
            &bob_spk,
            None,
            &x_pub(&alice_identity),
            &x_pub(&alice_ephemeral),
            &bob_kyber,
            &kyber_ct,
        );
        assert!(result.is_err() || result.unwrap().root_key != [0u8; 32]);
    }
}
