//! PR-1 tests for the Ghost PQ extension and KEM-DEM commit combiner.
//!
//! Reproduces the `docs/PQ_MLS_EXTENSION.md` §10 vectors from our own HKDF and
//! AES-256-GCM, then exercises the commit path (a)–(h).

use core_crypto::identity::{HybridKyberKeyPair, IdentityKeypair};
use core_crypto::mls::{
    commitment, derive_epoch_secret_final, derive_key_m, open_salt, pq_aad, seal_salt, GhostPqLeaf,
    PqCommit, PqEntry, PqRecipient, PqSecret, GHOST_PQ_COMMIT_TAG, GHOST_PQ_LEAF_EXTENSION_TYPE,
    MAX_PQ_COMMIT_TLV_BYTES, MAX_PQ_GROUP_SIZE, PQ_ENTRY_BYTES, PQ_LEAF_EXTENSION_BYTES,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Member {
    leaf_index: u32,
    key_pair: HybridKyberKeyPair,
}

fn make_members(count: usize) -> Result<Vec<Member>, Box<dyn std::error::Error>> {
    let mut members = Vec::with_capacity(count);
    for index in 0..count {
        members.push(Member {
            leaf_index: (index as u32) * 2,
            key_pair: HybridKyberKeyPair::generate()?,
        });
    }
    Ok(members)
}

fn recipients_for(members: &[Member]) -> Vec<PqRecipient> {
    members
        .iter()
        .map(|m| PqRecipient {
            leaf_index: m.leaf_index,
            kyber_public: m.key_pair.public_key_bytes(),
        })
        .collect()
}

const GROUP_ID: &[u8] = b"ghost-test-group";
const EPOCH: u64 = 7;

#[test]
fn pq_test_vectors_reproduce() -> TestResult {
    let leaf_index = 3u32;
    let ss: [u8; 32] = core::array::from_fn(|i| (i as u8) + 1); // 01..20
    let mls_epoch_secret: [u8; 32] = core::array::from_fn(|i| 0xa0u8 + i as u8); // a0..bf
    let salt = [0x5au8; 32];

    let key_m = derive_key_m(&ss, GROUP_ID, EPOCH, leaf_index)?;
    assert_eq!(
        to_hex(key_m.as_bytes()),
        "faede01db91533f0f482e8cc5f58decaba18b681f3af32962611301f5ac5a9ea"
    );

    let epoch_secret_final = derive_epoch_secret_final(&mls_epoch_secret, &salt, GROUP_ID, EPOCH)?;
    assert_eq!(
        to_hex(epoch_secret_final.as_bytes()),
        "a7a66e3ee771e331ce2f62e249013504912650139935e67d835139b643d5f024"
    );

    assert_eq!(
        to_hex(&commitment(epoch_secret_final.as_bytes())),
        "86fa35d60349fa99c684bac01020882b7fd1e67d419d7eeefa409179074f25fa"
    );

    let aad = pq_aad(GROUP_ID, EPOCH, leaf_index);
    let nonce = [0x0bu8; 12];
    let wrapped = seal_salt(key_m.as_bytes(), &nonce, &salt, &aad)?;
    assert_eq!(
        to_hex(&wrapped),
        "a788f069e8c4eb914a3fbe6f755e18143c811a4fb34dc3d2d72f4e1e4eb9cd3f4b75b95ee14ef4d0960daaf865bb351f"
    );

    let opened = open_salt(key_m.as_bytes(), &nonce, &wrapped, &aad)?;
    assert_eq!(opened.as_bytes(), &salt);
    Ok(())
}

#[test]
fn pq_aad_layout_matches_spec() {
    let aad = pq_aad(b"ghost-test-group", 7, 3);
    assert_eq!(
        to_hex(&aad),
        "67686f73742d746573742d67726f7570000000000000000700000003"
    );
}

#[test]
fn ghost_pq_leaf_roundtrip_and_signature() -> TestResult {
    assert_eq!(GHOST_PQ_LEAF_EXTENSION_TYPE, 0x4748);

    let identity = IdentityKeypair::generate();
    let key_pair = HybridKyberKeyPair::generate()?;
    let kyber_public = key_pair.public_key_bytes();
    let x25519_public = [0x11u8; 32];

    let leaf = GhostPqLeaf::new(&identity, kyber_public.clone(), x25519_public)?;
    let encoded = leaf.encode();
    assert_eq!(encoded.len(), PQ_LEAF_EXTENSION_BYTES);

    let decoded = GhostPqLeaf::decode(&encoded)?;
    assert_eq!(decoded.kyber_public(), kyber_public.as_slice());
    assert_eq!(decoded.x25519_public(), &x25519_public);

    let identity_public = identity.public_key().to_bytes();
    decoded.verify(&identity_public)?;

    // tampered extension fails verification
    let mut tampered = encoded.clone();
    tampered[0] ^= 0xff;
    let tampered = GhostPqLeaf::decode(&tampered)?;
    assert!(tampered.verify(&identity_public).is_err());

    // wrong identity fails verification
    let other = IdentityKeypair::generate().public_key().to_bytes();
    assert!(decoded.verify(&other).is_err());
    Ok(())
}

fn agreement_for(member_count: usize) -> Result<(PqSecret, PqSecret), Box<dyn std::error::Error>> {
    let members = make_members(member_count)?;
    let recipients = recipients_for(&members);
    let mls_epoch_secret = [0x42u8; 32];

    let (commit, salt) = PqCommit::build(GROUP_ID, 1, &mls_epoch_secret, &recipients)?;
    let wire = commit.encode()?;
    let decoded = PqCommit::decode(&wire)?;

    let mut shared_epoch_secret: Option<[u8; 32]> = None;
    let mut shared_salt: Option<[u8; 32]> = None;
    for member in &members {
        let (epoch_secret_final, recovered_salt) = decoded.process_with_salt(
            GROUP_ID,
            1,
            member.leaf_index,
            &member.key_pair,
            &mls_epoch_secret,
        )?;
        match shared_epoch_secret {
            None => shared_epoch_secret = Some(*epoch_secret_final.as_bytes()),
            Some(reference) => assert_eq!(reference, *epoch_secret_final.as_bytes()),
        }
        match shared_salt {
            None => shared_salt = Some(*recovered_salt.as_bytes()),
            Some(reference) => assert_eq!(reference, *recovered_salt.as_bytes()),
        }
        assert_eq!(*recovered_salt.as_bytes(), *salt.as_bytes());
    }
    Ok((
        PqSecret::new(shared_epoch_secret.unwrap()),
        PqSecret::new(shared_salt.unwrap()),
    ))
}

#[test]
fn pq_commit_three_members_agree() -> TestResult {
    agreement_for(3)?;
    Ok(())
}

#[test]
fn pq_commit_hundred_members_agree() -> TestResult {
    agreement_for(100)?;
    Ok(())
}

#[test]
fn pq_commit_max_group_size_boundary() -> TestResult {
    // (c) N == 500 builds, encodes, decodes, and processes for one member.
    let members = make_members(MAX_PQ_GROUP_SIZE)?;
    let recipients = recipients_for(&members);
    let mls_epoch_secret = [0x24u8; 32];
    let (commit, _salt) = PqCommit::build(GROUP_ID, 5, &mls_epoch_secret, &recipients)?;
    let wire = commit.encode()?;
    let last = members.last().ok_or("expected members")?;
    let decoded = PqCommit::decode(&wire)?;
    assert!(decoded
        .process(
            GROUP_ID,
            5,
            last.leaf_index,
            &last.key_pair,
            &mls_epoch_secret
        )
        .is_ok());
    Ok(())
}

#[test]
fn pq_commit_rejects_over_policy_cap() -> TestResult {
    // (d) N == 501 is rejected by build...
    let members = make_members(MAX_PQ_GROUP_SIZE + 1)?;
    let recipients = recipients_for(&members);
    let mls_epoch_secret = [0x24u8; 32];
    let build = PqCommit::build(GROUP_ID, 5, &mls_epoch_secret, &recipients);
    assert!(matches!(
        build,
        Err(core_crypto::mls::MlsError::PqGroupTooLarge(501))
    ));

    // ...and by decode (count check precedes body parsing).
    let count = MAX_PQ_GROUP_SIZE as u32 + 1;
    let total = 5 + count as usize * PQ_ENTRY_BYTES + 32;
    let mut crafted = vec![0u8; total];
    crafted[0] = GHOST_PQ_COMMIT_TAG;
    crafted[1..5].copy_from_slice(&count.to_be_bytes());
    assert!(matches!(
        PqCommit::decode(&crafted),
        Err(core_crypto::mls::MlsError::PqGroupTooLarge(501))
    ));
    Ok(())
}

type ThreeMemberCommit = (Vec<Member>, [u8; 32], Vec<u8>);

fn build_three() -> Result<ThreeMemberCommit, Box<dyn std::error::Error>> {
    let members = make_members(3)?;
    let recipients = recipients_for(&members);
    let mls_epoch_secret = [0x11u8; 32];
    let (commit, _salt) = PqCommit::build(GROUP_ID, 1, &mls_epoch_secret, &recipients)?;
    let wire = commit.encode()?;
    Ok((members, mls_epoch_secret, wire))
}

fn ct_offset(position: usize) -> usize {
    5 + position * PQ_ENTRY_BYTES + 4
}

fn w_offset(position: usize) -> usize {
    5 + position * PQ_ENTRY_BYTES + 4 + 1088 + 12
}

#[test]
fn pq_commit_tampered_ciphertext_only_breaks_that_member() -> TestResult {
    // (e) tamper member index 1's ct_m.
    let (members, mls_epoch_secret, mut wire) = build_three()?;
    wire[ct_offset(1)] ^= 0xff;
    let decoded = PqCommit::decode(&wire)?;

    let broken = members.get(1).ok_or("member")?;
    assert!(decoded
        .process(
            GROUP_ID,
            1,
            broken.leaf_index,
            &broken.key_pair,
            &mls_epoch_secret
        )
        .is_err());

    let ok = members.first().ok_or("member")?;
    assert!(decoded
        .process(GROUP_ID, 1, ok.leaf_index, &ok.key_pair, &mls_epoch_secret)
        .is_ok());
    Ok(())
}

#[test]
fn pq_commit_tampered_wrapped_salt_only_breaks_that_member() -> TestResult {
    // (f) tamper member index 1's w_m.
    let (members, mls_epoch_secret, mut wire) = build_three()?;
    wire[w_offset(1)] ^= 0xff;
    let decoded = PqCommit::decode(&wire)?;

    let broken = members.get(1).ok_or("member")?;
    assert!(decoded
        .process(
            GROUP_ID,
            1,
            broken.leaf_index,
            &broken.key_pair,
            &mls_epoch_secret
        )
        .is_err());

    let ok = members.get(2).ok_or("member")?;
    assert!(decoded
        .process(GROUP_ID, 1, ok.leaf_index, &ok.key_pair, &mls_epoch_secret)
        .is_ok());
    Ok(())
}

#[test]
fn pq_commit_epoch_replay_fails_closed() -> TestResult {
    // (g) a commit built for epoch 1 cannot be processed as epoch 2.
    let members = make_members(3)?;
    let recipients = recipients_for(&members);
    let mls_epoch_secret = [0x11u8; 32];
    let (commit, _salt) = PqCommit::build(GROUP_ID, 1, &mls_epoch_secret, &recipients)?;
    let member = members.first().ok_or("member")?;
    assert!(commit
        .process(
            GROUP_ID,
            2,
            member.leaf_index,
            &member.key_pair,
            &mls_epoch_secret
        )
        .is_err());
    Ok(())
}

#[test]
fn pq_commit_rejects_oversized_frame() -> TestResult {
    // (h) frames above the hard 4 MiB cap are rejected before parsing.
    let mut oversized = vec![0u8; MAX_PQ_COMMIT_TLV_BYTES + 1];
    oversized[0] = GHOST_PQ_COMMIT_TAG;
    assert!(matches!(
        PqCommit::decode(&oversized),
        Err(core_crypto::mls::MlsError::PqFrameTooLarge(_))
    ));
    Ok(())
}

#[test]
fn pq_commit_entry_accessors_and_missing_self() -> TestResult {
    let (members, mls_epoch_secret, wire) = build_three()?;
    let decoded = PqCommit::decode(&wire)?;
    assert_eq!(decoded.entries().len(), 3);
    let first: &PqEntry = decoded.entries().first().ok_or("entry")?;
    assert_eq!(first.leaf_index(), 0);
    assert_eq!(first.ciphertext().len(), 1088);
    assert_eq!(first.wrapped_salt().len(), 48);

    let missing = members.first().ok_or("member")?;
    let absent_index = missing.leaf_index + 1;
    assert!(matches!(
        decoded.process(
            GROUP_ID,
            1,
            absent_index,
            &missing.key_pair,
            &mls_epoch_secret
        ),
        Err(core_crypto::mls::MlsError::PqMissingSelfEntry)
    ));
    Ok(())
}
