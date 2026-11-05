use crate::atomic::atomic_write;
use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct VaultMetadata {
    pub version: u32,
    pub salt: [u8; 16],
    pub key_derivation_iterations: u32,
    pub key_derivation_memory_kb: u32,
    pub verification_hash: Vec<u8>,
}

impl VaultMetadata {
    pub fn new(salt: [u8; 16], verification_hash: Vec<u8>) -> Self {
        Self {
            version: 1,
            salt,
            key_derivation_iterations: 3,
            key_derivation_memory_kb: 65536,
            verification_hash,
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let serialized = serde_json::to_vec(self)?;
        atomic_write(path, &serialized)?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let content = std::fs::read(path)?;
        let metadata: VaultMetadata = serde_json::from_slice(&content)?;
        Ok(metadata)
    }
}
