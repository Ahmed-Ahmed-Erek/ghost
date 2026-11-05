#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use core_crypto::identity::{HybridKyberKeyPair, HybridKyberPublicKey};
use core_crypto::x3dh::{initiate_hybrid_x3dh, respond_hybrid_x3dh};
use libfuzzer_sys::fuzz_target;

#[derive(Debug, Arbitrary)]
struct X3DHFuzzInput {
    pub alice_identity_secret: Vec<u8>,
    pub alice_ephemeral_secret: Vec<u8>,
    pub bob_identity_public: Vec<u8>,
    pub bob_signed_prekey_public: Vec<u8>,
    pub bob_onetime_prekey_public: Option<Vec<u8>>,
    pub bob_kyber_public: Vec<u8>,
    pub bob_identity_secret: Vec<u8>,
    pub bob_signed_prekey_secret: Vec<u8>,
    pub bob_onetime_prekey_secret: Option<Vec<u8>>,
}

fn to_fixed_32(v: &[u8]) -> Option<[u8; 32]> {
    v.get(..32).and_then(|s| <[u8; 32]>::try_from(s).ok())
}

fn to_fixed_32_opt(v: &Option<Vec<u8>>) -> Option<[u8; 32]> {
    v.as_ref()
        .and_then(|bytes| bytes.get(..32))
        .and_then(|s| <[u8; 32]>::try_from(s).ok())
}

fuzz_target!(|raw_bytes: &[u8]| {
    let mut unstructured = Unstructured::new(raw_bytes);
    if let Ok(input) = X3DHFuzzInput::arbitrary(&mut unstructured) {
        let alice_id = to_fixed_32(&input.alice_identity_secret);
        let alice_eph = to_fixed_32(&input.alice_ephemeral_secret);
        let bob_id_pub = to_fixed_32(&input.bob_identity_public);
        let bob_spk_pub = to_fixed_32(&input.bob_signed_prekey_public);
        let bob_otp_pub = to_fixed_32_opt(&input.bob_onetime_prekey_public);
        let bob_id_sec = to_fixed_32(&input.bob_identity_secret);
        let bob_spk_sec = to_fixed_32(&input.bob_signed_prekey_secret);
        let bob_otp_sec = to_fixed_32_opt(&input.bob_onetime_prekey_secret);

        let bob_kyber_pub_obj = HybridKyberPublicKey::from_bytes(&input.bob_kyber_public).ok();

        let kyber_keypair = HybridKyberKeyPair::generate().ok();

        // Fuzz initiate path
        if let (
            Some(alice_id),
            Some(alice_eph),
            Some(bob_id_pub),
            Some(bob_spk_pub),
            Some(bob_kyber_pub_obj),
        ) = (
            alice_id,
            alice_eph,
            bob_id_pub,
            bob_spk_pub,
            bob_kyber_pub_obj.as_ref(),
        ) {
            if let Ok(bob_kyber_bytes) = bob_kyber_pub_obj.as_bytes() {
                let _ = initiate_hybrid_x3dh(
                    &alice_id,
                    &alice_eph,
                    &bob_id_pub,
                    &bob_spk_pub,
                    bob_otp_pub.as_ref(),
                    &bob_kyber_bytes,
                );
            }
        }

        // Fuzz respond path
        if let (
            Some(bob_id_sec),
            Some(bob_spk_sec),
            Some(alice_id_pub),
            Some(alice_eph_pub),
            Some(kyber_keypair),
            Some(bob_kyber_pub_obj),
        ) = (
            bob_id_sec,
            bob_spk_sec,
            bob_id_pub,
            alice_eph,
            kyber_keypair,
            bob_kyber_pub_obj.as_ref(),
        ) {
            // Need a ciphertext from initiate to test respond
            if let Some(alice_id) = alice_id {
                if let Ok(bob_kyber_bytes) = bob_kyber_pub_obj.as_bytes() {
                    if let Ok((_, ciphertext)) = initiate_hybrid_x3dh(
                        &alice_id,
                        &alice_eph.unwrap_or([0u8; 32]),
                        &bob_id_pub.unwrap_or([0u8; 32]),
                        &bob_spk_pub.unwrap_or([0u8; 32]),
                        bob_otp_pub.as_ref(),
                        &bob_kyber_bytes,
                    ) {
                        let _ = respond_hybrid_x3dh(
                            &bob_id_sec,
                            &bob_spk_sec,
                            bob_otp_sec.as_ref(),
                            &alice_id_pub,
                            &alice_eph_pub,
                            &kyber_keypair,
                            &ciphertext,
                        );
                    }
                }
            }
        }
    }
});
