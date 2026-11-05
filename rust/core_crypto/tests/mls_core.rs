use core_crypto::mls::{verify_mls_identity_credential, MlsGroup, MlsIdentity, MLS_CIPHERSUITE};
use ed25519_dalek::SigningKey;
use openmls::{
    key_packages::KeyPackageIn,
    prelude::{tls_codec::Deserialize, ProtocolVersion, SignatureScheme},
};
use openmls_rust_crypto::OpenMlsRustCrypto;
use openmls_traits::OpenMlsProvider;
use sha2::{Digest, Sha256};

fn test_identity(
    label: &[u8],
    provider: &impl OpenMlsProvider,
) -> Result<(MlsIdentity, Vec<u8>), Box<dyn std::error::Error>> {
    let mut ed_input = b"ghost:mls-test-ed25519:v1".to_vec();
    ed_input.extend_from_slice(label);
    let ed_seed: [u8; 32] = Sha256::digest(ed_input).into();
    let ed_identity = SigningKey::from_bytes(&ed_seed)
        .verifying_key()
        .to_bytes()
        .to_vec();

    let mut pq_input = b"ghost:mls-test-ml-dsa-65:v1".to_vec();
    pq_input.extend_from_slice(label);
    let pq_seed: [u8; 32] = Sha256::digest(pq_input).into();
    let identity = MlsIdentity::from_hybrid_seed(&ed_identity, &ed_seed, &pq_seed, 1, provider)?;
    Ok((identity, ed_identity))
}

#[test]
fn hybrid_mls_membership_and_application_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
    let alice_provider = OpenMlsRustCrypto::default();
    let bob_provider = OpenMlsRustCrypto::default();
    let (alice_identity, _) = test_identity(b"alice", &alice_provider)?;
    let (bob_identity, bob_id) = test_identity(b"bob", &bob_provider)?;

    let mut alice = MlsGroup::create(b"group-1", alice_identity, &alice_provider)?;
    let bob_key_package = MlsGroup::create_key_package(&bob_identity, &bob_provider)?;
    let commit = alice.add_member(&bob_key_package.0, &bob_id, &alice_provider)?;
    let welcome = commit
        .welcome
        .ok_or("adding a member must return a Welcome message")?;
    let mut bob = MlsGroup::join(&welcome.0, None, bob_identity, &bob_provider)?;

    let aad = b"room:group-1";
    let ciphertext = alice.encrypt(b"hello from Alice", aad, &alice_provider)?;
    assert_eq!(
        bob.decrypt(&ciphertext.0, aad, &bob_provider)?,
        b"hello from Alice"
    );
    let ciphertext = bob.encrypt(b"hello from Bob", aad, &bob_provider)?;
    assert_eq!(
        alice.decrypt(&ciphertext.0, aad, &alice_provider)?,
        b"hello from Bob"
    );
    assert_eq!(alice.epoch(), bob.epoch());
    Ok(())
}

#[test]
fn mls_application_aad_is_authenticated() -> Result<(), Box<dyn std::error::Error>> {
    let alice_provider = OpenMlsRustCrypto::default();
    let bob_provider = OpenMlsRustCrypto::default();
    let (alice_identity, _) = test_identity(b"alice-aad", &alice_provider)?;
    let (bob_identity, bob_id) = test_identity(b"bob-aad", &bob_provider)?;
    let mut alice = MlsGroup::create(b"group-aad", alice_identity, &alice_provider)?;
    let bob_key_package = MlsGroup::create_key_package(&bob_identity, &bob_provider)?;
    let commit = alice.add_member(&bob_key_package.0, &bob_id, &alice_provider)?;
    let welcome = commit
        .welcome
        .ok_or("adding a member must return a Welcome message")?;
    let mut bob = MlsGroup::join(&welcome.0, None, bob_identity, &bob_provider)?;
    let ciphertext = alice.encrypt(b"discarded", b"expected-aad", &alice_provider)?;

    assert!(bob
        .decrypt(&ciphertext.0, b"incorrect-aad", &bob_provider)
        .is_err());
    let ciphertext = alice.encrypt(b"payload", b"expected-aad", &alice_provider)?;
    assert_eq!(
        bob.decrypt(&ciphertext.0, b"expected-aad", &bob_provider)?,
        b"payload"
    );
    Ok(())
}

#[test]
fn three_members_join_and_exchange_messages() -> Result<(), Box<dyn std::error::Error>> {
    let alice_provider = OpenMlsRustCrypto::default();
    let bob_provider = OpenMlsRustCrypto::default();
    let charlie_provider = OpenMlsRustCrypto::default();
    let (alice_identity, _) = test_identity(b"alice-three", &alice_provider)?;
    let (bob_identity, bob_id) = test_identity(b"bob-three", &bob_provider)?;
    let (charlie_identity, charlie_id) = test_identity(b"charlie-three", &charlie_provider)?;
    let mut alice = MlsGroup::create(b"group-3", alice_identity, &alice_provider)?;

    let bob_key_package = MlsGroup::create_key_package(&bob_identity, &bob_provider)?;
    let bob_welcome = alice
        .add_member(&bob_key_package.0, &bob_id, &alice_provider)?
        .welcome
        .ok_or("Bob's add operation must return a Welcome")?;
    let mut bob = MlsGroup::join(&bob_welcome.0, None, bob_identity, &bob_provider)?;

    let charlie_key_package = MlsGroup::create_key_package(&charlie_identity, &charlie_provider)?;
    let charlie_add = alice.add_member(&charlie_key_package.0, &charlie_id, &alice_provider)?;
    bob.process_commit(&charlie_add.commit.0, &bob_provider)?;
    let charlie_welcome = charlie_add
        .welcome
        .ok_or("Charlie's add operation must return a Welcome")?;
    let mut charlie = MlsGroup::join(
        &charlie_welcome.0,
        None,
        charlie_identity,
        &charlie_provider,
    )?;

    let aad = b"group:group-3";
    let message = alice.encrypt(b"MLS broadcast", aad, &alice_provider)?;
    assert_eq!(
        bob.decrypt(&message.0, aad, &bob_provider)?,
        b"MLS broadcast"
    );
    assert_eq!(
        charlie.decrypt(&message.0, aad, &charlie_provider)?,
        b"MLS broadcast"
    );
    assert_eq!(alice.epoch(), bob.epoch());
    assert_eq!(bob.epoch(), charlie.epoch());
    Ok(())
}

#[test]
fn out_of_order_commits_are_rejected_until_prior_epoch_is_applied(
) -> Result<(), Box<dyn std::error::Error>> {
    let alice_provider = OpenMlsRustCrypto::default();
    let bob_provider = OpenMlsRustCrypto::default();
    let charlie_provider = OpenMlsRustCrypto::default();
    let (alice_identity, _) = test_identity(b"alice-order", &alice_provider)?;
    let (bob_identity, bob_id) = test_identity(b"bob-order", &bob_provider)?;
    let (charlie_identity, charlie_id) = test_identity(b"charlie-order", &charlie_provider)?;
    let mut alice = MlsGroup::create(b"group-order", alice_identity, &alice_provider)?;

    let bob_key_package = MlsGroup::create_key_package(&bob_identity, &bob_provider)?;
    let bob_welcome = alice
        .add_member(&bob_key_package.0, &bob_id, &alice_provider)?
        .welcome
        .ok_or("Bob's add operation must return a Welcome")?;
    let mut bob = MlsGroup::join(&bob_welcome.0, None, bob_identity, &bob_provider)?;

    let update_commit = alice.self_update(&alice_provider)?;
    let charlie_key_package = MlsGroup::create_key_package(&charlie_identity, &charlie_provider)?;
    let charlie_add = alice.add_member(&charlie_key_package.0, &charlie_id, &alice_provider)?;
    assert!(bob
        .process_commit(&charlie_add.commit.0, &bob_provider)
        .is_err());
    bob.process_commit(&update_commit.0, &bob_provider)?;
    bob.process_commit(&charlie_add.commit.0, &bob_provider)?;
    assert_eq!(alice.epoch(), bob.epoch());
    Ok(())
}

#[test]
fn removed_member_cannot_decrypt_new_epoch_messages() -> Result<(), Box<dyn std::error::Error>> {
    let alice_provider = OpenMlsRustCrypto::default();
    let bob_provider = OpenMlsRustCrypto::default();
    let (alice_identity, _) = test_identity(b"alice-remove", &alice_provider)?;
    let (bob_identity, bob_id) = test_identity(b"bob-remove", &bob_provider)?;
    let mut alice = MlsGroup::create(b"group-remove", alice_identity, &alice_provider)?;
    let bob_key_package = MlsGroup::create_key_package(&bob_identity, &bob_provider)?;
    let bob_welcome = alice
        .add_member(&bob_key_package.0, &bob_id, &alice_provider)?
        .welcome
        .ok_or("Bob's add operation must return a Welcome")?;
    let mut bob = MlsGroup::join(&bob_welcome.0, None, bob_identity, &bob_provider)?;
    alice.remove_member(1, &alice_provider)?;
    let message = alice.encrypt(b"after removal", b"group-remove", &alice_provider)?;
    assert!(bob
        .decrypt(&message.0, b"group-remove", &bob_provider)
        .is_err());
    Ok(())
}

#[test]
#[allow(deprecated)]
fn ml_dsa_identity_binding_rejects_tampering_and_ed25519_only(
) -> Result<(), Box<dyn std::error::Error>> {
    let provider = OpenMlsRustCrypto::default();
    let (identity, stable_id) = test_identity(b"binding", &provider)?;
    assert_eq!(
        MLS_CIPHERSUITE.signature_algorithm(),
        SignatureScheme::MLDSA65
    );
    assert_eq!(
        verify_mls_identity_credential(
            identity.credential_bytes(),
            Some(&stable_id),
            Some(identity.public_key())
        )?
        .ed25519_identity,
        stable_id
    );

    let mut tampered = identity.credential_bytes().to_vec();
    let payload_index = 8 + 1 + 8 + 32;
    tampered[payload_index + 4] ^= 0x80;
    assert!(verify_mls_identity_credential(&tampered, Some(&stable_id), None).is_err());
    assert!(verify_mls_identity_credential(&[0xAA; 64], Some(&stable_id), None).is_err());
    assert!(MlsIdentity::new(stable_id, &provider).is_err());
    Ok(())
}

#[test]
fn key_package_rejects_wrong_expected_identity() -> Result<(), Box<dyn std::error::Error>> {
    let alice_provider = OpenMlsRustCrypto::default();
    let bob_provider = OpenMlsRustCrypto::default();
    let (alice_identity, _) = test_identity(b"alice-wrong-id", &alice_provider)?;
    let (bob_identity, _) = test_identity(b"bob-wrong-id", &bob_provider)?;
    let mut alice = MlsGroup::create(b"group-wrong-id", alice_identity, &alice_provider)?;
    let key_package = MlsGroup::create_key_package(&bob_identity, &bob_provider)?;
    assert!(alice
        .add_member(&key_package.0, &[0xA5; 32], &alice_provider)
        .is_err());
    Ok(())
}

#[test]
fn key_package_uses_ml_dsa_65_mls_suite() -> Result<(), Box<dyn std::error::Error>> {
    let provider = OpenMlsRustCrypto::default();
    let (identity, _) = test_identity(b"key-package", &provider)?;
    let encoded = MlsGroup::create_key_package(&identity, &provider)?;
    let key_package = KeyPackageIn::tls_deserialize(&mut encoded.0.as_slice())?
        .validate(provider.crypto(), ProtocolVersion::Mls10)?;
    assert_eq!(key_package.ciphersuite(), MLS_CIPHERSUITE);
    assert_eq!(
        MLS_CIPHERSUITE.signature_algorithm(),
        SignatureScheme::MLDSA65
    );
    Ok(())
}

#[test]
fn identity_rotation_certificate_requires_contiguous_hybrid_authorization(
) -> Result<(), Box<dyn std::error::Error>> {
    let ed_identity = SigningKey::from_bytes(&[0x31; 32]);
    let previous_seed = [0x42; 32];
    let next_seed = [0x53; 32];
    let previous_key = core_crypto::MlDsaIdentityKeypair::from_seed(&previous_seed)?;
    let certificate = core_crypto::MlDsaIdentityKeypair::create_rotation_certificate(
        &ed_identity.to_bytes(),
        &previous_seed,
        &next_seed,
        7,
    )?;

    core_crypto::MlDsaIdentityKeypair::verify_key_rotation(
        &certificate,
        &previous_key.public_key_bytes(),
        &ed_identity.verifying_key().to_bytes(),
        7,
    )?;
    assert!(core_crypto::MlDsaIdentityKeypair::verify_key_rotation(
        &certificate,
        &previous_key.public_key_bytes(),
        &ed_identity.verifying_key().to_bytes(),
        6,
    )
    .is_err());

    let mut tampered = certificate;
    tampered.new_key_proof[0] ^= 0x80;
    assert!(core_crypto::MlDsaIdentityKeypair::verify_key_rotation(
        &tampered,
        &previous_key.public_key_bytes(),
        &ed_identity.verifying_key().to_bytes(),
        7,
    )
    .is_err());
    Ok(())
}
