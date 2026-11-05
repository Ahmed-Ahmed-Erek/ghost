//! Runtime KT store: the application side of `p2p_network::kt_gossip::KtStore`.
//!
//! Backed by the single shared SQLCipher connection (`crate::db::get_db()`);
//! this module never opens its own handle. Rows hold public gossip data — STHs
//! are self-authenticating Ed25519 signatures and cached proofs re-verify on
//! every use — so at-rest protection is the file-level SQLCipher seal, not
//! per-value AEAD: encrypting already-public, signature-bound rows would add
//! no security, only failure modes.

use std::sync::{Arc, Mutex};

use p2p_network::kt_gossip::{KtGossipError, KtStore as KtStoreTrait};
use p2p_network::protocol::{KtSthEnvelope, StoredSth};
use rusqlite::{Connection, OptionalExtension};

#[derive(Debug, thiserror::Error)]
pub enum KtStoreError {
    #[error("Database is not initialized")]
    DatabaseNotInitialized,
    #[error("KT store lock poisoned")]
    LockPoisoned,
    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("KT tree size out of range")]
    TreeSizeOutOfRange,
}

type StoreResult<T> = std::result::Result<T, KtStoreError>;

/// Append-only KT state plus quarantine marks, on the shared database.
pub struct KtStore {
    db: Arc<Mutex<Connection>>,
}

impl KtStore {
    /// Attach to the initialized global database.
    pub fn new() -> StoreResult<Self> {
        let db = crate::db::get_db().ok_or(KtStoreError::DatabaseNotInitialized)?;
        Ok(Self { db })
    }

    fn lock(&self) -> StoreResult<std::sync::MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|_| KtStoreError::LockPoisoned)
    }

    /// Largest stored `tree_size` for `mirror_id`, if any.
    pub fn stored_tree_size(&self, mirror_id: &[u8]) -> StoreResult<Option<u64>> {
        let conn = self.lock()?;
        let size: Option<i64> = conn.query_row(
            "SELECT MAX(tree_size) FROM kt_tree_heads WHERE mirror_id = ?1",
            rusqlite::params![mirror_id],
            |row| row.get(0),
        )?;
        size.map(|value| u64::try_from(value).map_err(|_| KtStoreError::TreeSizeOutOfRange))
            .transpose()
    }

    /// Insert an STH. Plain `INSERT`: a duplicate `(mirror_id, tree_size)`
    /// fails on the PRIMARY KEY instead of silently overwriting, so replays
    /// and conflicts surface as errors (fail-closed replay rule).
    pub fn upsert_sth(&self, envelope: &KtSthEnvelope) -> StoreResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO kt_tree_heads
                (mirror_id, tree_size, root_hash, signature, timestamp_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                envelope.mirror_id,
                envelope.sth.tree_size as i64,
                envelope.sth.root.to_vec(),
                envelope.sth.signature,
                envelope.sth.timestamp_ms as i64,
            ],
        )?;
        Ok(())
    }

    /// Record a quarantine with exact sizes. `INSERT OR REPLACE`: quarantine
    /// is a monotone state (only explicit user action clears it), so
    /// re-recording is idempotent, never a downgrade.
    pub fn quarantine(
        &self,
        mirror_id: &[u8],
        expected_size: u64,
        received_size: u64,
        now_ms: i64,
    ) -> StoreResult<()> {
        let conn = self.lock()?;
        conn.execute(
            "INSERT OR REPLACE INTO kt_quarantine
                (mirror_id, expected_size, received_size, quarantined_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                mirror_id,
                expected_size as i64,
                received_size as i64,
                now_ms
            ],
        )?;
        Ok(())
    }

    /// Whether the mirror is currently quarantined.
    pub fn is_quarantined(&self, mirror_id: &[u8]) -> StoreResult<bool> {
        let conn = self.lock()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM kt_quarantine WHERE mirror_id = ?1",
            rusqlite::params![mirror_id],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    /// Every known mirror with its latest size and quarantine flag.
    pub fn mirror_status(&self) -> StoreResult<Vec<(Vec<u8>, u64, bool)>> {
        let ids: Vec<Vec<u8>> = {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT mirror_id FROM kt_tree_heads
                     UNION
                     SELECT mirror_id FROM kt_quarantine",
            )?;
            let mut ids: Vec<Vec<u8>> = Vec::new();
            let rows = stmt.query_map([], |row| row.get::<_, Vec<u8>>(0))?;
            for row in rows {
                ids.push(row?);
            }
            ids
        };
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push((
                id.clone(),
                self.stored_tree_size(&id)?.unwrap_or(0),
                self.is_quarantined(&id)?,
            ));
        }
        Ok(out)
    }
}

impl KtStoreTrait for KtStore {
    fn max_tree_size(&self, mirror_id: &[u8]) -> Result<Option<u64>, KtGossipError> {
        self.stored_tree_size(mirror_id)
            .map_err(|error| KtGossipError::Store(error.to_string()))
    }

    fn load_sth(
        &self,
        mirror_id: &[u8],
        tree_size: u64,
    ) -> Result<Option<StoredSth>, KtGossipError> {
        let conn = self
            .lock()
            .map_err(|error| KtGossipError::Store(error.to_string()))?;
        let row: Option<(Vec<u8>, Vec<u8>, i64)> = conn
            .query_row(
                "SELECT root_hash, signature, timestamp_ms FROM kt_tree_heads
                 WHERE mirror_id = ?1 AND tree_size = ?2",
                rusqlite::params![mirror_id, tree_size as i64],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|error| KtGossipError::Store(error.to_string()))?;
        match row {
            None => Ok(None),
            Some((root, signature, timestamp_ms)) => {
                if root.len() != 32 || signature.len() != 64 {
                    return Err(KtGossipError::Store("bad stored STH length".to_string()));
                }
                let mut root_arr = [0u8; 32];
                root_arr.copy_from_slice(&root);
                let timestamp_ms = u64::try_from(timestamp_ms)
                    .map_err(|_| KtGossipError::Store("bad stored timestamp".to_string()))?;
                Ok(Some(StoredSth {
                    tree_size,
                    root: root_arr,
                    timestamp_ms,
                    signature,
                }))
            }
        }
    }

    fn store_sth(&mut self, mirror_id: &[u8], sth: &StoredSth) -> Result<(), KtGossipError> {
        self.upsert_sth(&KtSthEnvelope {
            mirror_id: mirror_id.to_vec(),
            sth: sth.clone(),
        })
        .map_err(|error| KtGossipError::Store(error.to_string()))
    }

    fn quarantine_mirror(&mut self, mirror_id: &[u8], _reason: &str) -> Result<(), KtGossipError> {
        // Marker row only: precise (expected, received) sizes arrive through
        // the KtMirrorDiverged event path, which records them with
        // `quarantine()`. The marker alone already fail-closes fetches.
        let current = self
            .stored_tree_size(mirror_id)
            .map_err(|error| KtGossipError::Store(error.to_string()))?
            .unwrap_or(0);
        let now = chrono::Utc::now().timestamp_millis();
        self.quarantine(mirror_id, current, current, now)
            .map_err(|error| KtGossipError::Store(error.to_string()))
    }

    fn is_quarantined(&self, mirror_id: &[u8]) -> Result<bool, KtGossipError> {
        self.is_quarantined(mirror_id)
            .map_err(|error| KtGossipError::Store(error.to_string()))
    }

    fn last_seen_ms(&self, mirror_id: &[u8]) -> Result<Option<u64>, KtGossipError> {
        let conn = self
            .lock()
            .map_err(|error| KtGossipError::Store(error.to_string()))?;
        let seen: Option<i64> = conn
            .query_row(
                "SELECT last_seen_ms FROM kt_seen WHERE mirror_id = ?1",
                rusqlite::params![mirror_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| KtGossipError::Store(error.to_string()))?;
        seen.map(|value| {
            u64::try_from(value).map_err(|_| KtGossipError::Store("bad seen time".to_string()))
        })
        .transpose()
    }

    fn record_seen(&mut self, mirror_id: &[u8], now_ms: u64) -> Result<(), KtGossipError> {
        let conn = self
            .lock()
            .map_err(|error| KtGossipError::Store(error.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO kt_seen (mirror_id, last_seen_ms) VALUES (?1, ?2)",
            rusqlite::params![mirror_id, now_ms as i64],
        )
        .map_err(|error| KtGossipError::Store(error.to_string()))?;
        Ok(())
    }
}
