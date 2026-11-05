//! Merkle construction tests: RFC 6962 shape KATs, an exhaustive cross-check
//! against an independent naive reference, and leaf-encoding rules.

use core_crypto::kt::leaf::{decode_leaf, encode_leaf, hash_encoded_leaf, hash_leaf, LeafEntry};
use core_crypto::kt::merkle::{empty_root, node_hash, Hash, MerkleTree};
use core_crypto::kt::KtError;
use sha2::{Digest, Sha256};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn det_leaf(i: u64) -> Hash {
    let mut hasher = Sha256::new();
    hasher.update(b"ghost-kt-test-leaf");
    hasher.update(i.to_be_bytes());
    hasher.finalize().into()
}

/// Independent naive reference: pure recursion over slices (RFC 6962 §2.1).
fn naive_root(leaves: &[Hash]) -> Hash {
    if leaves.is_empty() {
        return Sha256::digest(b"").into();
    }
    if leaves.len() == 1 {
        return leaves[0];
    }
    let mut k = 1usize;
    while 2 * k < leaves.len() {
        k *= 2;
    }
    node_hash(&naive_root(&leaves[..k]), &naive_root(&leaves[k..]))
}

fn tree_of(n: usize) -> (MerkleTree, Vec<Hash>) {
    let leaves: Vec<Hash> = (0..n).map(|i| det_leaf(i as u64)).collect();
    let mut tree = MerkleTree::new();
    for leaf in &leaves {
        tree.append(*leaf);
    }
    (tree, leaves)
}

#[test]
fn empty_root_is_sha256_of_empty() {
    assert_eq!(
        hex(&MerkleTree::new().root()),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(MerkleTree::new().root(), empty_root());
}

#[test]
fn single_leaf_root_is_leaf_hash() {
    let leaf = det_leaf(7);
    let mut tree = MerkleTree::new();
    tree.append(leaf);
    assert_eq!(tree.root(), leaf);
}

#[test]
fn rfc_6962_shape_vectors() {
    // Canonical leaves Li = [i; 32]. Expected roots generated independently
    // with Python hashlib from the RFC 6962 §2.1 construction (2026-10-16);
    // e.g. root(n=2) = SHA256(0x01 || L0 || L1). RFC 6962 publishes no
    // byte-level vectors, so these locked values plus the naive cross-check
    // below are the regression anchors.
    let leaves: Vec<Hash> = (0..5u8).map(|i| [i; 32]).collect();
    let cases = [
        (
            2usize,
            "2ad82c3a51e8ed6418cb5bf267c5f9e521b99f7ab4fce657f460a8f1a3e87b2e",
        ),
        (
            3usize,
            "61385e67b5ba76d8531b20adc14bec9ef6e0553abcc56d899e640d4d67401429",
        ),
        (
            4usize,
            "7df4cd3800f48106f989386081fec6ad3675ccbd3d1e9f3f4d1cf392f9995bfd",
        ),
        (
            5usize,
            "6b47390ca4d50a07ca331591cb2663ca62ece03b8e58c88926185877238b09b6",
        ),
    ];
    for (n, expected) in cases {
        let mut tree = MerkleTree::new();
        for leaf in leaves.iter().take(n) {
            tree.append(*leaf);
        }
        assert_eq!(hex(&tree.root()), expected, "n = {n}");
    }
}

#[test]
fn third_party_roots_reproduce_bit_for_bit() {
    // Independent cross-check against transparency-dev/merkle (Go), a
    // third-party RFC 6962 implementation unrelated to this codebase.
    // Leaves are its rfc6962.DefaultHasher over payloads "leaf-0".."leaf-6";
    // roots built by its recursive RFC split. Generated 2026-10-16 with a
    // throwaway Go program (`go run` over the cloned module); our tree takes
    // the third-party leaf hashes as direct inputs, so matching roots prove
    // our tree structure and hash domains end to end.
    fn h(hex_str: &str) -> Hash {
        hex::decode(hex_str).unwrap().try_into().unwrap()
    }
    let leaves = [
        "305df59f9590c3c9ac63d2b2743c388e3792449078cebf7fb3dbe6471643b2b7",
        "3145c409f259b7c53e32036090ff76751025a2498ba9823ef718cac50b4e616f",
        "fca89f57c9f8c8eb4047a7ff9d333acf9e0f3384b20b255bceab0f216dcca267",
        "f76836325aec5699d8d71f8e42e9d47c5c29b08059ba296384f7ca40ad3a40ae",
        "ea9fc1a1b6e191b460d0d6306e3e870c173f39330f13cda1b70cfc72bdc398ba",
        "8f1593cb92f429d9340b9bbc1f0bb122adf8026c42a4a42142e2168931727236",
        "676f3782f5b3a5fb4370ed49572cedc523f4a66322269c85f2af0509d17b0a4d",
    ];
    let cases = [
        (
            3usize,
            "cf763a041c81ceef1578a6083f75c61bef2e0014f2a3e683a97fcfca5be7f19a",
        ),
        (
            5usize,
            "00d21829a5503145348abcf712513eacf2a274211ad83e970202bb5b6d80b286",
        ),
        (
            7usize,
            "0b007fb915eb9b2a146f54b1c86ec53b664f8e455b7660b0b6ee13edc0d921c0",
        ),
    ];
    for (n, expected) in cases {
        let mut tree = MerkleTree::new();
        for leaf in leaves.iter().take(n).map(|s| h(s)) {
            tree.append(leaf);
        }
        assert_eq!(hex(&tree.root()), expected, "n = {n}");
    }
}

#[test]
fn root_matches_naive_reference_up_to_16() {
    for n in 0..=16usize {
        let (tree, leaves) = tree_of(n);
        assert_eq!(tree.root(), naive_root(&leaves), "n = {n}");
    }
}

#[test]
fn root_is_sensitive_to_every_leaf() {
    let (tree, _) = tree_of(8);
    let reference = tree.root();
    for i in 0..8usize {
        let mut leaves: Vec<Hash> = (0..8u64).map(det_leaf).collect();
        leaves[i][0] ^= 0xff;
        let mut tampered = MerkleTree::new();
        for leaf in &leaves {
            tampered.append(*leaf);
        }
        assert_ne!(tampered.root(), reference, "leaf {i}");
    }
}

#[test]
fn leaf_encoding_handles_non_ascii_user_id() {
    let ed = [0x11u8; 32];
    let x = [0x22u8; 32];
    let kyber = [0x33u8; 1184];
    let user_id = "مستخدم-🗝️-alice".as_bytes();
    let entry = LeafEntry {
        user_id,
        ed25519_pub: &ed,
        x25519_pub: &x,
        kyber_pub: &kyber,
        version: 3,
    };
    let encoded = encode_leaf(&entry).unwrap();
    let decoded = decode_leaf(&encoded).unwrap();
    assert_eq!(decoded.user_id, user_id);
    assert_eq!(decoded.ed25519_pub, ed);
    assert_eq!(decoded.x25519_pub, x);
    assert_eq!(decoded.kyber_pub, kyber.to_vec());
    assert_eq!(decoded.version, 3);
    assert_eq!(hash_leaf(&entry).unwrap(), hash_encoded_leaf(&encoded));
}

#[test]
fn leaf_decode_rejects_wrong_domain_truncation_and_lengths() {
    let ed = [0x11u8; 32];
    let x = [0x22u8; 32];
    let kyber = [0x33u8; 1184];
    let entry = LeafEntry {
        user_id: b"bob",
        ed25519_pub: &ed,
        x25519_pub: &x,
        kyber_pub: &kyber,
        version: 0,
    };
    let mut encoded = encode_leaf(&entry).unwrap();

    encoded[0] = 0x01;
    assert!(decode_leaf(&encoded).is_err());
    encoded[0] = 0x00;

    assert!(decode_leaf(&encoded[..encoded.len() - 1]).is_err());
    let mut trailing = encoded.clone();
    trailing.push(0x00);
    assert!(decode_leaf(&trailing).is_err());
    assert!(decode_leaf(b"").is_err());

    let short_ed = [0x11u8; 31];
    let bad = LeafEntry {
        ed25519_pub: &short_ed,
        ..entry
    };
    assert!(matches!(
        encode_leaf(&bad),
        Err(KtError::InvalidFieldLength("ed25519_pub"))
    ));
    let short_kyber = [0x33u8; 100];
    let bad = LeafEntry {
        kyber_pub: &short_kyber,
        ..entry
    };
    assert!(encode_leaf(&bad).is_err());
}
