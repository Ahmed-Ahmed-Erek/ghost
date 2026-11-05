//! Inclusion and consistency proof tests, exhaustive over small trees.

use core_crypto::kt::merkle::{verify_consistency, verify_inclusion, Hash, MerkleTree};
use core_crypto::kt::proof::{decode_hashes, encode_hashes};
use sha2::{Digest, Sha256};

fn det_leaf(i: u64) -> Hash {
    let mut hasher = Sha256::new();
    hasher.update(b"ghost-kt-test-leaf");
    hasher.update(i.to_be_bytes());
    hasher.finalize().into()
}

fn tree_of(n: usize) -> MerkleTree {
    let mut tree = MerkleTree::new();
    for i in 0..n as u64 {
        tree.append(det_leaf(i));
    }
    tree
}

fn prefix_root(m: u64) -> Hash {
    let mut tree = MerkleTree::new();
    for i in 0..m {
        tree.append(det_leaf(i));
    }
    tree.root()
}

#[test]
fn inclusion_holds_for_every_leaf_up_to_16() {
    for n in 1..=16usize {
        let tree = tree_of(n);
        let root = tree.root();
        let size = n as u64;
        for i in 0..size {
            let leaf = det_leaf(i);
            let proof = tree.inclusion_proof(i).unwrap();
            verify_inclusion(&leaf, i, size, &proof, &root).unwrap();
            let wire = encode_hashes(&proof);
            let back = decode_hashes(&wire).unwrap();
            assert_eq!(back, proof);
            verify_inclusion(&leaf, i, size, &back, &root).unwrap();
        }
    }
}

#[test]
fn inclusion_rejects_tampered_proof_wrong_index_and_root() {
    for n in [1usize, 2, 3, 5, 8, 13, 16] {
        let tree = tree_of(n);
        let root = tree.root();
        let size = n as u64;
        for i in 0..size {
            let leaf = det_leaf(i);
            let proof = tree.inclusion_proof(i).unwrap();
            if proof.is_empty() {
                let mut bad = leaf;
                bad[0] ^= 0xff;
                assert!(verify_inclusion(&bad, i, size, &proof, &root).is_err());
                continue;
            }
            let mut tampered = proof.clone();
            tampered[0][0] ^= 0xff;
            assert!(verify_inclusion(&leaf, i, size, &tampered, &root).is_err());
            let other = (i + 1) % size;
            assert!(verify_inclusion(&leaf, other, size, &proof, &root).is_err());
            let mut bad_root = root;
            bad_root[0] ^= 0xff;
            assert!(verify_inclusion(&leaf, i, size, &proof, &bad_root).is_err());
        }
    }
}

#[test]
fn inclusion_rejects_absent_leaf_and_bad_range() {
    let tree = tree_of(8);
    let root = tree.root();
    let proof = tree.inclusion_proof(3).unwrap();
    let stranger = det_leaf(999);
    assert!(verify_inclusion(&stranger, 3, 8, &proof, &root).is_err());
    assert!(tree.inclusion_proof(8).is_err());
    assert!(verify_inclusion(&stranger, 8, 8, &proof, &root).is_err());
    assert!(verify_inclusion(&stranger, 0, 0, &[], &root).is_err());
}

#[test]
fn consistency_holds_for_every_prefix_up_to_16() {
    for n in 1..=16usize {
        let tree = tree_of(n);
        let new_root = tree.root();
        let size = n as u64;
        for m in 1..=size {
            let old_root = prefix_root(m);
            let proof = tree.consistency_proof(m).unwrap();
            if m == size {
                assert!(proof.is_empty());
            }
            verify_consistency(m, &old_root, size, &new_root, &proof).unwrap();
            let wire = encode_hashes(&proof);
            let back = decode_hashes(&wire).unwrap();
            verify_consistency(m, &old_root, size, &new_root, &back).unwrap();
        }
    }
}

#[test]
fn consistency_rejects_tampered_and_misranged_proofs() {
    for n in [2usize, 3, 5, 8, 13, 16] {
        let tree = tree_of(n);
        let new_root = tree.root();
        let size = n as u64;
        for m in 1..size {
            let old_root = prefix_root(m);
            let proof = tree.consistency_proof(m).unwrap();
            assert!(!proof.is_empty());
            let mut tampered = proof.clone();
            tampered[0][0] ^= 0xff;
            assert!(verify_consistency(m, &old_root, size, &new_root, &tampered).is_err());
            assert!(verify_consistency(size, &new_root, m, &old_root, &proof).is_err());
            let mut bad_old = old_root;
            bad_old[0] ^= 0xff;
            assert!(verify_consistency(m, &bad_old, size, &new_root, &proof).is_err());
        }
    }
    let tree = tree_of(4);
    let root = tree.root();
    assert!(tree.consistency_proof(0).is_err());
    assert!(tree.consistency_proof(5).is_err());
    assert!(verify_consistency(0, &root, 4, &root, &[]).is_err());
    assert!(verify_consistency(5, &root, 4, &root, &[]).is_err());
}

#[test]
fn proof_encoding_rejects_truncation_and_trailing_bytes() {
    let hashes = vec![[0xABu8; 32], [0xCDu8; 32]];
    let wire = encode_hashes(&hashes);
    assert_eq!(decode_hashes(&wire).unwrap(), hashes);
    assert!(decode_hashes(&wire[..wire.len() - 1]).is_err());
    let mut trailing = wire.clone();
    trailing.push(0x00);
    assert!(decode_hashes(&trailing).is_err());
    assert!(decode_hashes(&wire[..3]).is_err());
    let mut short = 2u32.to_be_bytes().to_vec();
    short.extend_from_slice(&[0xABu8; 32]);
    assert!(decode_hashes(&short).is_err());
    let empty: Vec<[u8; 32]> = Vec::new();
    assert_eq!(decode_hashes(&encode_hashes(&empty)).unwrap(), empty);
}
