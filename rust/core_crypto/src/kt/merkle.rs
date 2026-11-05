//! RFC 6962-style Merkle tree for the Ghost KT log (doc §§2-4).
//!
//! Trees split at the largest power of two strictly below the size,
//! recursively. Inclusion proofs are leaf-first sibling lists verified with a
//! top-down path pass plus a bottom-up fold (required for non-perfect trees).
//! Consistency proofs replay the append-only segment stack, so one node list
//! checks both the old and the new root.

use sha2::{Digest, Sha256};

use super::error::KtError;

/// Hash output size in bytes.
pub const HASH_BYTES: usize = 32;
/// Domain separator for interior nodes (RFC 6962 §2.1).
pub const NODE_DOMAIN: u8 = 0x01;

/// A tree hash.
pub type Hash = [u8; HASH_BYTES];

/// SHA-256 of the empty string: the defined root of the empty tree.
#[must_use]
pub fn empty_root() -> Hash {
    Sha256::digest(b"").into()
}

/// `SHA-256(0x01 || left || right)`.
#[must_use]
pub fn node_hash(left: &Hash, right: &Hash) -> Hash {
    let mut hasher = Sha256::new();
    hasher.update([NODE_DOMAIN]);
    hasher.update(left);
    hasher.update(right);
    hasher.finalize().into()
}

/// Largest power of two strictly below `n`. Caller guarantees `n >= 2`.
fn highest_pow2_below(n: u64) -> u64 {
    1u64 << (63 - (n - 1).leading_zeros())
}

/// Complete-subtree sizes of `[0, total)`, largest first.
fn decomp_sizes(total: u64) -> Vec<u64> {
    (0..64u32)
        .rev()
        .filter(|bit| total & (1u64 << bit) != 0)
        .map(|bit| 1u64 << bit)
        .collect()
}

/// RFC 6962 root of `leaves[lo..hi)`; caller guarantees a non-empty range.
fn calc_root(leaves: &[Hash], lo: usize, hi: usize) -> Hash {
    debug_assert!(hi > lo);
    if hi - lo == 1 {
        return leaves[lo];
    }
    let k = highest_pow2_below((hi - lo) as u64) as usize;
    let mid = lo + k;
    node_hash(&calc_root(leaves, lo, mid), &calc_root(leaves, mid, hi))
}

fn as_index(value: u64, name: &'static str) -> Result<usize, KtError> {
    usize::try_from(value).map_err(|_| KtError::MalformedEncoding(name))
}

/// Append-only Merkle tree over leaf hashes (the log side).
#[derive(Clone, Debug, Default)]
pub struct MerkleTree {
    leaves: Vec<Hash>,
}

impl MerkleTree {
    /// An empty log.
    #[must_use]
    pub fn new() -> Self {
        Self { leaves: Vec::new() }
    }

    /// Number of leaves.
    #[must_use]
    pub fn len(&self) -> usize {
        self.leaves.len()
    }

    /// Whether the log is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    /// Append one leaf hash.
    pub fn append(&mut self, leaf: Hash) {
        self.leaves.push(leaf);
    }

    /// Current root; the empty tree is defined as SHA-256 of empty input.
    #[must_use]
    pub fn root(&self) -> Hash {
        if self.leaves.is_empty() {
            return empty_root();
        }
        calc_root(&self.leaves, 0, self.leaves.len())
    }

    /// Sibling hashes from leaf level upward for `index`.
    pub fn inclusion_proof(&self, index: u64) -> Result<Vec<Hash>, KtError> {
        let index = as_index(index, "leaf index")?;
        if index >= self.leaves.len() {
            return Err(KtError::VerificationFailed("leaf index out of range"));
        }
        let mut proof = Vec::new();
        collect_inclusion(&self.leaves, 0, self.leaves.len(), index, &mut proof);
        Ok(proof)
    }

    /// Node list proving the size-`old_size` tree is a prefix of this tree.
    pub fn consistency_proof(&self, old_size: u64) -> Result<Vec<Hash>, KtError> {
        let new_size = self.len() as u64;
        if old_size == 0 || old_size > new_size {
            return Err(KtError::VerificationFailed("bad consistency range"));
        }
        if old_size == new_size {
            return Ok(Vec::new());
        }
        let old = as_index(old_size, "old size")?;
        let mut proof = Vec::new();
        let mut offset = 0usize;
        for size in decomp_sizes(old_size) {
            let size = as_index(size, "segment size")?;
            proof.push(calc_root(&self.leaves, offset, offset + size));
            offset += size;
        }
        collect_suffix(&self.leaves, 0, self.leaves.len(), old, &mut proof);
        Ok(proof)
    }
}

/// Post-order collection: recurse first so siblings land leaf-first.
fn collect_inclusion(leaves: &[Hash], lo: usize, hi: usize, index: usize, out: &mut Vec<Hash>) {
    if hi - lo <= 1 {
        return;
    }
    let k = highest_pow2_below((hi - lo) as u64) as usize;
    let mid = lo + k;
    if index < mid {
        collect_inclusion(leaves, lo, mid, index, out);
        out.push(calc_root(leaves, mid, hi));
    } else {
        collect_inclusion(leaves, mid, hi, index, out);
        out.push(calc_root(leaves, lo, mid));
    }
}

/// Maximal complete new-tree subtrees inside `[start, hi)`, left to right.
/// `[lo, hi)` is always a genuine tree node here, split by its own rule.
fn collect_suffix(leaves: &[Hash], lo: usize, hi: usize, start: usize, out: &mut Vec<Hash>) {
    if hi <= start {
        return;
    }
    let len = hi - lo;
    if lo >= start && len.is_power_of_two() {
        out.push(calc_root(leaves, lo, hi));
        return;
    }
    let k = highest_pow2_below(len as u64) as usize;
    let mid = lo + k;
    collect_suffix(leaves, lo, mid, start, out);
    collect_suffix(leaves, mid, hi, start, out);
}

/// Right-associated fold of a largest-first decomposition list.
///
/// For a binary decomposition `[s1, s2, ...]` of `[0, n)`, the RFC 6962 root
/// nests to the right (`H(H04, H(H46, l6))` for `[4, 2, 1]`), so a left fold
/// is wrong for three or more parts. A single hash is itself.
fn fold_right(hashes: &[Hash]) -> Option<Hash> {
    let mut iter = hashes.iter().rev();
    let mut acc = *iter.next()?;
    for hash in iter {
        acc = node_hash(hash, &acc);
    }
    Some(acc)
}

/// Verify an inclusion proof: top-down path pass, then bottom-up fold.
pub fn verify_inclusion(
    leaf: &Hash,
    index: u64,
    tree_size: u64,
    proof: &[Hash],
    expected_root: &Hash,
) -> Result<(), KtError> {
    if tree_size == 0 {
        return Err(KtError::VerificationFailed("empty tree"));
    }
    let index = as_index(index, "leaf index")?;
    let size = as_index(tree_size, "tree size")?;
    if index >= size {
        return Err(KtError::VerificationFailed("leaf index out of range"));
    }
    let mut lo = 0usize;
    let mut hi = size;
    let mut went_right: Vec<bool> = Vec::new();
    while hi - lo > 1 {
        let k = highest_pow2_below((hi - lo) as u64) as usize;
        let mid = lo + k;
        if index < mid {
            went_right.push(false);
            hi = mid;
        } else {
            went_right.push(true);
            lo = mid;
        }
    }
    if went_right.len() != proof.len() {
        return Err(KtError::MalformedEncoding("inclusion proof length"));
    }
    let mut acc = *leaf;
    for (right, sib) in went_right.iter().rev().zip(proof.iter()) {
        acc = if *right {
            node_hash(sib, &acc)
        } else {
            node_hash(&acc, sib)
        };
    }
    if &acc != expected_root {
        return Err(KtError::VerificationFailed("inclusion root mismatch"));
    }
    Ok(())
}

/// Suffix segment sizes for a consistency check, simulated without hashes.
fn suffix_sizes(lo: u64, hi: u64, start: u64, out: &mut Vec<u64>) {
    if hi <= start {
        return;
    }
    let len = hi - lo;
    if lo >= start && len.is_power_of_two() {
        out.push(len);
        return;
    }
    let k = highest_pow2_below(len);
    let mid = lo + k;
    suffix_sizes(lo, mid, start, out);
    suffix_sizes(mid, hi, start, out);
}

/// Verify a consistency proof by replaying the append-only segment stack.
///
/// The proof must be `old decomposition ++ suffix segments`; the split is
/// positional (`popcount(old_size)`), so no side bits are trusted. Merging
/// fires only on adjacent equal complete ranges, whose parent is then always
/// a genuine aligned tree node (doc §4.1).
pub fn verify_consistency(
    old_size: u64,
    old_root: &Hash,
    new_size: u64,
    new_root: &Hash,
    proof: &[Hash],
) -> Result<(), KtError> {
    if old_size == 0 || old_size > new_size {
        return Err(KtError::VerificationFailed("bad consistency range"));
    }
    if old_size == new_size {
        if !proof.is_empty() || old_root != new_root {
            return Err(KtError::VerificationFailed("consistency mismatch"));
        }
        return Ok(());
    }
    let old_count = old_size.count_ones() as usize;
    let mut suffix = Vec::new();
    suffix_sizes(0, new_size, old_size, &mut suffix);
    if proof.len() != old_count + suffix.len() {
        return Err(KtError::MalformedEncoding("consistency proof length"));
    }
    let (old_nodes, suffix_nodes) = proof.split_at(old_count);
    let folded_old = fold_right(old_nodes).ok_or(KtError::MalformedEncoding("empty old part"))?;
    if &folded_old != old_root {
        return Err(KtError::VerificationFailed("old root mismatch"));
    }
    let mut stack: Vec<(u64, Hash)> = decomp_sizes(old_size)
        .into_iter()
        .zip(old_nodes.iter().copied())
        .collect();
    for (seg_size, seg_hash) in suffix.iter().copied().zip(suffix_nodes.iter().copied()) {
        stack.push((seg_size, seg_hash));
        while stack.len() >= 2 && stack[stack.len() - 1].0 == stack[stack.len() - 2].0 {
            let len = stack.len();
            let size = stack[len - 1]
                .0
                .checked_mul(2)
                .ok_or(KtError::MalformedEncoding("size overflow"))?;
            let merged = node_hash(&stack[len - 2].1, &stack[len - 1].1);
            stack.truncate(len - 2);
            stack.push((size, merged));
        }
    }
    let final_sizes: Vec<u64> = stack.iter().map(|(size, _)| *size).collect();
    if final_sizes != decomp_sizes(new_size) {
        return Err(KtError::MalformedEncoding("stack shape"));
    }
    let final_hashes: Vec<Hash> = stack.iter().map(|(_, hash)| *hash).collect();
    let folded_new = fold_right(&final_hashes).ok_or(KtError::MalformedEncoding("empty stack"))?;
    if &folded_new != new_root {
        return Err(KtError::VerificationFailed("new root mismatch"));
    }
    Ok(())
}
