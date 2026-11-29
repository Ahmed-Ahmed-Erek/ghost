use crate::atomic::atomic_write;
use crate::crypto::{decrypt_store_data, encrypt_store_data};
use crate::error::{Result, StoreError};
use crate::vault_meta::VaultMetadata;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use zeroize::{Zeroize, ZeroizeOnDrop};

#[derive(Serialize, Deserialize, Clone, Debug, Zeroize, ZeroizeOnDrop)]
pub struct StoredSession {
    pub peer_id: String,
    pub root_key: [u8; 32],
    pub n_send: u32,
    pub n_recv: u32,
    pub p_n_send: u32,
    pub remote_dh_pub: Option<[u8; 32]>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct StoreData {
    pub sessions: HashMap<String, StoredSession>,
    pub local_identity_seed: Option<[u8; 32]>,
}

pub struct SessionStore {
    file_path: PathBuf,
    master_key: [u8; 32],
    pub data: StoreData,
}

impl SessionStore {
    pub fn create_new(file_path: &Path, master_key: [u8; 32]) -> Result<Self> {
        let meta_path = file_path.with_extension("meta");
        let mut salt = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut salt);

        let verification_hash = core_crypto::encrypt(&master_key, b"GHOST-STORE-VERIFY", &[])?;
        let metadata = VaultMetadata::new(salt, verification_hash);
        metadata.save(&meta_path)?;

        let store = Self {
            file_path: file_path.to_path_buf(),
            master_key,
            data: StoreData::default(),
        };
        store.save()?;
        Ok(store)
    }

    pub fn load_existing(file_path: &Path, master_key: [u8; 32]) -> Result<Self> {
        let meta_path = file_path.with_extension("meta");
        let metadata = VaultMetadata::load(&meta_path)?;

        // Verify key is correct
        let dec = core_crypto::decrypt(&master_key, &metadata.verification_hash, &[]);
        match dec {
            Ok(plaintext) if plaintext == b"GHOST-STORE-VERIFY" => {}
            _ => {
                return Err(StoreError::InvalidVault(
                    "Invalid PIN / master key".to_string(),
                ));
            }
        }

        let encrypted_content = std::fs::read(file_path)?;
        let plaintext_content = decrypt_store_data(&master_key, &encrypted_content)?;
        let data: StoreData = serde_json::from_slice(&plaintext_content)?;

        Ok(Self {
            file_path: file_path.to_path_buf(),
            master_key,
            data,
        })
    }

    pub fn save(&self) -> Result<()> {
        let plaintext = serde_json::to_vec(&self.data)?;
        let ciphertext = encrypt_store_data(&self.master_key, &plaintext)?;
        atomic_write(&self.file_path, &ciphertext)?;
        Ok(())
    }

    // TODO(phase3): set_session rewrites the encrypted store on every update
    // (O(N) per write, O(N^2) across N writes); a journal/WAL plus compaction
    // requires a separately reviewed storage migration.
    pub fn set_session(&mut self, session: StoredSession) -> Result<()> {
        self.data.sessions.insert(session.peer_id.clone(), session);
        self.save()?;
        Ok(())
    }

    pub fn get_session(&self, peer_id: &str) -> Option<&StoredSession> {
        self.data.sessions.get(peer_id)
    }

    pub fn remove_session(&mut self, peer_id: &str) -> Result<()> {
        if let Some(mut sess) = self.data.sessions.remove(peer_id) {
            // Scrub private key material before dropping
            sess.zeroize();
            self.save()?;
        }
        Ok(())
    }
}

impl Drop for SessionStore {
    fn drop(&mut self) {
        self.master_key.zeroize();
        // Zeroize all session keys in memory
        for sess in self.data.sessions.values_mut() {
            sess.zeroize();
        }
    }
}
