//! Wall-clock benchmark for the Ghost PQ commit path.
//!
//! Run with:
//! `cargo test -p core_crypto --release --test mls_pq_bench -- --ignored --nocapture`
//!
//! The N=1000 row measures the raw per-entry KEM-DEM work directly, because the
//! v1 policy cap (`MAX_PQ_GROUP_SIZE = 500`) rejects assembling a typed
//! `PqCommit` that large. Every number below is printed as measured.

use std::hint::black_box;
use std::time::Instant;

use core_crypto::identity::{HybridKyberKeyPair, HybridKyberPublicKey};
use core_crypto::mls::{
    derive_key_m, pq_aad, seal_salt, GhostPqLeaf, PqCommit, PqRecipient, MAX_PQ_GROUP_SIZE,
};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};

const GROUP_ID: &[u8] = b"ghost-bench-group";
const SECRET: [u8; 32] = [0x42u8; 32];
const SALT: [u8; 32] = [0x5au8; 32];
const NONCE: [u8; 12] = [0x0bu8; 12];

fn micros(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e6
}

fn report(label: &str, n: usize, total_us: f64) {
    println!(
        "{label:<30} N={n:<5} total={:>9.3} ms  per-op={:>8.3} us",
        total_us / 1000.0,
        total_us / n as f64
    );
}

fn make_members(count: usize) -> Vec<(u32, HybridKyberKeyPair)> {
    (0..count)
        .map(|index| {
            (
                (index as u32) * 2,
                HybridKyberKeyPair::generate().expect("keygen"),
            )
        })
        .collect()
}

fn recipients_for(members: &[(u32, HybridKyberKeyPair)]) -> Vec<PqRecipient> {
    members
        .iter()
        .map(|(leaf, key_pair)| PqRecipient {
            leaf_index: *leaf,
            kyber_public: key_pair.public_key_bytes(),
        })
        .collect()
}

/// Encode one full `ghost-pq-commit-v1` TLV by hand so N can exceed the policy
/// cap without going through `PqCommit` (which correctly refuses).
fn raw_commit_assembly(members: &[(u32, HybridKyberKeyPair)]) -> f64 {
    let start = Instant::now();
    let mut wire = Vec::with_capacity(5 + members.len() * 1152 + 32);
    wire.push(0x01);
    wire.extend_from_slice(&(members.len() as u32).to_be_bytes());
    for (leaf, key_pair) in members {
        let public =
            HybridKyberPublicKey::from_bytes(&key_pair.public_key_bytes()).expect("public");
        let (ss, ct) = public.encapsulate().expect("encapsulate");
        let ss: &[u8; 32] = ss.as_slice().try_into().expect("shared secret length");
        let key = derive_key_m(ss, GROUP_ID, 1, *leaf).expect("key");
        let aad = pq_aad(GROUP_ID, 1, *leaf);
        let wrapped = seal_salt(key.as_bytes(), &NONCE, &SALT, &aad).expect("seal");
        wire.extend_from_slice(&leaf.to_be_bytes());
        wire.extend_from_slice(&ct);
        wire.extend_from_slice(&NONCE);
        wire.extend_from_slice(&wrapped);
    }
    wire.extend_from_slice(&[0u8; 32]);
    black_box(&wire);
    micros(start)
}

#[test]
#[ignore = "wall-clock benchmark; run with --release --ignored --nocapture"]
fn mls_pq_commit_benchmark() {
    let n = 1000usize;

    let start = Instant::now();
    let keys: Vec<HybridKyberKeyPair> = (0..n)
        .map(|_| HybridKyberKeyPair::generate().expect("keygen"))
        .collect();
    report("ML-KEM-768 keygen", n, micros(start));

    let publics: Vec<HybridKyberPublicKey> = keys
        .iter()
        .map(|key| HybridKyberPublicKey::from_bytes(&key.public_key_bytes()).expect("public"))
        .collect();

    let start = Instant::now();
    let mut encapsulated: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(n);
    for public in &publics {
        encapsulated.push(public.encapsulate().expect("encapsulate"));
    }
    report("ML-KEM-768 encapsulate", n, micros(start));

    let start = Instant::now();
    for (key, (_, ct)) in keys.iter().zip(&encapsulated) {
        black_box(key.decapsulate(ct).expect("decapsulate"));
    }
    report("ML-KEM-768 decapsulate", n, micros(start));

    let start = Instant::now();
    for (leaf, (ss, _)) in (0..n).zip(&encapsulated) {
        let ss: &[u8; 32] = ss.as_slice().try_into().expect("ss length");
        black_box(derive_key_m(ss, GROUP_ID, 1, leaf as u32).expect("key"));
    }
    report("HKDF-SHA256 key_m", n, micros(start));

    let start = Instant::now();
    for (leaf, (ss, _)) in (0..n).zip(&encapsulated) {
        let ss: &[u8; 32] = ss.as_slice().try_into().expect("ss length");
        let key = derive_key_m(ss, GROUP_ID, 1, leaf as u32).expect("key");
        let aad = pq_aad(GROUP_ID, 1, leaf as u32);
        black_box(seal_salt(key.as_bytes(), &NONCE, &SALT, &aad).expect("seal"));
    }
    report("AES-256-GCM seal(32B)", n, micros(start));

    let identity = core_crypto::identity::IdentityKeypair::generate();
    let leaf_public = [0x11u8; 32];
    let start = Instant::now();
    for public in publics.iter().take(n) {
        let kyber_public = public.as_bytes().expect("public bytes");
        let leaf = GhostPqLeaf::new(&identity, kyber_public, leaf_public).expect("leaf");
        black_box(leaf.encode());
    }
    report("Ed25519 leaf sign+encode", n, micros(start));
    let kyber_public = publics[0].as_bytes().expect("public bytes");
    let leaf = GhostPqLeaf::new(&identity, kyber_public.clone(), leaf_public).expect("leaf");
    let encoded = leaf.encode();
    let identity_public = identity.public_key().to_bytes();
    let start = Instant::now();
    for _ in 0..n {
        let decoded = GhostPqLeaf::decode(&encoded).expect("leaf decode");
        decoded.verify(&identity_public).expect("verify");
    }
    report("Ed25519 leaf verify (decode+rebuild)", n, micros(start));

    // Corrected: precompute the signed message once outside the loop and
    // measure pure Ed25519 verification, isolating the signature math from the
    // per-iteration leaf decode and message rebuild.
    let msg = GhostPqLeaf::signing_bytes(&identity_public, &kyber_public, &leaf_public);
    let signature = Signature::from_bytes(&identity.sign(&msg));
    let verifying_key = VerifyingKey::from_bytes(&identity_public).expect("verifying key");
    let start = Instant::now();
    for _ in 0..n {
        verifying_key.verify(&msg, &signature).expect("verify");
    }
    report("Ed25519 pure verify (precomputed)", n, micros(start));

    for count in [3usize, 100, 500] {
        let members = make_members(count);
        let recipients = recipients_for(&members);
        let start = Instant::now();
        let (commit, _salt) = PqCommit::build(GROUP_ID, 1, &SECRET, &recipients).expect("build");
        let wire = commit.encode().expect("encode");
        report(&format!("build+encode N={count}"), count, micros(start));
        println!("{:>30} {:>6} bytes", "wire size", wire.len());

        let start = Instant::now();
        let decoded = PqCommit::decode(&wire).expect("decode");
        report(&format!("decode N={count}"), count, micros(start));

        let (leaf, key_pair) = &members[count / 2];
        let start = Instant::now();
        black_box(
            decoded
                .process(GROUP_ID, 1, *leaf, key_pair, &SECRET)
                .expect("process"),
        );
        report("process(1 member)", 1, micros(start));
    }

    let members = make_members(MAX_PQ_GROUP_SIZE * 2);
    println!(
        "{:>30} {:>6} bytes",
        "raw wire size N=1000",
        5 + members.len() * 1152 + 32
    );
    report(
        "raw KEM-DEM assembly N=1000",
        members.len(),
        raw_commit_assembly(&members),
    );
}
