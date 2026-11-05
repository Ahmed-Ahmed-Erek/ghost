//! **Deprecated Sender Keys group layer.**
//!
//! Superseded by [`crate::mls`] (RFC 9420 with the draft hybrid PQ ciphersuite
//! `MLS_128_MLKEM768X25519_AES128GCM_SHA256_Ed25519`). This module is retained
//! only so installations with pre-migration group state can still serialise and
//! read it; new groups must use [`crate::mls::MlsGroup`]. Legacy rows are
//! registered by `ghost_sovereign_core::db::migrate_legacy_group_state`.
//!
//! This is a documentation-level deprecation on purpose: the frozen Flutter/FFI
//! surface still drives these types until the cutover completes, so an attribute
//! `#[deprecated]` would fail the workspace's `-D warnings` build.

use crate::aead::{decrypt, encrypt};
use crate::error::{CryptoError, Result};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use zeroize::Zeroize;

const SENDER_KEY_MESSAGE_SEED: &[u8] = b"ghost-sender-key-msg";
const SENDER_KEY_CHAIN_SEED: &[u8] = b"ghost-sender-key-chain";
const TREE_PATH_SEED: &[u8] = b"ghost-tree-path-kdf-v1";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum GroupProtocolMode {
    SenderKeys,
    MlsTreeKem,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GroupMessage {
    pub sender_id: String,
    pub epoch: u64,
    pub iteration: u64,
    pub ciphertext: Vec<u8>,
    pub mode: GroupProtocolMode,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SenderKeyDistribution {
    pub group_id: String,
    pub sender_id: String,
    pub chain_id: u32,
    pub iteration: u64,
    pub chain_key: [u8; 32],
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SenderChain {
    pub chain_id: u32,
    pub iteration: u64,
    pub chain_key: [u8; 32],
    pub message_keys: HashMap<u64, [u8; 32]>,
}

impl SenderChain {
    pub fn new(chain_id: u32, seed: [u8; 32]) -> Self {
        Self {
            chain_id,
            iteration: 0,
            chain_key: seed,
            message_keys: HashMap::new(),
        }
    }

    pub fn ratchet_forward(&mut self) -> Result<[u8; 32]> {
        let next_iteration = self.iteration.checked_add(1).ok_or_else(|| {
            CryptoError::KeyDerivationFailed("Sender key iteration overflow".to_string())
        })?;
        let hk = Hkdf::<Sha256>::new(None, &self.chain_key);
        let mut msg_key = [0u8; 32];
        hk.expand(SENDER_KEY_MESSAGE_SEED, &mut msg_key)
            .map_err(|e| {
                CryptoError::KeyDerivationFailed(format!(
                    "HKDF expand failed for message key: {e:?}"
                ))
            })?;

        let mut next_chain_key = [0u8; 32];
        hk.expand(SENDER_KEY_CHAIN_SEED, &mut next_chain_key)
            .map_err(|e| {
                CryptoError::KeyDerivationFailed(format!("HKDF expand failed for chain key: {e:?}"))
            })?;

        self.chain_key = next_chain_key;
        self.iteration = next_iteration;
        Ok(msg_key)
    }

    pub fn get_key_for_iteration(&mut self, target_iteration: u64) -> Result<[u8; 32]> {
        if target_iteration == 0 {
            return Err(CryptoError::DecryptionFailed(
                "Invalid zero group message iteration".to_string(),
            ));
        }
        if target_iteration < self.iteration {
            return self.message_keys.remove(&target_iteration).ok_or_else(|| {
                CryptoError::DecryptionFailed("Message key already used or expired".to_string())
            });
        }

        if target_iteration - self.iteration > 2000 {
            return Err(CryptoError::DecryptionFailed(
                "Too many skipped group messages".to_string(),
            ));
        }

        while self.iteration < target_iteration - 1 {
            let key = self.ratchet_forward()?;
            self.message_keys.insert(self.iteration, key);
        }

        self.ratchet_forward()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MlsTreeNode {
    pub public_key: [u8; 32],
    pub secret: Option<[u8; 32]>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MlsTreeKem {
    pub group_id: String,
    pub epoch: u64,
    pub epoch_secret: [u8; 32],
    pub member_leaf_indices: HashMap<String, usize>,
    pub tree_nodes: Vec<Option<MlsTreeNode>>,
    #[serde(default)]
    active_path_leaf: usize,
}

impl MlsTreeKem {
    pub fn new(group_id: String, creator_id: String) -> Self {
        let mut initial_secret = [0u8; 32];
        OsRng.fill_bytes(&mut initial_secret);

        let mut member_indices = HashMap::new();
        member_indices.insert(creator_id, 0);

        let root_public_key: [u8; 32] = Sha256::digest(initial_secret).into();
        let root_node = MlsTreeNode {
            public_key: root_public_key,
            secret: Some(initial_secret),
        };

        Self {
            group_id,
            epoch: 1,
            epoch_secret: initial_secret,
            member_leaf_indices: member_indices,
            tree_nodes: vec![Some(root_node)],
            active_path_leaf: 0,
        }
    }

    pub fn add_member(&mut self, member_id: String) -> Result<[u8; 32]> {
        if self.member_leaf_indices.contains_key(&member_id) {
            return Err(CryptoError::InvalidKey(
                "Member is already present in the tree".to_string(),
            ));
        }
        let index = match self.member_leaf_indices.values().copied().max() {
            Some(max_index) => max_index.checked_add(1).ok_or_else(|| {
                CryptoError::KeyDerivationFailed("Tree leaf index overflow".to_string())
            })?,
            None => 0,
        };
        let previous_path_leaf = self.active_path_leaf;
        self.member_leaf_indices.insert(member_id.clone(), index);
        self.active_path_leaf = index;
        match self.advance_epoch() {
            Ok(secret) => Ok(secret),
            Err(error) => {
                self.member_leaf_indices.remove(&member_id);
                self.active_path_leaf = previous_path_leaf;
                Err(error)
            }
        }
    }

    pub fn remove_member(&mut self, member_id: &str) -> Result<Option<[u8; 32]>> {
        if let Some(index) = self.member_leaf_indices.remove(member_id) {
            let previous_path_leaf = self.active_path_leaf;
            if self.active_path_leaf == index {
                self.active_path_leaf = self
                    .member_leaf_indices
                    .values()
                    .copied()
                    .max()
                    .unwrap_or(0);
            }
            match self.advance_epoch() {
                Ok(secret) => Ok(Some(secret)),
                Err(error) => {
                    self.member_leaf_indices
                        .insert(member_id.to_string(), index);
                    self.active_path_leaf = previous_path_leaf;
                    Err(error)
                }
            }
        } else {
            Ok(None)
        }
    }

    pub fn advance_epoch(&mut self) -> Result<[u8; 32]> {
        self.derive_next_epoch_secret()
    }

    /// Rekey one leaf-to-root path in the indexed binary tree.
    ///
    /// Existing path nodes are updated in O(log N); tree growth is only
    /// required when membership crosses a power-of-two leaf boundary.
    pub fn derive_next_epoch_secret(&mut self) -> Result<[u8; 32]> {
        let next_epoch = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| CryptoError::KeyDerivationFailed("Tree epoch overflow".to_string()))?;
        let path_leaf = self.active_path_leaf;
        let leaf_count = path_leaf.checked_add(1).ok_or_else(|| {
            CryptoError::KeyDerivationFailed("Tree leaf index overflow".to_string())
        })?;
        let required_capacity = leaf_count.checked_next_power_of_two().ok_or_else(|| {
            CryptoError::KeyDerivationFailed("Tree capacity overflow".to_string())
        })?;
        let existing_capacity = if self.tree_nodes.len() <= 1 {
            1
        } else {
            self.tree_nodes.len().div_ceil(2)
        }
        .checked_next_power_of_two()
        .ok_or_else(|| {
            CryptoError::KeyDerivationFailed("Existing tree capacity overflow".to_string())
        })?;
        let capacity = required_capacity.max(existing_capacity);
        let node_count = capacity
            .checked_mul(2)
            .and_then(|count| count.checked_sub(1))
            .ok_or_else(|| CryptoError::KeyDerivationFailed("Tree size overflow".to_string()))?;
        let mut node_index = capacity - 1 + path_leaf;
        let mut path_secret = [0u8; 32];
        let mut path_nodes = Vec::with_capacity(capacity.trailing_zeros() as usize + 1);
        OsRng.fill_bytes(&mut path_secret);
        loop {
            let mut info =
                Vec::with_capacity(TREE_PATH_SEED.len() + self.group_id.len() + 8 + 8 + 8);
            info.extend_from_slice(TREE_PATH_SEED);
            info.extend_from_slice(&(self.group_id.len() as u64).to_be_bytes());
            info.extend_from_slice(self.group_id.as_bytes());
            info.extend_from_slice(&next_epoch.to_be_bytes());
            info.extend_from_slice(&(path_leaf as u64).to_be_bytes());
            info.extend_from_slice(&(node_index as u64).to_be_bytes());

            let hk = Hkdf::<Sha256>::new(Some(&self.epoch_secret), &path_secret);
            let mut node_secret = [0u8; 32];
            hk.expand(&info, &mut node_secret)
                .map_err(|_| CryptoError::HkdfFailed)?;
            path_secret.zeroize();
            path_secret = node_secret;
            let public_key: [u8; 32] = Sha256::digest(path_secret).into();
            path_nodes.push((
                node_index,
                MlsTreeNode {
                    public_key,
                    secret: Some(path_secret),
                },
            ));

            if node_index == 0 {
                break;
            }
            node_index = (node_index - 1) / 2;
        }

        self.tree_nodes.resize_with(node_count, || None);
        for (index, node) in path_nodes {
            self.tree_nodes[index] = Some(node);
        }
        self.epoch = next_epoch;
        self.epoch_secret.zeroize();
        self.epoch_secret = path_secret;
        Ok(self.epoch_secret)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HybridGroupSession {
    pub group_id: String,
    pub local_user_id: String,
    pub epoch: u64,
    pub members: HashSet<String>,
    pub sender_chains: HashMap<String, SenderChain>,
    pub our_sending_chain: SenderChain,
    pub mls_tree: MlsTreeKem,
}

impl HybridGroupSession {
    pub fn new(group_id: String, creator_id: String) -> Self {
        let mut members = HashSet::new();
        members.insert(creator_id.clone());

        let mut our_seed = [0u8; 32];
        OsRng.fill_bytes(&mut our_seed);
        let our_chain = SenderChain::new(1, our_seed);

        let mls = MlsTreeKem::new(group_id.clone(), creator_id.clone());

        Self {
            group_id,
            local_user_id: creator_id,
            epoch: 1,
            members,
            sender_chains: HashMap::new(),
            our_sending_chain: our_chain,
            mls_tree: mls,
        }
    }

    pub fn active_protocol_mode(&self) -> GroupProtocolMode {
        // MlsTreeKem is retained only for decoding legacy persisted sessions.
        // The current implementation does not implement MLS/TreeKEM, so do
        // not advertise or select it for new messages.
        GroupProtocolMode::SenderKeys
    }

    pub fn create_sender_key_distribution(&self) -> SenderKeyDistribution {
        SenderKeyDistribution {
            group_id: self.group_id.clone(),
            sender_id: self.local_user_id.clone(),
            chain_id: self.our_sending_chain.chain_id,
            iteration: self.our_sending_chain.iteration,
            chain_key: self.our_sending_chain.chain_key,
        }
    }

    pub fn process_sender_key_distribution(&mut self, dist: SenderKeyDistribution) -> Result<()> {
        if dist.group_id != self.group_id || !self.members.contains(&dist.sender_id) {
            return Err(CryptoError::SignatureVerificationFailed);
        }
        if let Some(current) = self.sender_chains.get(&dist.sender_id) {
            if dist.chain_id < current.chain_id {
                return Err(CryptoError::DecryptionFailed(
                    "Stale sender key distribution".to_string(),
                ));
            }
            if dist.chain_id == current.chain_id {
                if dist.iteration < current.iteration {
                    return Err(CryptoError::DecryptionFailed(
                        "Stale sender key distribution".to_string(),
                    ));
                }
                if dist.iteration == current.iteration && dist.chain_key == current.chain_key {
                    return Ok(());
                }
                if dist.iteration == current.iteration {
                    return Err(CryptoError::DecryptionFailed(
                        "Conflicting sender key distribution".to_string(),
                    ));
                }
            }
        }
        let chain = SenderChain {
            chain_id: dist.chain_id,
            iteration: dist.iteration,
            chain_key: dist.chain_key,
            message_keys: HashMap::new(),
        };
        self.sender_chains.insert(dist.sender_id, chain);
        Ok(())
    }

    pub fn add_member(&mut self, member_id: String) -> Result<()> {
        if self.members.contains(&member_id) {
            return Ok(());
        }
        let mut next = self.clone();
        next.members.insert(member_id.clone());
        next.mls_tree.add_member(member_id)?;
        next.advance_group_epoch()?;
        next.rotate_sending_chain()?;
        *self = next;
        Ok(())
    }

    pub fn remove_member(&mut self, member_id: &str) -> Result<()> {
        if !self.members.contains(member_id) {
            return Ok(());
        }
        let mut next = self.clone();
        next.members.remove(member_id);
        next.sender_chains.remove(member_id);
        next.mls_tree.remove_member(member_id)?;
        next.advance_group_epoch()?;
        next.rotate_sending_chain()?;
        *self = next;
        Ok(())
    }

    pub fn apply_membership_commit(
        &mut self,
        members: HashSet<String>,
        epoch: u64,
    ) -> Result<bool> {
        if !members.contains(&self.local_user_id) {
            return Err(CryptoError::DecryptionFailed(
                "Membership commit excludes this device".to_string(),
            ));
        }
        if epoch < self.epoch {
            return Err(CryptoError::DecryptionFailed(
                "Stale group membership commit".to_string(),
            ));
        }
        if epoch == self.epoch {
            if members == self.members {
                return Ok(false);
            }
            return Err(CryptoError::DecryptionFailed(
                "Conflicting group membership commit".to_string(),
            ));
        }

        let membership_changed = members != self.members;
        let mut next = self.clone();
        next.members = members;
        let active_members = next.members.clone();
        next.sender_chains
            .retain(|sender_id, _| active_members.contains(sender_id));
        next.rotate_sending_chain()?;
        next.epoch = epoch;
        *self = next;
        Ok(membership_changed)
    }

    fn advance_group_epoch(&mut self) -> Result<()> {
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| CryptoError::KeyDerivationFailed("Group epoch overflow".to_string()))?;
        Ok(())
    }

    fn rotate_sending_chain(&mut self) -> Result<()> {
        let chain_id = self
            .our_sending_chain
            .chain_id
            .checked_add(1)
            .ok_or_else(|| CryptoError::KeyDerivationFailed("Sender chain ID overflow".into()))?;
        self.our_sending_chain.chain_key.zeroize();
        for key in self.our_sending_chain.message_keys.values_mut() {
            key.zeroize();
        }
        let mut new_seed = [0u8; 32];
        OsRng.fill_bytes(&mut new_seed);
        self.our_sending_chain = SenderChain::new(chain_id, new_seed);
        Ok(())
    }

    pub fn encrypt_group_message(&mut self, plaintext: &[u8]) -> Result<GroupMessage> {
        let mode = self.active_protocol_mode();
        match mode {
            GroupProtocolMode::SenderKeys => {
                let key = self.our_sending_chain.ratchet_forward()?;
                let iteration = self.our_sending_chain.iteration;
                let mut aad = Vec::new();
                aad.extend_from_slice(self.group_id.as_bytes());
                aad.extend_from_slice(&self.epoch.to_be_bytes());
                aad.extend_from_slice(&iteration.to_be_bytes());
                aad.extend_from_slice(self.local_user_id.as_bytes());

                let ciphertext = encrypt(&key, plaintext, &aad)?;
                Ok(GroupMessage {
                    sender_id: self.local_user_id.clone(),
                    epoch: self.epoch,
                    iteration,
                    ciphertext,
                    mode,
                })
            }
            GroupProtocolMode::MlsTreeKem => {
                let key = self.mls_tree.epoch_secret;
                let mut aad = Vec::new();
                aad.extend_from_slice(self.group_id.as_bytes());
                aad.extend_from_slice(&self.mls_tree.epoch.to_be_bytes());
                aad.extend_from_slice(self.local_user_id.as_bytes());

                let ciphertext = encrypt(&key, plaintext, &aad)?;
                Ok(GroupMessage {
                    sender_id: self.local_user_id.clone(),
                    epoch: self.mls_tree.epoch,
                    iteration: 0,
                    ciphertext,
                    mode,
                })
            }
        }
    }

    pub fn decrypt_group_message(&mut self, msg: &GroupMessage) -> Result<Vec<u8>> {
        if msg.epoch != self.epoch {
            return Err(CryptoError::DecryptionFailed(format!(
                "Group epoch mismatch: expected {}, got {}",
                self.epoch, msg.epoch
            )));
        }
        match msg.mode {
            GroupProtocolMode::SenderKeys => {
                let mut chain =
                    self.sender_chains
                        .get(&msg.sender_id)
                        .cloned()
                        .ok_or_else(|| {
                            CryptoError::DecryptionFailed(format!(
                                "No sender key for peer {}",
                                msg.sender_id
                            ))
                        })?;

                let key = chain.get_key_for_iteration(msg.iteration)?;
                let mut aad = Vec::new();
                aad.extend_from_slice(self.group_id.as_bytes());
                aad.extend_from_slice(&msg.epoch.to_be_bytes());
                aad.extend_from_slice(&msg.iteration.to_be_bytes());
                aad.extend_from_slice(msg.sender_id.as_bytes());

                let plaintext = decrypt(&key, &msg.ciphertext, &aad)?;
                self.sender_chains.insert(msg.sender_id.clone(), chain);
                Ok(plaintext)
            }
            GroupProtocolMode::MlsTreeKem => {
                if msg.epoch != self.mls_tree.epoch {
                    return Err(CryptoError::DecryptionFailed(format!(
                        "MLS Epoch mismatch: expected {}, got {}",
                        self.mls_tree.epoch, msg.epoch
                    )));
                }
                let key = self.mls_tree.epoch_secret;
                let mut aad = Vec::new();
                aad.extend_from_slice(self.group_id.as_bytes());
                aad.extend_from_slice(&msg.epoch.to_be_bytes());
                aad.extend_from_slice(msg.sender_id.as_bytes());

                decrypt(&key, &msg.ciphertext, &aad)
            }
        }
    }
}

pub struct GroupSession {
    pub group_id: String,
    pub epoch: u64,
    pub group_key: [u8; 32],
    pub members: HashSet<String>,
}

impl GroupSession {
    pub fn new(group_id: String, creator_id: String, initial_key: [u8; 32]) -> Self {
        let mut members = HashSet::new();
        members.insert(creator_id);
        Self {
            group_id,
            epoch: 0,
            group_key: initial_key,
            members,
        }
    }

    pub fn add_member(&mut self, member_id: String) {
        self.members.insert(member_id);
    }

    pub fn remove_member(&mut self, member_id: &str) {
        self.members.remove(member_id);
    }

    pub fn update_key(&mut self, new_key: [u8; 32]) {
        self.group_key = new_key;
        self.epoch += 1;
    }

    pub fn encrypt_msg(&self, sender_id: String, plaintext: &[u8]) -> Result<GroupMessage> {
        let mut aad = Vec::new();
        aad.extend_from_slice(self.group_id.as_bytes());
        aad.extend_from_slice(&self.epoch.to_be_bytes());
        aad.extend_from_slice(sender_id.as_bytes());

        let ciphertext = encrypt(&self.group_key, plaintext, &aad)?;
        Ok(GroupMessage {
            sender_id,
            epoch: self.epoch,
            iteration: 0,
            ciphertext,
            mode: GroupProtocolMode::SenderKeys,
        })
    }

    pub fn decrypt_msg(&self, msg: &GroupMessage) -> Result<Vec<u8>> {
        if msg.epoch != self.epoch {
            return Err(CryptoError::DecryptionFailed(format!(
                "Epoch mismatch: expected {}, got {}",
                self.epoch, msg.epoch
            )));
        }

        let mut aad = Vec::new();
        aad.extend_from_slice(self.group_id.as_bytes());
        aad.extend_from_slice(&self.epoch.to_be_bytes());
        aad.extend_from_slice(msg.sender_id.as_bytes());

        decrypt(&self.group_key, &msg.ciphertext, &aad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sender_keys_round_trip() {
        let mut alice = HybridGroupSession::new("group-1".to_string(), "alice".to_string());
        let mut bob = HybridGroupSession::new("group-1".to_string(), "bob".to_string());

        alice.add_member("bob".to_string()).unwrap();
        bob.add_member("alice".to_string()).unwrap();

        let alice_dist = alice.create_sender_key_distribution();
        bob.process_sender_key_distribution(alice_dist).unwrap();

        let plaintext = b"Hello sovereign group!";
        let encrypted_msg = alice.encrypt_group_message(plaintext).unwrap();

        let decrypted = bob.decrypt_group_message(&encrypted_msg).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn large_group_does_not_select_unimplemented_mls() {
        let mut group = HybridGroupSession::new("large-group".to_string(), "admin".to_string());
        for i in 0..55 {
            group.add_member(format!("user_{}", i)).unwrap();
        }
        assert_eq!(group.active_protocol_mode(), GroupProtocolMode::SenderKeys);
    }

    #[test]
    fn membership_change_rotates_and_distributes_fresh_sender_key() {
        let mut alice = HybridGroupSession::new("group-rotation".to_string(), "alice".to_string());
        let mut bob = HybridGroupSession::new("group-rotation".to_string(), "bob".to_string());
        alice.add_member("bob".to_string()).unwrap();
        bob.add_member("alice".to_string()).unwrap();

        let initial_distribution = alice.create_sender_key_distribution();
        bob.process_sender_key_distribution(initial_distribution.clone())
            .unwrap();
        let initial_message = alice.encrypt_group_message(b"before rotation").unwrap();
        assert_eq!(
            bob.decrypt_group_message(&initial_message).unwrap(),
            b"before rotation"
        );

        let old_bob_chain_id = bob.our_sending_chain.chain_id;
        alice.add_member("carol".to_string()).unwrap();
        let membership = ["alice", "bob", "carol"]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert!(bob
            .apply_membership_commit(membership, alice.epoch)
            .unwrap());
        assert!(bob.our_sending_chain.chain_id > old_bob_chain_id);

        let rotated_distribution = alice.create_sender_key_distribution();
        assert!(rotated_distribution.chain_id > initial_distribution.chain_id);
        bob.process_sender_key_distribution(rotated_distribution)
            .unwrap();
        assert!(bob
            .process_sender_key_distribution(initial_distribution)
            .is_err());

        let rotated_message = alice.encrypt_group_message(b"after rotation").unwrap();
        assert_eq!(
            bob.decrypt_group_message(&rotated_message).unwrap(),
            b"after rotation"
        );
        assert!(bob.decrypt_group_message(&initial_message).is_err());
    }

    #[test]
    fn removed_member_cannot_decrypt_new_epoch_message() {
        let mut alice = HybridGroupSession::new("group-removal".to_string(), "alice".to_string());
        let mut bob = HybridGroupSession::new("group-removal".to_string(), "bob".to_string());
        alice.add_member("bob".to_string()).unwrap();
        alice.add_member("carol".to_string()).unwrap();

        let members: HashSet<String> = ["alice", "bob", "carol"]
            .into_iter()
            .map(str::to_string)
            .collect();
        bob.apply_membership_commit(members, alice.epoch).unwrap();
        bob.process_sender_key_distribution(alice.create_sender_key_distribution())
            .unwrap();
        let old_chain_id = bob.sender_chains["alice"].chain_id;

        let mut carol = HybridGroupSession::new("group-removal".to_string(), "carol".to_string());
        let members: HashSet<String> = ["alice", "bob", "carol"]
            .into_iter()
            .map(str::to_string)
            .collect();
        carol
            .apply_membership_commit(members.clone(), alice.epoch)
            .unwrap();
        carol
            .process_sender_key_distribution(alice.create_sender_key_distribution())
            .unwrap();

        alice.remove_member("bob").unwrap();
        let members: HashSet<String> = ["alice", "carol"].into_iter().map(str::to_string).collect();
        carol
            .apply_membership_commit(members.clone(), alice.epoch)
            .unwrap();
        carol
            .process_sender_key_distribution(alice.create_sender_key_distribution())
            .unwrap();
        assert!(bob.sender_chains["alice"].chain_id == old_chain_id);
        assert_ne!(alice.our_sending_chain.chain_id, old_chain_id);

        for next_epoch in 0..3 {
            if next_epoch > 0 {
                let future_epoch = alice.epoch + 1;
                assert!(!alice
                    .apply_membership_commit(members.clone(), future_epoch)
                    .unwrap());
                assert!(!carol
                    .apply_membership_commit(members.clone(), alice.epoch)
                    .unwrap());
                carol
                    .process_sender_key_distribution(alice.create_sender_key_distribution())
                    .unwrap();
            }

            let message = alice
                .encrypt_group_message(format!("post-removal-{next_epoch}").as_bytes())
                .unwrap();
            assert_eq!(
                carol.decrypt_group_message(&message).unwrap(),
                format!("post-removal-{next_epoch}").as_bytes()
            );

            // Even if the removed member learns each public epoch number, its
            // pre-removal sender key must not decrypt any future message.
            bob.epoch = message.epoch;
            let old_chain = bob.sender_chains["alice"].clone();
            assert!(bob.decrypt_group_message(&message).is_err());
            assert_eq!(bob.sender_chains["alice"], old_chain);
        }
    }

    #[test]
    fn epoch_advance_rotates_sender_key_even_when_membership_is_unchanged() {
        let mut alice = HybridGroupSession::new("group-rekey".to_string(), "alice".to_string());
        let initial_distribution = alice.create_sender_key_distribution();
        let initial_chain_key = initial_distribution.chain_key;
        let members = ["alice"].into_iter().map(str::to_string).collect();

        assert!(!alice.apply_membership_commit(members, 2).unwrap());

        let rotated_distribution = alice.create_sender_key_distribution();
        assert_eq!(
            rotated_distribution.chain_id,
            initial_distribution.chain_id + 1
        );
        assert_ne!(rotated_distribution.chain_key, initial_chain_key);
        assert_eq!(alice.epoch, 2);
    }

    #[test]
    fn rejected_membership_commit_preserves_session_state() {
        let mut bob = HybridGroupSession::new("group-atomic-commit".to_string(), "bob".to_string());
        bob.add_member("alice".to_string()).unwrap();
        bob.process_sender_key_distribution(SenderKeyDistribution {
            group_id: bob.group_id.clone(),
            sender_id: "alice".to_string(),
            chain_id: 4,
            iteration: 0,
            chain_key: [9u8; 32],
        })
        .unwrap();

        let epoch = bob.epoch;
        let members = bob.members.clone();
        let sending_chain = bob.our_sending_chain.clone();
        let sender_chains = bob.sender_chains.clone();
        let distribution = SenderKeyDistribution {
            group_id: bob.group_id.clone(),
            sender_id: bob.local_user_id.clone(),
            chain_id: bob.our_sending_chain.chain_id,
            iteration: bob.our_sending_chain.iteration,
            chain_key: bob.our_sending_chain.chain_key,
        };

        let excluded_members = ["alice"].into_iter().map(str::to_string).collect();
        assert!(bob
            .apply_membership_commit(excluded_members, epoch + 1)
            .is_err());
        let stale_members = bob.members.clone();
        assert!(bob
            .apply_membership_commit(stale_members, epoch - 1)
            .is_err());

        assert_eq!(bob.epoch, epoch);
        assert_eq!(bob.members, members);
        assert_eq!(bob.our_sending_chain, sending_chain);
        assert_eq!(bob.sender_chains, sender_chains);
        assert_eq!(
            bob.create_sender_key_distribution().chain_key,
            distribution.chain_key
        );
    }

    #[test]
    fn offline_member_applies_latest_commit_and_discards_removed_sender_keys() {
        let mut alice = HybridGroupSession::new("group-offline".to_string(), "alice".to_string());
        let mut bob = HybridGroupSession::new("group-offline".to_string(), "bob".to_string());
        alice.add_member("bob".to_string()).unwrap();
        alice.add_member("carol".to_string()).unwrap();
        bob.add_member("alice".to_string()).unwrap();
        bob.add_member("carol".to_string()).unwrap();
        bob.process_sender_key_distribution(SenderKeyDistribution {
            group_id: bob.group_id.clone(),
            sender_id: "carol".to_string(),
            chain_id: 1,
            iteration: 0,
            chain_key: [11u8; 32],
        })
        .unwrap();

        let old_epoch = bob.epoch;
        let old_chain_id = bob.our_sending_chain.chain_id;
        alice.remove_member("carol").unwrap();

        let members = ["alice", "bob"].into_iter().map(str::to_string).collect();
        assert!(bob.apply_membership_commit(members, alice.epoch).unwrap());
        assert!(bob.epoch > old_epoch);
        assert!(bob.our_sending_chain.chain_id > old_chain_id);
        assert!(!bob.sender_chains.contains_key("carol"));
    }

    #[test]
    fn failed_group_decryption_does_not_consume_sender_chain_key() {
        let mut alice = HybridGroupSession::new("group-atomic".to_string(), "alice".to_string());
        let mut bob = HybridGroupSession::new("group-atomic".to_string(), "bob".to_string());
        alice.add_member("bob".to_string()).unwrap();
        bob.add_member("alice".to_string()).unwrap();
        bob.process_sender_key_distribution(alice.create_sender_key_distribution())
            .unwrap();
        let message = alice.encrypt_group_message(b"valid").unwrap();
        let mut forged = message.clone();
        forged.ciphertext[0] ^= 1;
        assert!(bob.decrypt_group_message(&forged).is_err());
        assert_eq!(bob.decrypt_group_message(&message).unwrap(), b"valid");
    }

    #[test]
    fn replayed_and_out_of_order_old_messages_preserve_receiver_state() {
        let mut alice = HybridGroupSession::new("group-replay".to_string(), "alice".to_string());
        let mut bob = HybridGroupSession::new("group-replay".to_string(), "bob".to_string());
        alice.add_member("bob".to_string()).unwrap();
        bob.add_member("alice".to_string()).unwrap();
        bob.process_sender_key_distribution(alice.create_sender_key_distribution())
            .unwrap();

        let first = alice.encrypt_group_message(b"first").unwrap();
        let second = alice.encrypt_group_message(b"second").unwrap();
        let third = alice.encrypt_group_message(b"third").unwrap();

        assert_eq!(bob.decrypt_group_message(&second).unwrap(), b"second");
        assert_eq!(bob.decrypt_group_message(&first).unwrap(), b"first");

        let state_after_valid_out_of_order = bob.sender_chains["alice"].clone();
        assert!(bob.decrypt_group_message(&first).is_err());
        assert_eq!(bob.sender_chains["alice"], state_after_valid_out_of_order);

        assert!(bob.decrypt_group_message(&second).is_err());
        assert_eq!(bob.sender_chains["alice"], state_after_valid_out_of_order);

        assert_eq!(bob.decrypt_group_message(&third).unwrap(), b"third");
    }

    #[test]
    fn sender_iteration_zero_and_overflow_are_rejected_without_state_change() {
        let mut chain = SenderChain::new(1, [5u8; 32]);
        assert!(chain.get_key_for_iteration(0).is_err());
        chain.iteration = u64::MAX;
        let previous_key = chain.chain_key;
        assert!(chain.ratchet_forward().is_err());
        assert_eq!(chain.chain_key, previous_key);
        assert_eq!(chain.iteration, u64::MAX);
    }

    #[test]
    fn large_group_sender_key_round_trip() {
        let mut sender = HybridGroupSession::new("large-group".to_string(), "admin".to_string());
        for i in 0..55 {
            sender.add_member(format!("user_{}", i)).unwrap();
        }
        assert_eq!(sender.active_protocol_mode(), GroupProtocolMode::SenderKeys);
        let mut receiver =
            HybridGroupSession::new("large-group".to_string(), "receiver".to_string());
        receiver.add_member("admin".to_string()).unwrap();
        receiver.epoch = sender.epoch;
        receiver
            .process_sender_key_distribution(sender.create_sender_key_distribution())
            .unwrap();
        let plaintext = b"Broadcast to 55+ participants!";
        let msg = sender.encrypt_group_message(plaintext).unwrap();
        let decrypted = receiver.decrypt_group_message(&msg).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn tree_epoch_derivation_rekeys_only_a_binary_leaf_to_root_path() {
        let mut tree = MlsTreeKem::new("tree-path".to_string(), "member-0".to_string());
        tree.add_member("member-1".to_string()).unwrap();
        tree.add_member("member-2".to_string()).unwrap();
        tree.add_member("member-3".to_string()).unwrap();

        let old_epoch = tree.epoch;
        let old_keys: Vec<Option<[u8; 32]>> = tree
            .tree_nodes
            .iter()
            .map(|node| node.as_ref().map(|node| node.public_key))
            .collect();
        let old_secret = tree.epoch_secret;
        let next_secret = tree.derive_next_epoch_secret().unwrap();
        assert_eq!(tree.epoch, old_epoch + 1);
        assert_ne!(next_secret, old_secret);
        assert_eq!(tree.tree_nodes.len(), 7);

        let changed: Vec<usize> = tree
            .tree_nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| {
                let current = node.as_ref().map(|node| node.public_key);
                (current != old_keys.get(index).copied().flatten()).then_some(index)
            })
            .collect();
        assert_eq!(changed, vec![0, 2, 6]);
    }

    #[test]
    fn removed_leaf_indices_are_not_reused() {
        let mut tree = MlsTreeKem::new("tree-indices".to_string(), "member-0".to_string());
        tree.add_member("member-1".to_string()).unwrap();
        tree.add_member("member-2".to_string()).unwrap();
        tree.remove_member("member-1").unwrap();
        tree.add_member("member-3".to_string()).unwrap();
        assert_eq!(tree.member_leaf_indices["member-2"], 2);
        assert_eq!(tree.member_leaf_indices["member-3"], 3);
    }
}
