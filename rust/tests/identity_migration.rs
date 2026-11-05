use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use ghost_sovereign_core::{db, sync};
use rand::rngs::OsRng;
use zeroize::Zeroizing;

#[test]
fn hybrid_pairing_qr_requires_device_id_to_match_identity() {
    let ed_key = SigningKey::generate(&mut OsRng);
    let ed_public = ed_key.verifying_key().to_bytes();
    let ed_public_b64 = URL_SAFE_NO_PAD.encode(ed_public);
    let mut pq_seed = Zeroizing::new([0u8; 32]);
    rand::RngCore::fill_bytes(&mut OsRng, &mut *pq_seed);
    let pq_key = core_crypto::MlDsaIdentityKeypair::from_seed(&pq_seed).unwrap();
    let pq_public_b64 = URL_SAFE_NO_PAD.encode(pq_key.public_key_bytes());
    let ephemeral_b64 = URL_SAFE_NO_PAD.encode([0x42; 32]);

    let valid = sync::generate_hybrid_ghost_link(
        sync::HybridGhostLinkIdentity {
            device_id: &ed_public_b64,
            ed_public_key: &ed_public_b64,
            ml_dsa_public_key: &pq_public_b64,
            ml_dsa_generation: 1,
            ephemeral_key: &ephemeral_b64,
            device_name: "test",
        },
        |message| Ok(ed_key.sign(message).to_bytes().to_vec()),
        |message| Ok(pq_key.sign(message)),
    )
    .unwrap();
    let parsed = sync::parse_ghost_link(&valid).unwrap();
    sync::verify_ghost_link(&parsed, false).unwrap();

    let mismatch = URL_SAFE_NO_PAD.encode([0x33; 32]);
    assert!(sync::generate_hybrid_ghost_link(
        sync::HybridGhostLinkIdentity {
            device_id: &mismatch,
            ed_public_key: &ed_public_b64,
            ml_dsa_public_key: &pq_public_b64,
            ml_dsa_generation: 1,
            ephemeral_key: &ephemeral_b64,
            device_name: "test",
        },
        |message| Ok(ed_key.sign(message).to_bytes().to_vec()),
        |message| Ok(pq_key.sign(message)),
    )
    .is_err());
}

#[test]
fn device_pairing_claims_reject_replay_and_expired_ids() {
    let directory = tempfile::tempdir().unwrap();
    db::db_init_with_key(
        directory
            .path()
            .join("identity-migration.db")
            .to_string_lossy()
            .to_string(),
        &[0x71; 32],
    )
    .unwrap();

    let pairing_id = uuid::Uuid::new_v4().to_string();
    let expires_at = chrono::Utc::now().timestamp_millis() + 60_000;
    db::claim_device_pairing_id(&pairing_id, expires_at).unwrap();
    assert!(db::claim_device_pairing_id(&pairing_id, expires_at).is_err());
    assert!(db::claim_device_pairing_id(
        &uuid::Uuid::new_v4().to_string(),
        chrono::Utc::now().timestamp_millis() - 1
    )
    .is_err());
}
