#![allow(clippy::too_many_arguments, clippy::type_complexity)]

use base64::engine::general_purpose;
use base64::Engine;
// core_crypto::aead (single XChaCha20Poly1305 implementation).
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use once_cell::sync::OnceCell;
use rand::rngs::OsRng;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::Sha256;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use zeroize::{Zeroize, Zeroizing};

pub use crate::api::ApiResult;
use crate::backup;

pub use crate::backup::{
    chunk_backup_blob, decode_backup_blob, derive_backup_key_from_mnemonic, encode_backup_blob,
    generate_backup_mnemonic, join_backup_blob_chunks,
};

type HmacSha256 = Hmac<Sha256>;

pub struct DbChatMessage {
    pub sender: String,
    pub text: String,
}

/// Persist a one-time device-pairing claim so process restarts cannot reopen a
/// still-valid QR or pairing request.
pub fn claim_device_pairing_id(pairing_id: &str, expires_at_ms: i64) -> Result<(), String> {
    if uuid::Uuid::parse_str(pairing_id).is_err() {
        return Err("Invalid device pairing ID".to_string());
    }
    let now = chrono::Utc::now().timestamp_millis();
    if expires_at_ms <= now {
        return Err("Device pairing ID is expired".to_string());
    }
    let database = DB
        .get()
        .ok_or_else(|| "Database not initialized".to_string())?;
    let mut connection = database.lock().map_err(|error| error.to_string())?;
    let transaction = connection
        .transaction()
        .map_err(|error| format!("Could not begin device pairing claim: {error}"))?;
    transaction
        .execute(
            "DELETE FROM claimed_device_pairings WHERE expires_at <= ?1",
            params![now],
        )
        .map_err(|error| format!("Could not expire old device pairing claims: {error}"))?;
    let inserted = transaction
        .execute(
            "INSERT OR IGNORE INTO claimed_device_pairings (pairing_id, expires_at) VALUES (?1, ?2)",
            params![pairing_id, expires_at_ms],
        )
        .map_err(|error| format!("Could not claim device pairing ID: {error}"))?;
    if inserted != 1 {
        return Err("Device pairing ID was already used".to_string());
    }
    transaction
        .commit()
        .map_err(|error| format!("Could not persist device pairing claim: {error}"))
}

pub struct DbGroup {
    pub group_id: String,
    pub group_name: String,
    pub owner_id: String,
    pub group_key_id: String,
    pub group_key_rotation: i64,
    pub epoch: u64,
}

static DB: OnceCell<Arc<Mutex<Connection>>> = OnceCell::new();
static DB_PATH: OnceCell<String> = OnceCell::new();
static DB_KEY: OnceCell<Zeroizing<[u8; 32]>> = OnceCell::new();
static BACKUP_RESTORE_LOCK: Mutex<()> = Mutex::new(());
const RECEIVED_MESSAGE_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

pub(crate) type ProfileRecord = (
    String,
    String,
    String,
    String,
    bool,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<Vec<u8>>,
    String,
    i64,
);

pub(crate) type ActiveSessionRow = (String, String, String, Vec<u8>, Vec<u8>, Option<Vec<u8>>);

pub(crate) struct StagedBackup {
    path: PathBuf,
    connection: Option<Connection>,
}

impl Drop for StagedBackup {
    fn drop(&mut self) {
        self.connection.take();
        if let Err(error) = std::fs::remove_file(&self.path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                log::error!(
                    "Unable to remove staged backup database {}: {error}",
                    self.path.display()
                );
            }
        }
    }
}

impl StagedBackup {
    pub(crate) fn load_profile(&self) -> Result<Option<ProfileRecord>, String> {
        let connection = self
            .connection
            .as_ref()
            .ok_or_else(|| "Staged backup connection is unavailable".to_string())?;
        load_profile_from_connection(connection)
    }

    pub(crate) fn active_session_keys(&self) -> Result<Vec<ActiveSessionRow>, String> {
        let connection = self
            .connection
            .as_ref()
            .ok_or_else(|| "Staged backup connection is unavailable".to_string())?;
        get_active_session_keys_from_connection(connection)
    }

    pub(crate) fn activate<F>(mut self, on_activated: F) -> ApiResult<()>
    where
        F: FnOnce(),
    {
        let _restore_guard = BACKUP_RESTORE_LOCK
            .lock()
            .map_err(|error| format!("Backup restore lock poisoned: {error}"))?;
        let db_path = DB_PATH
            .get()
            .ok_or_else(|| "Database path unavailable".to_string())?;
        let database = DB
            .get()
            .ok_or_else(|| "Database is not initialized".to_string())?;
        let mut live_connection = database
            .lock()
            .map_err(|error| format!("Database lock poisoned: {error}"))?;

        if self.connection.is_none() {
            return Err("Staged backup connection is unavailable".to_string());
        }
        live_connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")
            .map_err(|error| format!("Unable to prepare active database for restore: {error}"))?;

        let rollback_path = unique_sibling_path(db_path, "restore-rollback");
        copy_file_synced(Path::new(db_path), &rollback_path)
            .map_err(|error| format!("Unable to stage database rollback copy: {error}"))?;
        let rollback_connection =
            match open_database(&rollback_path, DB_KEY.get().map(|key| key.as_ref())) {
                Ok(connection) => connection,
                Err(error) => {
                    remove_file_report(&rollback_path);
                    return Err(format!("Unable to open database rollback copy: {error}"));
                }
            };
        let rollback_integrity_result =
            rollback_connection
                .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0));
        let rollback_integrity = match rollback_integrity_result {
            Ok(integrity) => integrity,
            Err(error) => {
                drop(rollback_connection);
                remove_file_report(&rollback_path);
                return Err(format!(
                    "Unable to validate database rollback copy: {error}"
                ));
            }
        };
        if rollback_integrity != "ok" {
            drop(rollback_connection);
            remove_file_report(&rollback_path);
            return Err(format!(
                "Active database rollback copy is corrupt: {rollback_integrity}"
            ));
        }

        #[cfg(test)]
        if take_restore_failpoint(RestoreFailpoint::BeforeSwap) {
            drop(rollback_connection);
            remove_file_report(&rollback_path);
            return Err("Injected failure before database activation".to_string());
        }

        let staged_connection = self
            .connection
            .take()
            .ok_or_else(|| "Staged backup connection is unavailable".to_string())?;
        drop(staged_connection);
        if let Some(key) = DB_KEY.get() {
            let encrypted = encrypt_legacy_database(
                &self.path,
                key.as_ref(),
                "restored backup database is plaintext",
            )
            .map_err(|error| format!("Unable to encrypt restored database: {error}"))?;
            drop(encrypted);
        }
        if let Err(error) = std::fs::rename(&self.path, db_path) {
            drop(rollback_connection);
            remove_file_report(&rollback_path);
            return Err(format!("Unable to activate staged database: {error}"));
        }

        let replacement_connection = match open_database(
            db_path,
            DB_KEY.get().map(|key| key.as_ref()),
        ) {
            Ok(connection) => connection,
            Err(error) => {
                if let Err(rollback_error) = std::fs::rename(&rollback_path, db_path) {
                    *live_connection = rollback_connection;
                    return Err(format!(
                        "Unable to open activated database ({error}); rollback file replacement failed: {rollback_error}"
                    ));
                }
                *live_connection = rollback_connection;
                return Err(format!(
                    "Unable to open activated database; previous database restored: {error}"
                ));
            }
        };

        #[cfg(test)]
        if take_restore_failpoint(RestoreFailpoint::AfterSwap) {
            drop(replacement_connection);
            if let Err(rollback_error) = std::fs::rename(&rollback_path, db_path) {
                *live_connection = rollback_connection;
                return Err(format!(
                    "Injected failure after database activation; in-memory database was restored, but rollback file replacement failed: {rollback_error}"
                ));
            }
            *live_connection = rollback_connection;
            return Err(
                "Injected failure after database activation; previous database restored".into(),
            );
        }

        *live_connection = replacement_connection;
        on_activated();

        drop(rollback_connection);
        remove_file_report(&rollback_path);
        Ok(())
    }
}

fn unique_sibling_path(path: &str, suffix: &str) -> PathBuf {
    Path::new(path).with_extension(format!("{suffix}-{}.tmp", uuid::Uuid::new_v4()))
}

fn copy_file_synced(source: &Path, destination: &Path) -> std::io::Result<()> {
    let result = (|| {
        let mut input = std::fs::File::open(source)?;
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        std::io::copy(&mut input, &mut output)?;
        output.sync_all()
    })();
    if result.is_err() {
        remove_file_report(destination);
    }
    result
}

fn remove_file_report(path: &Path) {
    if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            log::error!(
                "Unable to remove backup restore artifact {}: {error}",
                path.display()
            );
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestoreFailpoint {
    AfterDecrypt,
    AfterStageWrite,
    AfterIntegrityCheck,
    BeforeSwap,
    AfterSwap,
}

#[cfg(test)]
static RESTORE_FAILPOINT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(test)]
pub(crate) fn set_restore_failpoint(failpoint: RestoreFailpoint) {
    use std::sync::atomic::Ordering;
    let value = match failpoint {
        RestoreFailpoint::AfterDecrypt => 1,
        RestoreFailpoint::AfterStageWrite => 2,
        RestoreFailpoint::AfterIntegrityCheck => 3,
        RestoreFailpoint::BeforeSwap => 4,
        RestoreFailpoint::AfterSwap => 5,
    };
    RESTORE_FAILPOINT.store(value, Ordering::SeqCst);
}

#[cfg(test)]
fn take_restore_failpoint(failpoint: RestoreFailpoint) -> bool {
    use std::sync::atomic::Ordering;
    let value = match failpoint {
        RestoreFailpoint::AfterDecrypt => 1,
        RestoreFailpoint::AfterStageWrite => 2,
        RestoreFailpoint::AfterIntegrityCheck => 3,
        RestoreFailpoint::BeforeSwap => 4,
        RestoreFailpoint::AfterSwap => 5,
    };
    RESTORE_FAILPOINT
        .compare_exchange(value, 0, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
}

pub fn database_path() -> Option<String> {
    DB_PATH.get().cloned()
}

/// Serializes suites that touch the process-global database in tests, so
/// export/import-style path swaps cannot interleave with sibling suites.
#[cfg(test)]
pub(crate) static GLOBAL_DB_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Test helper: initialize the global DB if no suite has yet; tolerate a
/// sibling suite having won the OnceCell race (schema is identical).
#[cfg(test)]
pub(crate) fn test_init_db(path: String) {
    if let Err(e) = db_init(path) {
        if !e.contains("already initialized") {
            panic!("db_init failed: {e}");
        }
    }
}

pub fn get_db() -> Option<Arc<Mutex<Connection>>> {
    DB.get().cloned()
}

/// Atomically claim a message ID so replayed messages remain rejected after
/// the process restarts. The unique constraint makes concurrent claims safe.
pub fn claim_received_message(message_id: &str) -> Result<bool, String> {
    let conn = DB
        .get()
        .ok_or_else(|| r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let inserted = conn
        .execute(
            "INSERT OR IGNORE INTO received_message_ids (message_id, received_at) VALUES (?1, ?2)",
            params![message_id, chrono::Utc::now().timestamp_millis()],
        )
        .map_err(|e| e.to_string())?;
    let cutoff = chrono::Utc::now().timestamp_millis() - RECEIVED_MESSAGE_RETENTION_MS;
    conn.execute(
        "DELETE FROM received_message_ids WHERE received_at < ?1",
        params![cutoff],
    )
    .map_err(|e| e.to_string())?;
    Ok(inserted == 1)
}

/// Check the durable inbox deduplication index before attempting ratchet
/// decryption. This allows retries after inbox commit but before remote ack.
pub fn has_received_message(message_id: &str) -> Result<bool, String> {
    let conn = DB
        .get()
        .ok_or_else(|| r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM received_message_ids WHERE message_id = ?1)",
        [message_id],
        |row| row.get(0),
    )
    .map_err(|e| e.to_string())
}

pub fn get_received_message_content(message_id: &str) -> Result<Option<Vec<u8>>, String> {
    let conn = DB
        .get()
        .ok_or_else(|| r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT plaintext FROM received_message_content WHERE message_id = ?1",
        [message_id],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| e.to_string())
}

/// Atomically persist an authenticated inbox envelope and its durable
/// duplicate claim. Returns false if the message ID was already committed.
pub fn store_received_message_envelope(
    message_id: &str,
    sender_id: &str,
    recipient_id: &str,
    conversation_id: &str,
    timestamp: i64,
    sequence_number: u64,
    encrypted_payload: &[u8],
    signature: &[u8],
    session_key_id: &str,
    decrypted_content: &[u8],
    ratchet_local_id: &str,
    ratchet_peer_id: &str,
    ratchet_root_key: &[u8],
    ratchet_chain_key: &[u8],
    ratchet_state: &[u8],
) -> Result<bool, String> {
    let sequence_number = i64::try_from(sequence_number)
        .map_err(|_| "Message sequence exceeds SQLite INTEGER range".to_string())?;
    let conn = DB
        .get()
        .ok_or_else(|| r#"Database not initialized "#.to_string())?;
    let mut conn = conn.lock().map_err(|e| e.to_string())?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;

    let already_received: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM received_message_ids WHERE message_id = ?1)",
            [message_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if already_received {
        return Ok(false);
    }

    let now = chrono::Utc::now().timestamp_millis();
    // This helper stores an incoming message: recipient_id is the local user,
    // while sender_id is the remote peer that owns this conversation.
    tx.execute(
        "INSERT OR IGNORE INTO conversations (conversation_id, peer_id, updated_at)
         VALUES (?1, ?2, ?3)",
        params![conversation_id, sender_id, now],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO message_envelopes
         (message_id, sender_id, recipient_id, conversation_id, timestamp, sequence_number,
          encrypted_payload, nonce, signature, session_key_id, delivery_status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, X'', ?8, ?9, 'delivered')",
        params![
            message_id,
            sender_id,
            recipient_id,
            conversation_id,
            timestamp,
            sequence_number,
            encrypted_payload,
            signature,
            session_key_id
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO received_message_ids (message_id, received_at) VALUES (?1, ?2)",
        params![message_id, now],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO received_message_content (message_id, plaintext) VALUES (?1, ?2)",
        params![message_id, decrypted_content],
    )
    .map_err(|e| e.to_string())?;
    let delivery = serde_json::json!({
        "type": "mailbox_delivery",
        "message_id": message_id,
        "plaintext": general_purpose::STANDARD.encode(decrypted_content),
    })
    .to_string();
    tx.execute(
        "INSERT INTO dart_outbox_spool (message, created_at, delivered, dedup_key)
         VALUES (?1, ?2, 0, ?3)",
        params![delivery, now, format!("mailbox:{message_id}")],
    )
    .map_err(|e| e.to_string())?;
    if ratchet_root_key.len() <= 24 + 16
        || ratchet_chain_key.len() < 24 + 16
        || ratchet_state.len() <= 24 + 16
    {
        return Err("Ratchet state and keys must be encrypted before persistence".to_string());
    }
    tx.execute(
        "INSERT OR REPLACE INTO session_keys
         (session_id, sender_id, recipient_id, root_key, chain_key, created_at,
          expires_at, status, dh_ephemeral_private)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', ?8)",
        params![
            session_key_id,
            ratchet_local_id,
            ratchet_peer_id,
            ratchet_root_key,
            ratchet_chain_key,
            now,
            now + 30 * 24 * 3600 * 1000,
            ratchet_state
        ],
    )
    .map_err(|e| e.to_string())?;
    let cutoff = now - RECEIVED_MESSAGE_RETENTION_MS;
    tx.execute(
        "DELETE FROM received_message_ids WHERE received_at < ?1",
        [cutoff],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
pub(crate) fn db_init(path: String) -> ApiResult<()> {
    db_init_inner(path, None)
}

pub fn db_init_with_key(path: String, key: &[u8]) -> ApiResult<()> {
    if key.len() != 32 {
        return Err("Database encryption key must contain exactly 32 bytes".to_string());
    }
    db_init_inner(path, Some(key))
}

fn has_plaintext_sqlite_header<P: AsRef<Path>>(path: P) -> Result<bool, String> {
    let path = path.as_ref();
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("Unable to inspect database file: {error}")),
    };
    let mut header = [0u8; 16];
    match file.read_exact(&mut header) {
        Ok(()) => Ok(&header == b"SQLite format 3\0"),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(format!("Unable to inspect database header: {error}")),
    }
}

fn open_database<P: AsRef<Path>>(path: P, key: Option<&[u8]>) -> Result<Connection, String> {
    let path = path.as_ref();
    let connection = Connection::open(path).map_err(|error| error.to_string())?;
    if let Some(key) = key {
        if key.len() != 32 {
            return Err("Database encryption key must contain exactly 32 bytes".to_string());
        }
        let pragma = format!("PRAGMA key = \"x'{}'\";", hex::encode(key));
        connection
            .execute_batch(&pragma)
            .map_err(|error| format!("Unable to configure database encryption: {error}"))?;
        connection
            .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(|error| {
                format!("Unable to decrypt database with the supplied key: {error}")
            })?;
    }
    Ok(connection)
}

fn open_database_for_init<P: AsRef<Path>>(
    path: P,
    key: Option<&[u8]>,
) -> Result<Connection, String> {
    let path_for_header = path.as_ref().to_path_buf();
    match open_database(path.as_ref(), key) {
        Ok(connection) => Ok(connection),
        Err(error) => {
            if let Some(key) = key {
                if has_plaintext_sqlite_header(&path_for_header)? {
                    return encrypt_legacy_database(path.as_ref(), key, &error);
                }
            }
            Err(error)
        }
    }
}

fn encrypt_legacy_database(
    path: &Path,
    key: &[u8],
    open_error: &str,
) -> Result<Connection, String> {
    log::info!("Encrypting existing plaintext SQLite database with SQLCipher");
    let suffix = uuid::Uuid::new_v4();
    let temp_path = path.with_file_name(format!(".ghost-encrypted-{}.tmp", suffix.as_hyphenated()));
    let backup_path =
        path.with_file_name(format!(".ghost-plaintext-{}.tmp", suffix.as_hyphenated()));

    let migration = (|| {
        let connection = Connection::open(path)
            .map_err(|error| format!("Unable to open legacy database: {error}"))?;
        connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")
            .map_err(|error| {
                format!("Unable to prepare legacy database for encryption: {error}")
            })?;

        let attach = format!(
            "ATTACH DATABASE ?1 AS encrypted KEY \"x'{}'\"",
            hex::encode(key)
        );
        connection
            .execute(&attach, [temp_path.to_string_lossy().as_ref()])
            .map_err(|error| {
                format!("Unable to create encrypted migration database after key validation failed ({open_error}): {error}")
            })?;
        connection
            .query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))
            .map_err(|error| format!("Unable to export legacy database into SQLCipher: {error}"))?;
        connection
            .execute_batch("DETACH DATABASE encrypted")
            .map_err(|error| format!("Unable to finalize encrypted migration database: {error}"))?;
        drop(connection);

        let encrypted = open_database(&temp_path, Some(key))
            .map_err(|error| format!("Unable to verify encrypted migration database: {error}"))?;
        encrypted
            .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(|error| format!("Unable to verify encrypted migration schema: {error}"))?;
        drop(encrypted);

        std::fs::rename(path, &backup_path).map_err(|error| {
            format!("Unable to stage legacy database during encryption: {error}")
        })?;
        if let Err(error) = std::fs::rename(&temp_path, path) {
            if let Err(rollback_error) = std::fs::rename(&backup_path, path) {
                return Err(format!(
                    "Unable to activate encrypted database ({error}) or restore legacy database ({rollback_error})"
                ));
            }
            return Err(format!("Unable to activate encrypted database: {error}"));
        }
        std::fs::remove_file(&backup_path).map_err(|error| {
            format!(
                "Unable to remove plaintext database {} after encryption: {error}",
                backup_path.display()
            )
        })?;

        open_database(path, Some(key))
    })();

    if let Err(error) = &migration {
        if let Err(cleanup_error) = std::fs::remove_file(&temp_path) {
            if cleanup_error.kind() != std::io::ErrorKind::NotFound {
                log::error!(
                    "Unable to remove temporary encrypted database {} after migration failure ({error}): {cleanup_error}",
                    temp_path.display()
                );
            }
        }
    }
    migration
}

fn migrate_group_messages_for_mls(conn: &Connection) -> ApiResult<()> {
    let legacy_group_key_not_null: bool = conn
        .query_row(
            "SELECT \"notnull\" FROM pragma_table_info('group_messages') WHERE name = 'group_key_id'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| format!("Unable to inspect group_messages schema: {error}"))?
        != 0;
    let legacy_group_key_foreign_key = {
        let mut statement = conn
            .prepare("PRAGMA foreign_key_list(group_messages)")
            .map_err(|error| format!("Unable to inspect group message foreign keys: {error}"))?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(2)?, row.get::<_, String>(3)?))
            })
            .map_err(|error| format!("Unable to inspect group message foreign keys: {error}"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("Unable to read group message foreign keys: {error}"))?
            .iter()
            .any(|(table, column)| table == "group_keys" && column == "group_key_id")
    };
    if !legacy_group_key_not_null && !legacy_group_key_foreign_key {
        return Ok(());
    }

    conn.execute_batch("SAVEPOINT migrate_group_messages_for_mls;")
        .map_err(|error| format!("Unable to start group message schema migration: {error}"))?;
    let migration = conn.execute_batch(
        "CREATE TABLE group_messages_mls_migration (
            message_id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            content TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            sequence_number INTEGER NOT NULL,
            group_key_id TEXT,
            encrypted_payload BLOB NOT NULL,
            nonce BLOB NOT NULL,
            signature BLOB NOT NULL,
            delivery_count INTEGER DEFAULT 0,
            status TEXT DEFAULT 'pending',
            FOREIGN KEY (group_id) REFERENCES groups(group_id)
        );
        INSERT INTO group_messages_mls_migration (
            message_id, group_id, sender_id, content, timestamp, sequence_number,
            group_key_id, encrypted_payload, nonce, signature, delivery_count, status
        )
        SELECT message_id, group_id, sender_id, content, timestamp, sequence_number,
            group_key_id, encrypted_payload, nonce, signature, delivery_count, status
        FROM group_messages;
        DROP TABLE group_messages;
        ALTER TABLE group_messages_mls_migration RENAME TO group_messages;
        CREATE INDEX IF NOT EXISTS idx_group_messages_group
            ON group_messages(group_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_group_messages_sender
            ON group_messages(sender_id, timestamp DESC);
        RELEASE migrate_group_messages_for_mls;",
    );
    if let Err(error) = migration {
        if let Err(rollback_error) = conn.execute_batch(
            "ROLLBACK TO migrate_group_messages_for_mls;
             RELEASE migrate_group_messages_for_mls;",
        ) {
            return Err(format!(
                "Group message schema migration failed ({error}) and rollback failed ({rollback_error})"
            ));
        }
        return Err(format!("Group message schema migration failed: {error}"));
    }
    Ok(())
}

fn migrate_add_column(
    conn: &Connection,
    table: &str,
    column: &str,
    ddl: &str,
) -> Result<(), String> {
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |row| row.get(0),
        )
        .map_err(|error| format!("migrate: {error}"))?;
    if exists == 0 {
        conn.execute(ddl, [])
            .map_err(|error| format!("migrate: {error}"))?;
    }
    Ok(())
}

fn db_init_inner(path: String, key: Option<&[u8]>) -> ApiResult<()> {
    if let Some(existing) = DB.get() {
        let existing_path = DB_PATH.get().map(|existing_path| existing_path.as_str());
        let same_path = existing_path == Some(path.as_str());
        let same_key = match (key, DB_KEY.get()) {
            (Some(new_key), Some(existing_key)) => {
                *existing_key
                    == Zeroizing::new(new_key.try_into().map_err(|_| {
                        "Database encryption key must contain exactly 32 bytes".to_string()
                    })?)
            }
            (None, None) => true,
            _ => false,
        };
        if same_path && same_key {
            return Ok(());
        }
        let _ = existing;
        return Err(r#"Database already initialized "#.to_string());
    }

    let conn = open_database_for_init(&path, key)?;
    let schema = r#"
        CREATE TABLE IF NOT EXISTS profiles (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id TEXT UNIQUE NOT NULL,
            display_name TEXT NOT NULL,
            username TEXT UNIQUE, -- Signal-style username/handle (e.g., @alice123)
            username_created_at INTEGER, -- when username was set
            pin_hash TEXT NOT NULL,
            pin_salt TEXT NOT NULL,
            biometric_enabled INTEGER NOT NULL DEFAULT 0,
            registration_lock_pin_hash TEXT, -- PIN for registration lock (separate from app unlock)
            registration_lock_enabled INTEGER NOT NULL DEFAULT 0,
            ed25519_public TEXT NOT NULL,
            ed25519_private TEXT NOT NULL,
            x25519_public TEXT NOT NULL,
            x25519_private TEXT NOT NULL,
            kyber_public TEXT,
            kyber_private BLOB,
            device_fingerprint TEXT NOT NULL DEFAULT '',
            protocol_version INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS ml_dsa_identity_keys (
            user_id TEXT PRIMARY KEY NOT NULL,
            public_key BLOB NOT NULL,
            encrypted_private_seed BLOB NOT NULL,
            generation INTEGER NOT NULL DEFAULT 1,
            record_version INTEGER NOT NULL DEFAULT 1,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY (user_id) REFERENCES profiles(user_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_profiles_username ON profiles(username);
        CREATE TABLE IF NOT EXISTS trusted_devices (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            device_id TEXT UNIQUE NOT NULL,
            device_name TEXT NOT NULL,
            fingerprint TEXT NOT NULL,
            public_key TEXT NOT NULL,
            ml_dsa_public_key BLOB,
            ml_dsa_generation INTEGER NOT NULL DEFAULT 0,
            is_current_device INTEGER NOT NULL DEFAULT 0,
            added_at INTEGER NOT NULL,
            last_seen_at INTEGER NOT NULL,
            is_revoked INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS claimed_device_pairings (
            pairing_id TEXT PRIMARY KEY NOT NULL,
            expires_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS backup_metadata (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            backup_id TEXT UNIQUE NOT NULL,
            backup_timestamp INTEGER NOT NULL,
            device_id TEXT NOT NULL,
            checksum TEXT NOT NULL,
            encrypted_size INTEGER NOT NULL,
            export_version INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS audit_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            event_type TEXT NOT NULL,
            event_data TEXT,
            timestamp INTEGER NOT NULL,
            severity TEXT NOT NULL DEFAULT 'info'
        );
        CREATE TABLE IF NOT EXISTS contacts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            peer_id TEXT UNIQUE NOT NULL,
            name TEXT,
            public_key TEXT NOT NULL DEFAULT '',
            added_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS blocked_users (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            blocker_id TEXT NOT NULL,
            blocked_peer_id TEXT NOT NULL,
            reason TEXT,
            created_at INTEGER NOT NULL,
            FOREIGN KEY (blocker_id) REFERENCES profiles(user_id),
            UNIQUE(blocker_id, blocked_peer_id)
        );
        CREATE TABLE IF NOT EXISTS conversations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            conversation_id TEXT UNIQUE NOT NULL,
            peer_id TEXT NOT NULL,
            last_message TEXT,
            updated_at INTEGER NOT NULL
        );
        -- Privacy settings per conversation
        CREATE TABLE IF NOT EXISTS conversation_privacy_settings (
            conversation_id TEXT PRIMARY KEY,
            read_receipts_enabled INTEGER NOT NULL DEFAULT 1,
            typing_indicators_enabled INTEGER NOT NULL DEFAULT 1,
            chat_lock_enabled INTEGER NOT NULL DEFAULT 0,
            chat_lock_biometric INTEGER NOT NULL DEFAULT 1,
            disappearing_timer_ms INTEGER NOT NULL DEFAULT 0,
            sealed_sender_enabled INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id) ON DELETE CASCADE
        );
        -- Global privacy settings
        CREATE TABLE IF NOT EXISTS privacy_settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            read_receipts_global INTEGER NOT NULL DEFAULT 1,
            typing_indicators_global INTEGER NOT NULL DEFAULT 1,
            incognito_keyboard_enabled INTEGER NOT NULL DEFAULT 0,
            sealed_sender_global INTEGER NOT NULL DEFAULT 1,
            registration_lock_enabled INTEGER NOT NULL DEFAULT 0,
            username_discoverable INTEGER NOT NULL DEFAULT 1,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            conversation_id TEXT NOT NULL,
            sender TEXT NOT NULL,
            receiver TEXT,
            ciphertext TEXT NOT NULL,
            nonce TEXT NOT NULL,
            aad TEXT,
            timestamp INTEGER NOT NULL,
            status TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS received_message_ids (
            message_id TEXT PRIMARY KEY,
            received_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_received_message_ids_received_at
            ON received_message_ids(received_at);
        
        -- Phase 2: Enhanced Message Tables
        CREATE TABLE IF NOT EXISTS message_envelopes (
            message_id TEXT PRIMARY KEY,
            sender_id TEXT NOT NULL,
            recipient_id TEXT NOT NULL,
            conversation_id TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            sequence_number INTEGER NOT NULL,
            
            encrypted_payload BLOB NOT NULL,
            nonce BLOB NOT NULL,
            
            signature BLOB NOT NULL,
            
            session_key_id TEXT NOT NULL,
            dh_ephemeral_public BLOB,
            
            delivery_status TEXT DEFAULT 'pending',
            delivery_timestamp INTEGER,
            read_timestamp INTEGER,
            
            mime_type TEXT,
            size_bytes INTEGER,
            
            reply_to_message_id TEXT,
            
            created_at INTEGER DEFAULT (strftime('%s', 'now') * 1000),
            updated_at INTEGER DEFAULT (strftime('%s', 'now') * 1000),
            
            UNIQUE(sender_id, conversation_id, sequence_number)
            -- P0 fix: NO FOREIGN KEY to conversations. 1:1 `conv_<peer>` is
            -- implicit; store_message_envelope upserts the parent row instead.
        );
        CREATE TABLE IF NOT EXISTS received_message_content (
            message_id TEXT PRIMARY KEY,
            plaintext BLOB NOT NULL,
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id)
                ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS session_keys (
            session_id TEXT PRIMARY KEY,
            sender_id TEXT NOT NULL,
            recipient_id TEXT NOT NULL,
            
            root_key BLOB NOT NULL,
            chain_key BLOB NOT NULL,
            
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            rotated_at INTEGER,
            
            dh_ephemeral_private BLOB,
            status TEXT DEFAULT 'active',
            message_count INTEGER DEFAULT 0,
            
            UNIQUE(sender_id, recipient_id)
        );

        -- Pre-key bundles for async X3DH handshake
        CREATE TABLE IF NOT EXISTS prekey_bundles (
            bundle_id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,

            identity_key BLOB NOT NULL,
            identity_x25519_key BLOB,
            signed_prekey_id TEXT NOT NULL,
            signed_prekey_public BLOB NOT NULL,
            signed_prekey_signature BLOB NOT NULL,
            signed_prekey_created_at INTEGER NOT NULL,
            signed_prekey_secret_enc BLOB,

            one_time_prekeys_json TEXT NOT NULL,

            kyber_public_key BLOB NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,

            FOREIGN KEY (user_id) REFERENCES profiles(user_id)
        );

        CREATE TABLE IF NOT EXISTS prekey_bundle_publications (
            publication_id TEXT PRIMARY KEY,
            bundle_id TEXT NOT NULL,
            dht_key TEXT NOT NULL,
            published_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            FOREIGN KEY (bundle_id) REFERENCES prekey_bundles(bundle_id)
        );

        CREATE TABLE IF NOT EXISTS message_key_history (
            key_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            sequence_number INTEGER NOT NULL,
            
            encrypted_key BLOB NOT NULL,
            
            created_at INTEGER NOT NULL,
            used_count INTEGER DEFAULT 0,
            
            FOREIGN KEY (session_id) REFERENCES session_keys(session_id),
            UNIQUE(session_id, sequence_number)
        );

        CREATE TABLE IF NOT EXISTS offline_queue (
            queue_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            
            envelope_json BLOB NOT NULL,
            
            created_at INTEGER NOT NULL,
            retry_count INTEGER DEFAULT 0,
            last_retry_at INTEGER,
            next_retry_at INTEGER,
            
            status TEXT DEFAULT 'pending',
            error_message TEXT,
            
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id)
        );

        CREATE TABLE IF NOT EXISTS delivery_receipts (
            receipt_id TEXT PRIMARY KEY,
            message_id TEXT NOT NULL,
            recipient_id TEXT NOT NULL,
            
            receipt_type TEXT,
            timestamp INTEGER NOT NULL,
            
            device_id TEXT,
            read_at INTEGER,
            failed_reason TEXT,
            
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id),
            UNIQUE(message_id, recipient_id, receipt_type)
        );

        CREATE TABLE IF NOT EXISTS sync_sessions (
            session_id TEXT PRIMARY KEY,
            local_id TEXT NOT NULL,
            target_device_id TEXT NOT NULL,
            encrypt_key BLOB NOT NULL,
            decrypt_key BLOB NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            FOREIGN KEY (local_id) REFERENCES profiles(user_id),
            UNIQUE(local_id, target_device_id)
        );

        -- Phase 3: Rich Messaging Features
        CREATE TABLE IF NOT EXISTS media_attachments (
            media_id TEXT PRIMARY KEY,
            message_id TEXT NOT NULL,
            conversation_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            recipient_id TEXT NOT NULL,
            
            media_type TEXT NOT NULL,
            file_name TEXT NOT NULL,
            mime_type TEXT NOT NULL,
            file_size_bytes INTEGER NOT NULL,
            duration_ms INTEGER,
            
            encrypted_data BLOB NOT NULL,
            nonce BLOB NOT NULL,
            signature BLOB NOT NULL,
            
            download_url TEXT,
            status TEXT DEFAULT 'pending',
            created_at INTEGER NOT NULL,
            delivered_at INTEGER,
            
            thumbnail BLOB,
            width INTEGER,
            height INTEGER,
            
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id),
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id)
        );

        CREATE TABLE IF NOT EXISTS media_chunks (
            media_id TEXT PRIMARY KEY,
            chunks_json TEXT NOT NULL,
            FOREIGN KEY (media_id) REFERENCES media_attachments(media_id)
        );

        CREATE TABLE IF NOT EXISTS groups (
            group_id TEXT PRIMARY KEY,
            group_name TEXT NOT NULL,
            description TEXT,
            owner_id TEXT NOT NULL,
            avatar BLOB,
            member_count INTEGER DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            is_active INTEGER DEFAULT 1,
            group_key_id TEXT NOT NULL,
            group_key_rotation INTEGER NOT NULL,
            mls_epoch INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS group_members (
            member_id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            display_name TEXT NOT NULL,
            role TEXT NOT NULL,
            joined_at INTEGER NOT NULL,
            last_seen INTEGER NOT NULL,
            is_active INTEGER DEFAULT 1,
            
            FOREIGN KEY (group_id) REFERENCES groups(group_id),
            UNIQUE(group_id, user_id)
        );

        CREATE TABLE IF NOT EXISTS group_keys (
            group_key_id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL,
            key_material BLOB NOT NULL,
            version INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            creator_id TEXT NOT NULL,
            
            FOREIGN KEY (group_id) REFERENCES groups(group_id)
        );

        CREATE TABLE IF NOT EXISTS group_messages (
            message_id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            content TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            sequence_number INTEGER NOT NULL,
            group_key_id TEXT,
            encrypted_payload BLOB NOT NULL,
            nonce BLOB NOT NULL,
            signature BLOB NOT NULL,
            delivery_count INTEGER DEFAULT 0,
            status TEXT DEFAULT 'pending',
            
            FOREIGN KEY (group_id) REFERENCES groups(group_id)
        );

        CREATE TABLE IF NOT EXISTS reactions (
            reaction_id TEXT PRIMARY KEY,
            message_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            emoji TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id),
            UNIQUE(message_id, user_id, emoji)
        );

        CREATE TABLE IF NOT EXISTS replies (
            reply_id TEXT PRIMARY KEY,
            message_id TEXT NOT NULL,
            replied_to_message_id TEXT NOT NULL,
            replied_to_sender TEXT NOT NULL,
            replied_to_content_preview TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id),
            FOREIGN KEY (replied_to_message_id) REFERENCES message_envelopes(message_id)
        );

        CREATE TABLE IF NOT EXISTS disappearing_messages (
            message_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            timer TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            is_viewed INTEGER DEFAULT 0,
            viewed_at INTEGER,
            deleted_at INTEGER,
            
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id),
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id)
        );

        CREATE TABLE IF NOT EXISTS typing_indicators (
            indicator_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id),
            UNIQUE(conversation_id, user_id)
        );

        CREATE TABLE IF NOT EXISTS push_tokens (
            token_id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            token TEXT NOT NULL,
            platform TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            
            FOREIGN KEY (user_id) REFERENCES profiles(user_id)
        );

        CREATE TABLE IF NOT EXISTS upgrade_records (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            old_id TEXT NOT NULL,
            new_id TEXT NOT NULL,
            upgrade_type TEXT NOT NULL,
            reason TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            upgraded_by TEXT NOT NULL
        );

        -- Phase 3 Indexes
        CREATE INDEX IF NOT EXISTS idx_media_attachments_message ON media_attachments(message_id);
        CREATE INDEX IF NOT EXISTS idx_media_attachments_conversation ON media_attachments(conversation_id);
        CREATE INDEX IF NOT EXISTS idx_media_attachments_status ON media_attachments(status);
        CREATE INDEX IF NOT EXISTS idx_media_chunks_media_id ON media_chunks(media_id);
        CREATE INDEX IF NOT EXISTS idx_groups_owner ON groups(owner_id);
        CREATE INDEX IF NOT EXISTS idx_groups_active ON groups(is_active);
        CREATE INDEX IF NOT EXISTS idx_group_members_group ON group_members(group_id);
        CREATE INDEX IF NOT EXISTS idx_group_members_user ON group_members(user_id);
        CREATE INDEX IF NOT EXISTS idx_group_messages_group ON group_messages(group_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_group_messages_sender ON group_messages(sender_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_reactions_message ON reactions(message_id);
        CREATE INDEX IF NOT EXISTS idx_reactions_user ON reactions(user_id);
        CREATE INDEX IF NOT EXISTS idx_disappearing_messages_conversation ON disappearing_messages(conversation_id);
        CREATE INDEX IF NOT EXISTS idx_disappearing_messages_expires ON disappearing_messages(expires_at);
        CREATE INDEX IF NOT EXISTS idx_typing_indicators_conversation ON typing_indicators(conversation_id);
        CREATE INDEX IF NOT EXISTS idx_typing_indicators_expires ON typing_indicators(expires_at);
        
        -- Indexes for Performance
        CREATE INDEX IF NOT EXISTS idx_profiles_user_id ON profiles(user_id);
        CREATE INDEX IF NOT EXISTS idx_trusted_devices_device_id ON trusted_devices(device_id);
        CREATE INDEX IF NOT EXISTS idx_push_tokens_user_id ON push_tokens(user_id);
        CREATE INDEX IF NOT EXISTS idx_prekey_bundles_user_id ON prekey_bundles(user_id);
        CREATE INDEX IF NOT EXISTS idx_prekey_bundles_expires ON prekey_bundles(expires_at);
        CREATE INDEX IF NOT EXISTS idx_prekey_publications_bundle ON prekey_bundle_publications(bundle_id);
        CREATE INDEX IF NOT EXISTS idx_messages_conversation_id ON messages(conversation_id);
        CREATE INDEX IF NOT EXISTS idx_audit_log_timestamp ON audit_log(timestamp);
        CREATE INDEX IF NOT EXISTS idx_message_envelopes_conversation ON message_envelopes(conversation_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_message_envelopes_sender ON message_envelopes(sender_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_message_envelopes_status ON message_envelopes(delivery_status);
        CREATE INDEX IF NOT EXISTS idx_message_envelopes_sequence ON message_envelopes(conversation_id, sequence_number);
        CREATE INDEX IF NOT EXISTS idx_session_keys_active ON session_keys(status, expires_at);
        CREATE INDEX IF NOT EXISTS idx_message_key_history_session ON message_key_history(session_id);
        CREATE INDEX IF NOT EXISTS idx_offline_queue_status ON offline_queue(status, next_retry_at);
        CREATE INDEX IF NOT EXISTS idx_offline_queue_conversation ON offline_queue(conversation_id);
        CREATE INDEX IF NOT EXISTS idx_delivery_receipts_message ON delivery_receipts(message_id);
        CREATE INDEX IF NOT EXISTS idx_delivery_receipts_recipient ON delivery_receipts(recipient_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_upgrade_records_old ON upgrade_records(old_id, timestamp);
        CREATE INDEX IF NOT EXISTS idx_upgrade_records_new ON upgrade_records(new_id, timestamp);

        -- Surpass pack: Edits / Deletes / Forwards / Polls / Stories / Scheduled / View-Once / Mentions
        CREATE TABLE IF NOT EXISTS message_edits (
            edit_id TEXT PRIMARY KEY,
            message_id TEXT NOT NULL,
            editor_id TEXT NOT NULL,
            old_ciphertext BLOB,
            new_ciphertext BLOB NOT NULL,
            new_nonce BLOB NOT NULL,
            edited_at INTEGER NOT NULL,
            signature BLOB NOT NULL,
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id)
        );
        CREATE TABLE IF NOT EXISTS message_deletes (
            message_id TEXT PRIMARY KEY,
            deleter_id TEXT NOT NULL,
            deleted_at INTEGER NOT NULL,
            signature BLOB NOT NULL,
            delete_for_everyone INTEGER NOT NULL DEFAULT 1
        );
        CREATE TABLE IF NOT EXISTS message_forwards (
            forward_id TEXT PRIMARY KEY,
            original_message_id TEXT NOT NULL,
            forwarder_id TEXT NOT NULL,
            target_conversation_id TEXT NOT NULL,
            forwarded_at INTEGER NOT NULL,
            FOREIGN KEY (original_message_id) REFERENCES message_envelopes(message_id)
        );
        CREATE TABLE IF NOT EXISTS polls (
            poll_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            group_id TEXT,
            creator_id TEXT NOT NULL,
            question TEXT NOT NULL,
            options_json TEXT NOT NULL,
            allow_multiple INTEGER NOT NULL DEFAULT 0,
            is_anonymous INTEGER NOT NULL DEFAULT 0,
            is_closed INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            closed_at INTEGER,
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id)
        );
        CREATE TABLE IF NOT EXISTS poll_votes (
            vote_id TEXT PRIMARY KEY,
            poll_id TEXT NOT NULL,
            voter_id TEXT NOT NULL,
            option_index INTEGER NOT NULL,
            voted_at INTEGER NOT NULL,
            signature BLOB NOT NULL,
            FOREIGN KEY (poll_id) REFERENCES polls(poll_id),
            UNIQUE(poll_id, voter_id, option_index)
        );
        CREATE TABLE IF NOT EXISTS stories (
            story_id TEXT PRIMARY KEY,
            creator_id TEXT NOT NULL,
            media_type TEXT NOT NULL,
            encrypted_payload BLOB NOT NULL,
            nonce BLOB NOT NULL,
            caption TEXT,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            viewers_json TEXT NOT NULL DEFAULT '[]',
            FOREIGN KEY (creator_id) REFERENCES profiles(user_id)
        );
        CREATE TABLE IF NOT EXISTS scheduled_messages (
            scheduled_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            plaintext BLOB NOT NULL,
            scheduled_at INTEGER NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            created_at INTEGER NOT NULL,
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id)
        );
        CREATE TABLE IF NOT EXISTS saved_messages (
            saved_id TEXT PRIMARY KEY,
            message_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            saved_at INTEGER NOT NULL,
            folder_id TEXT,
            tags_json TEXT,
            notes TEXT,
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id),
            FOREIGN KEY (folder_id) REFERENCES saved_message_folders(folder_id),
            UNIQUE(message_id, user_id)
        );

        CREATE TABLE IF NOT EXISTS saved_message_folders (
            folder_id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            name TEXT NOT NULL,
            icon TEXT,
            color TEXT,
            is_default INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY (user_id) REFERENCES profiles(user_id)
        );

        CREATE TABLE IF NOT EXISTS pinned_messages (
            pinned_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            message_id TEXT NOT NULL,
            pinned_by TEXT NOT NULL,
            pinned_at INTEGER NOT NULL,
            expires_at INTEGER,
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id),
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id),
            FOREIGN KEY (pinned_by) REFERENCES profiles(user_id),
            UNIQUE(conversation_id, message_id)
        );

        CREATE TABLE IF NOT EXISTS message_threads (
            thread_id TEXT PRIMARY KEY,
            root_message_id TEXT NOT NULL,
            conversation_id TEXT NOT NULL,
            title TEXT,
            participant_count INTEGER NOT NULL DEFAULT 0,
            last_activity_at INTEGER NOT NULL,
            is_archived INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY (root_message_id) REFERENCES message_envelopes(message_id),
            FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id)
        );

        CREATE TABLE IF NOT EXISTS thread_participants (
            thread_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            joined_at INTEGER NOT NULL,
            last_read_at INTEGER,
            is_muted INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (thread_id, user_id),
            FOREIGN KEY (thread_id) REFERENCES message_threads(thread_id),
            FOREIGN KEY (user_id) REFERENCES profiles(user_id)
        );

        CREATE TABLE IF NOT EXISTS thread_messages (
            message_id TEXT PRIMARY KEY,
            thread_id TEXT NOT NULL,
            sequence_number INTEGER NOT NULL,
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id),
            FOREIGN KEY (thread_id) REFERENCES message_threads(thread_id),
            UNIQUE(thread_id, sequence_number)
        );

        CREATE TABLE IF NOT EXISTS group_call_sessions (
            call_id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL,
            host_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            max_participants INTEGER NOT NULL DEFAULT 50,
            recording_enabled INTEGER NOT NULL DEFAULT 0,
            screen_share_enabled INTEGER NOT NULL DEFAULT 1,
            is_active INTEGER NOT NULL DEFAULT 1,
            session_json TEXT NOT NULL,
            FOREIGN KEY (group_id) REFERENCES groups(group_id)
        );

        CREATE TABLE IF NOT EXISTS group_call_participants (
            call_id TEXT NOT NULL,
            participant_id TEXT NOT NULL,
            display_name TEXT NOT NULL,
            is_host INTEGER NOT NULL DEFAULT 0,
            joined_at INTEGER NOT NULL,
            tracks_json TEXT NOT NULL DEFAULT '[]',
            PRIMARY KEY (call_id, participant_id),
            FOREIGN KEY (call_id) REFERENCES group_call_sessions(call_id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS screen_share_sessions (
            session_id TEXT PRIMARY KEY,
            call_id TEXT NOT NULL,
            participant_id TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            ended_at INTEGER,
            is_active INTEGER NOT NULL DEFAULT 1,
            FOREIGN KEY (call_id) REFERENCES group_call_sessions(call_id) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS search_filters (
            filter_id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            name TEXT NOT NULL,
            query TEXT,
            conversation_id TEXT,
            sender_id TEXT,
            media_types_json TEXT,
            date_from INTEGER,
            date_to INTEGER,
            has_media INTEGER,
            has_links INTEGER,
            has_polls INTEGER,
            is_pinned INTEGER,
            is_saved INTEGER,
            created_at INTEGER NOT NULL,
            FOREIGN KEY (user_id) REFERENCES profiles(user_id)
        );

        CREATE INDEX IF NOT EXISTS idx_saved_messages_folder ON saved_messages(folder_id);
        CREATE INDEX IF NOT EXISTS idx_saved_messages_tags ON saved_messages(tags_json);
        CREATE INDEX IF NOT EXISTS idx_pinned_messages_conversation ON pinned_messages(conversation_id);
        CREATE INDEX IF NOT EXISTS idx_pinned_messages_expires ON pinned_messages(expires_at);
        CREATE INDEX IF NOT EXISTS idx_message_threads_conversation ON message_threads(conversation_id, last_activity_at DESC);
        CREATE INDEX IF NOT EXISTS idx_message_threads_root ON message_threads(root_message_id);
        CREATE INDEX IF NOT EXISTS idx_thread_participants_user ON thread_participants(user_id);
        CREATE INDEX IF NOT EXISTS idx_thread_messages_thread ON thread_messages(thread_id, sequence_number);
        CREATE INDEX IF NOT EXISTS idx_group_call_sessions_group ON group_call_sessions(group_id, is_active);
        CREATE INDEX IF NOT EXISTS idx_group_call_participants_call ON group_call_participants(call_id);
        CREATE INDEX IF NOT EXISTS idx_screen_share_sessions_call ON screen_share_sessions(call_id);
        CREATE INDEX IF NOT EXISTS idx_search_filters_user ON search_filters(user_id);

        CREATE INDEX IF NOT EXISTS idx_message_edits_message ON message_edits(message_id, edited_at DESC);
        CREATE INDEX IF NOT EXISTS idx_polls_conversation ON polls(conversation_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_poll_votes_poll ON poll_votes(poll_id);
        CREATE INDEX IF NOT EXISTS idx_stories_creator ON stories(creator_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_stories_expires ON stories(expires_at);
        CREATE INDEX IF NOT EXISTS idx_scheduled_messages_due ON scheduled_messages(scheduled_at, status);

        -- Track 3: Channels / Broadcast (Telegram-like 1M read-only + WhatsApp broadcast)
        CREATE TABLE IF NOT EXISTS channels (
            channel_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT,
            owner_id TEXT NOT NULL,
            avatar BLOB,
            is_public INTEGER NOT NULL DEFAULT 0,
            is_broadcast INTEGER NOT NULL DEFAULT 0,
            invite_link TEXT NOT NULL,
            subscriber_count INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            is_active INTEGER NOT NULL DEFAULT 1,
            channel_key_id TEXT NOT NULL,
            channel_key_rotation INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS channel_members (
            member_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            display_name TEXT NOT NULL,
            role TEXT NOT NULL,
            joined_at INTEGER NOT NULL,
            last_seen INTEGER NOT NULL,
            is_active INTEGER NOT NULL DEFAULT 1,
            is_muted INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (channel_id) REFERENCES channels(channel_id),
            UNIQUE(channel_id, user_id)
        );
        CREATE TABLE IF NOT EXISTS channel_keys (
            channel_key_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            key_material BLOB NOT NULL,
            version INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            creator_id TEXT NOT NULL,
            FOREIGN KEY (channel_id) REFERENCES channels(channel_id)
        );
        CREATE TABLE IF NOT EXISTS channel_messages (
            message_id TEXT PRIMARY KEY,
            channel_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            timestamp INTEGER NOT NULL,
            sequence_number INTEGER NOT NULL,
            channel_key_id TEXT NOT NULL,
            encrypted_payload BLOB NOT NULL,
            nonce BLOB NOT NULL,
            signature BLOB NOT NULL,
            media_type TEXT,
            delivery_count INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'pending',
            FOREIGN KEY (channel_id) REFERENCES channels(channel_id),
            FOREIGN KEY (channel_key_id) REFERENCES channel_keys(channel_key_id)
        );
        CREATE TABLE IF NOT EXISTS broadcast_lists (
            broadcast_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            owner_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            is_active INTEGER NOT NULL DEFAULT 1
        );
        CREATE TABLE IF NOT EXISTS broadcast_recipients (
            broadcast_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            added_at INTEGER NOT NULL,
            PRIMARY KEY (broadcast_id, user_id),
            FOREIGN KEY (broadcast_id) REFERENCES broadcast_lists(broadcast_id)
        );
        CREATE TABLE IF NOT EXISTS broadcast_messages (
            message_id TEXT PRIMARY KEY,
            broadcast_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            content TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            FOREIGN KEY (broadcast_id) REFERENCES broadcast_lists(broadcast_id)
        );
        CREATE INDEX IF NOT EXISTS idx_channels_owner ON channels(owner_id);
        CREATE INDEX IF NOT EXISTS idx_channels_active ON channels(is_active);
        CREATE INDEX IF NOT EXISTS idx_channels_public ON channels(is_public, is_active);
        CREATE INDEX IF NOT EXISTS idx_channel_members_channel ON channel_members(channel_id);
        CREATE INDEX IF NOT EXISTS idx_channel_members_user ON channel_members(user_id);
        CREATE INDEX IF NOT EXISTS idx_channel_members_role ON channel_members(channel_id, role);
        CREATE INDEX IF NOT EXISTS idx_channel_messages_channel ON channel_messages(channel_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_channel_messages_sender ON channel_messages(sender_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_broadcast_owner ON broadcast_lists(owner_id);
        CREATE INDEX IF NOT EXISTS idx_broadcast_recipients_broadcast ON broadcast_recipients(broadcast_id);

        -- Track 4: True Multi-Device Sesame sync chains & device messages (Merkle + per-device ratchet)
        CREATE TABLE IF NOT EXISTS device_sync_chains (
            chain_id TEXT PRIMARY KEY,
            device_id TEXT NOT NULL,
            chain_key BLOB NOT NULL,
            chain_index INTEGER NOT NULL DEFAULT 0,
            root_key BLOB NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            UNIQUE(device_id)
        );
        CREATE TABLE IF NOT EXISTS device_messages (
            envelope_id TEXT PRIMARY KEY,
            device_id TEXT NOT NULL,
            message_id TEXT NOT NULL,
            conversation_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            sequence_number INTEGER NOT NULL,
            encrypted_payload BLOB NOT NULL,
            nonce BLOB NOT NULL,
            signature BLOB NOT NULL,
            session_key_id TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            merkle_hash BLOB NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_device_messages_device ON device_messages(device_id, sequence_number);
        CREATE INDEX IF NOT EXISTS idx_device_messages_conversation ON device_messages(conversation_id);
        CREATE INDEX IF NOT EXISTS idx_device_sync_chains_device ON device_sync_chains(device_id);

        -- Track 5: Searchable Encryption blind index (Signal-style encrypted FTS)
        -- Tokens are HKDF/HMAC-derived from a per-device search root key; no plaintext
        -- beyond the local FTS cache leaves the device. Tokens enable keyword search
        -- without decrypting all messages.
        CREATE TABLE IF NOT EXISTS message_search_tokens (
            message_id TEXT NOT NULL,
            token TEXT NOT NULL,
            PRIMARY KEY (message_id, token),
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_message_search_tokens_token ON message_search_tokens(token);
        CREATE INDEX IF NOT EXISTS idx_message_search_tokens_message ON message_search_tokens(message_id);
        CREATE TABLE IF NOT EXISTS search_key_store (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            key BLOB NOT NULL
        );
        -- Encrypted FTS auxiliary: content can be stored encrypted alongside tokens
        -- for callers that want to avoid plaintext snippets entirely. The FTS table
        -- remains for ranking/snippets; tokens are the privacy-preserving path.
        CREATE TABLE IF NOT EXISTS message_search_encrypted (
            message_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            nonce BLOB NOT NULL,
            ciphertext BLOB NOT NULL,
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id) ON DELETE CASCADE
        );

        -- Track 6: Bots + Payments + AI
        CREATE TABLE IF NOT EXISTS bots (
            bot_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            token TEXT UNIQUE NOT NULL,
            owner_id TEXT NOT NULL,
            commands_json TEXT NOT NULL DEFAULT '[]',
            is_active INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY (owner_id) REFERENCES profiles(user_id)
        );
        CREATE TABLE IF NOT EXISTS bot_permissions (
            bot_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            permission TEXT NOT NULL,
            granted_at INTEGER NOT NULL,
            PRIMARY KEY (bot_id, user_id, permission),
            FOREIGN KEY (bot_id) REFERENCES bots(bot_id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS bot_messages (
            message_id TEXT PRIMARY KEY,
            bot_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            text TEXT NOT NULL,
            signature BLOB NOT NULL,
            timestamp INTEGER NOT NULL,
            FOREIGN KEY (bot_id) REFERENCES bots(bot_id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS payments (
            payment_id TEXT PRIMARY KEY,
            invoice_id TEXT UNIQUE NOT NULL,
            sender_id TEXT NOT NULL,
            recipient_id TEXT NOT NULL,
            amount INTEGER NOT NULL,
            currency TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            created_at INTEGER NOT NULL,
            completed_at INTEGER,
            stripe_stub TEXT,
            solana_stub TEXT,
            provider TEXT NOT NULL DEFAULT 'manual',
            settlement_ref TEXT,
            expires_at INTEGER NOT NULL DEFAULT 0,
            verified_at INTEGER,
            FOREIGN KEY (sender_id) REFERENCES profiles(user_id),
            FOREIGN KEY (recipient_id) REFERENCES profiles(user_id)
        );
        CREATE INDEX IF NOT EXISTS idx_bots_owner ON bots(owner_id);
        CREATE INDEX IF NOT EXISTS idx_bots_token ON bots(token);
        CREATE INDEX IF NOT EXISTS idx_bots_active ON bots(is_active);
        CREATE INDEX IF NOT EXISTS idx_bot_permissions_bot ON bot_permissions(bot_id);
        CREATE INDEX IF NOT EXISTS idx_bot_permissions_user ON bot_permissions(user_id);
        CREATE INDEX IF NOT EXISTS idx_bot_messages_bot ON bot_messages(bot_id, timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_payments_sender ON payments(sender_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_payments_recipient ON payments(recipient_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_payments_invoice ON payments(invoice_id);
        CREATE INDEX IF NOT EXISTS idx_payments_status ON payments(status);
     "#;
    conn.execute_batch(schema).map_err(|e| e.to_string())?;
    migrate_add_column(
        &conn,
        "ml_dsa_identity_keys",
        "record_version",
        "ALTER TABLE ml_dsa_identity_keys ADD COLUMN record_version INTEGER NOT NULL DEFAULT 1",
    )?;
    {
        let mut statement = conn
            .prepare("PRAGMA table_info(trusted_devices)")
            .map_err(|error| format!("Unable to inspect trusted-device schema: {error}"))?;
        let columns = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|error| format!("Unable to read trusted-device schema: {error}"))?
            .collect::<Result<std::collections::HashSet<_>, _>>()
            .map_err(|error| format!("Unable to read trusted-device columns: {error}"))?;
        if !columns.contains("ml_dsa_public_key") {
            conn.execute(
                "ALTER TABLE trusted_devices ADD COLUMN ml_dsa_public_key BLOB",
                [],
            )
            .map_err(|error| format!("Unable to add trusted-device ML-DSA key column: {error}"))?;
        }
        if !columns.contains("ml_dsa_generation") {
            conn.execute(
                "ALTER TABLE trusted_devices ADD COLUMN ml_dsa_generation INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|error| {
                format!("Unable to add trusted-device ML-DSA generation column: {error}")
            })?;
        }
    }
    migrate_group_messages_for_mls(&conn)?;
    // Search is backed exclusively by HMAC blind-index tokens. Drop both the
    // old plaintext FTS table and the intermediate metadata-only table.
    conn.execute_batch(
        "DROP TRIGGER IF EXISTS message_envelopes_after_insert;
         DROP TRIGGER IF EXISTS message_envelopes_after_delete;
         DROP TRIGGER IF EXISTS message_envelopes_after_update;
         DROP TABLE IF EXISTS message_search_fts;",
    )
    .map_err(|error| format!("Unable to remove legacy search index: {error}"))?;
    // ── Migrations for existing installs ────────────────────────────────
    // 1) blocked_users: remove column-level UNIQUE on blocked_peer_id (keeps composite UNIQUE)
    {
        let needs_migrate = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='blocked_users'",
                [],
                |row| row.get::<_, String>(0),
            )
            .map(|sql| sql.contains("blocked_peer_id TEXT UNIQUE"))
            .map_err(|error| format!("migrate: {error}"))?;
        if needs_migrate {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS blocked_users_new (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    blocker_id TEXT NOT NULL,
                    blocked_peer_id TEXT NOT NULL,
                    reason TEXT,
                    created_at INTEGER NOT NULL,
                    FOREIGN KEY (blocker_id) REFERENCES profiles(user_id),
                    UNIQUE(blocker_id, blocked_peer_id)
                );
                INSERT OR IGNORE INTO blocked_users_new (id, blocker_id, blocked_peer_id, reason, created_at)
                    SELECT id, blocker_id, blocked_peer_id, reason, created_at FROM blocked_users;
                DROP TABLE blocked_users;
                ALTER TABLE blocked_users_new RENAME TO blocked_users;",
            )
            .map_err(|error| format!("migrate: {error}"))?;
        }
    }
    // 2) conversations: add is_pinned / is_muted / is_archived / folder / unread_count for durable chat list state
    for (column, ddl) in [
        (
            "is_pinned",
            "ALTER TABLE conversations ADD COLUMN is_pinned INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "is_muted",
            "ALTER TABLE conversations ADD COLUMN is_muted INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "is_archived",
            "ALTER TABLE conversations ADD COLUMN is_archived INTEGER NOT NULL DEFAULT 0",
        ),
        (
            "folder",
            "ALTER TABLE conversations ADD COLUMN folder TEXT NOT NULL DEFAULT 'all'",
        ),
        (
            "unread_count",
            "ALTER TABLE conversations ADD COLUMN unread_count INTEGER NOT NULL DEFAULT 0",
        ),
    ] {
        migrate_add_column(&conn, "conversations", column, ddl)?;
    }
    // 3) message_envelopes: add updated_at if missing (for edits)
    migrate_add_column(
        &conn,
        "message_envelopes",
        "updated_at",
        "ALTER TABLE message_envelopes ADD COLUMN updated_at INTEGER DEFAULT 0",
    )?;
    // 4) stories: harden for production-grade privacy, viewers, muting, replies
    migrate_add_column(
        &conn,
        "stories",
        "privacy",
        r#"ALTER TABLE stories ADD COLUMN privacy TEXT NOT NULL DEFAULT "contacts"  "#,
    )?;
    migrate_add_column(
        &conn,
        "stories",
        "reply_to_story_id",
        r#"ALTER TABLE stories ADD COLUMN reply_to_story_id TEXT  "#,
    )?;
    conn.execute_batch(
        r#"CREATE TABLE IF NOT EXISTS story_viewers (
            story_id TEXT NOT NULL,
            viewer_id TEXT NOT NULL,
            viewed_at INTEGER NOT NULL,
            PRIMARY KEY (story_id, viewer_id),
            FOREIGN KEY (story_id) REFERENCES stories(story_id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS muted_stories (
            user_id TEXT NOT NULL,
            muted_creator_id TEXT NOT NULL,
            muted_at INTEGER NOT NULL,
            PRIMARY KEY (user_id, muted_creator_id)
        );
        CREATE TABLE IF NOT EXISTS story_replies (
            reply_id TEXT PRIMARY KEY,
            story_id TEXT NOT NULL,
            replier_id TEXT NOT NULL,
            message TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            FOREIGN KEY (story_id) REFERENCES stories(story_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_story_viewers_story ON story_viewers(story_id, viewed_at DESC);
        CREATE INDEX IF NOT EXISTS idx_muted_stories_user ON muted_stories(user_id);
        CREATE INDEX IF NOT EXISTS idx_story_replies_story ON story_replies(story_id, created_at DESC);

        -- Privacy & Security Features (Usernames, Sealed Sender, Registration Lock, etc.)
        CREATE TABLE IF NOT EXISTS username_directory (
            username TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            display_name TEXT NOT NULL,
            avatar BLOB,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            FOREIGN KEY (user_id) REFERENCES profiles(user_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_username_directory_user ON username_directory(user_id);

        CREATE TABLE IF NOT EXISTS sealed_sender_config (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            enabled INTEGER NOT NULL DEFAULT 1,
            allow_non_contacts INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS registration_lock (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            pin_hash TEXT NOT NULL,
            pin_salt TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS incognito_keyboard_config (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            enabled INTEGER NOT NULL DEFAULT 0,
            disable_learning INTEGER NOT NULL DEFAULT 1,
            disable_suggestions INTEGER NOT NULL DEFAULT 1,
            disable_autocorrect INTEGER NOT NULL DEFAULT 1,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS username_claims (
            claim_id TEXT PRIMARY KEY,
            username TEXT NOT NULL,
            user_id TEXT NOT NULL,
            signature BLOB NOT NULL,
            expires_at INTEGER NOT NULL,
            created_at INTEGER NOT NULL,
            FOREIGN KEY (user_id) REFERENCES profiles(user_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_username_claims_user ON username_claims(user_id);

        -- Dart outbox spool for durable message delivery (P4)
        CREATE TABLE IF NOT EXISTS dart_outbox (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            message TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            delivered INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_dart_outbox_delivered ON dart_outbox(delivered, id);
        -- Persistent overflow spool for messages waiting to be delivered to Dart.
        CREATE TABLE IF NOT EXISTS dart_outbox_spool (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            message TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            delivered INTEGER NOT NULL DEFAULT 0,
            dedup_key TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_dart_outbox_spool_delivered
            ON dart_outbox_spool(delivered, id);
        INSERT OR IGNORE INTO dart_outbox_spool (id, message, created_at, delivered)
            SELECT id, message, created_at, delivered FROM dart_outbox;
        CREATE TABLE IF NOT EXISTS mailbox_relay_outbox (
            envelope_id TEXT PRIMARY KEY,
            envelope BLOB NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_mailbox_relay_outbox_created
            ON mailbox_relay_outbox(created_at);
        CREATE TABLE IF NOT EXISTS communities (
            community_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS community_groups (
            community_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            position INTEGER NOT NULL,
            PRIMARY KEY (community_id, group_id),
            FOREIGN KEY (community_id) REFERENCES communities(community_id)
                ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_community_groups_position
            ON community_groups(community_id, position);
        CREATE TABLE IF NOT EXISTS group_member_roles (
            group_id TEXT NOT NULL,
            peer_id TEXT NOT NULL,
            role TEXT NOT NULL CHECK (role IN ('admin', 'member')),
            PRIMARY KEY (group_id, peer_id)
        );"#,
    )
    .map_err(|error| format!("migrate: {error}"))?;
    // 5) payments: real settlement ledger (no stubs). Adds provider /
    // settlement_ref / expires_at / verified_at for the 2-step
    // invoice -> proof -> confirm flow. Legacy stripe_stub/solana_stub
    // columns are kept for read compat but no longer written.
    for (column, ddl) in [
        (
            "provider",
            r#"ALTER TABLE payments ADD COLUMN provider TEXT NOT NULL DEFAULT "manual"  "#,
        ),
        (
            "settlement_ref",
            r#"ALTER TABLE payments ADD COLUMN settlement_ref TEXT  "#,
        ),
        (
            "expires_at",
            r#"ALTER TABLE payments ADD COLUMN expires_at INTEGER NOT NULL DEFAULT 0  "#,
        ),
        (
            "verified_at",
            r#"ALTER TABLE payments ADD COLUMN verified_at INTEGER  "#,
        ),
    ] {
        migrate_add_column(&conn, "payments", column, ddl)?;
    }
    // 6) session_keys: drop incorrect FOREIGN KEYs to profiles (P0 fix).
    // Recipient is a remote P2P peer (contact), never a local profile row.
    // Rebuilds the table without FKs on existing installs, preserving data.
    {
        let fk_count: i64 = conn
            .query_row(
                r#"SELECT COUNT(*) FROM pragma_foreign_key_list("session_keys") "#,
                [],
                |row| row.get(0),
            )
            .map_err(|error| format!("migrate: {error}"))?;
        if fk_count > 0 {
            conn.execute_batch(
                r#"CREATE TABLE IF NOT EXISTS session_keys_new (
                    session_id TEXT PRIMARY KEY,
                    sender_id TEXT NOT NULL,
                    recipient_id TEXT NOT NULL,
                    root_key BLOB NOT NULL,
                    chain_key BLOB NOT NULL,
                    created_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL,
                    rotated_at INTEGER,
                    dh_ephemeral_private BLOB,
                    status TEXT DEFAULT "active",
                    message_count INTEGER DEFAULT 0,
                    UNIQUE(sender_id, recipient_id)
                );
                INSERT OR IGNORE INTO session_keys_new
                    (session_id, sender_id, recipient_id, root_key, chain_key,
                     created_at, expires_at, rotated_at, dh_ephemeral_private,
                     status, message_count)
                    SELECT session_id, sender_id, recipient_id, root_key, chain_key,
                     created_at, expires_at, rotated_at, dh_ephemeral_private,
                     status, message_count FROM session_keys;
                DROP TABLE session_keys;
                ALTER TABLE session_keys_new RENAME TO session_keys;  "#,
            )
            .map_err(|error| format!("migrate: {error}"))?;
        }
    }
    // Old bundles without an X25519 identity cannot complete hybrid X3DH and
    // must be regenerated; the column is NULL-able so old rows keep loading
    // (handshake fails closed with a clear error instead of corrupting data).
    {
        let has_x: i64 = conn
            .query_row(
                r#"SELECT COUNT(*) FROM pragma_table_info("prekey_bundles") WHERE name="identity_x25519_key" "#,
                [],
                |row| row.get(0),
            )
            .map_err(|error| format!("migrate: {error}"))?;
        if has_x == 0 {
            migrate_add_column(
                &conn,
                "prekey_bundles",
                "identity_x25519_key",
                r#"ALTER TABLE prekey_bundles ADD COLUMN identity_x25519_key BLOB "#,
            )?;
        }
    }
    // Existing installs need an encrypted signed-prekey secret column. NULL
    // marks bundles that must be regenerated.
    {
        let has_spk_secret: i64 = conn
            .query_row(
                r#"SELECT COUNT(*) FROM pragma_table_info("prekey_bundles") WHERE name="signed_prekey_secret_enc" "#,
                [],
                |row| row.get(0),
            )
            .map_err(|error| format!("migrate: {error}"))?;
        if has_spk_secret == 0 {
            migrate_add_column(
                &conn,
                "prekey_bundles",
                "signed_prekey_secret_enc",
                r#"ALTER TABLE prekey_bundles ADD COLUMN signed_prekey_secret_enc BLOB "#,
            )?;
        }
    }
    {
        let has_dedup_key: i64 = conn
            .query_row(
                r#"SELECT COUNT(*) FROM pragma_table_info("dart_outbox_spool") WHERE name="dedup_key" "#,
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        if has_dedup_key == 0 {
            conn.execute(
                "ALTER TABLE dart_outbox_spool ADD COLUMN dedup_key TEXT",
                [],
            )
            .map_err(|error| error.to_string())?;
        }
        conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_dart_outbox_spool_dedup_key
             ON dart_outbox_spool(dedup_key) WHERE dedup_key IS NOT NULL",
            [],
        )
        .map_err(|error| error.to_string())?;
    }
    // PR-4: register legacy Sender-Key groups so the MLS cutover is auditable.
    migrate_legacy_group_state(&conn)?;
    // Phase 2C: key-transparency tables (STH heads, quarantine, rate state).
    migrate_kt_tables(&conn)?;
    // Phase 3: MLS epoch marker. 0 = legacy/receive-only (no MLS state yet);
    // any MLS-managed group records epoch >= 1 on every epoch-changing op.
    migrate_group_mls_epoch(&conn)?;
    if let Some(key) = key {
        let key: [u8; 32] = key
            .try_into()
            .map_err(|_| "Database encryption key must contain exactly 32 bytes".to_string())?;
        DB_KEY
            .set(Zeroizing::new(key))
            .map_err(|_| "Database encryption key is already initialized".to_string())?;
    }

    DB.set(Arc::new(Mutex::new(conn)))
        .map_err(|_| r#"Database already initialized "#.to_string())?;
    let _ = DB_PATH.set(path);
    Ok(())
}

/// PR-4: ledger for the Sender Keys -> MLS migration.
///
/// Every existing group is registered once as `protocol = 'legacy'`, recording
/// its legacy key-rotation counter. Nothing is deleted: `group_keys` and
/// `group_messages` stay readable, and the application flips a group's row to
/// `protocol = 'mls'` (with `mls_epoch`/`migrated_at`) when it upgrades it via
/// the MLS path. Idempotent, so it is safe on every startup.
fn migrate_legacy_group_state(conn: &Connection) -> ApiResult<()> {
    conn.execute_batch(
        r#"CREATE TABLE IF NOT EXISTS group_crypto_migration (
            group_id             TEXT PRIMARY KEY,
            protocol             TEXT NOT NULL DEFAULT 'legacy',
            legacy_key_rotations INTEGER NOT NULL DEFAULT 0,
            mls_epoch            INTEGER,
            migrated_at          INTEGER,
            FOREIGN KEY (group_id) REFERENCES groups(group_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_group_crypto_migration_protocol
            ON group_crypto_migration(protocol);
        INSERT OR IGNORE INTO group_crypto_migration
            (group_id, protocol, legacy_key_rotations)
            SELECT group_id, 'legacy', COALESCE(group_key_rotation, 0) FROM groups;"#,
    )
    .map_err(|error| format!("Unable to migrate legacy group state: {error}"))?;
    Ok(())
}

/// Phase 2C: key-transparency tables. Idempotent; creates the STH head log,
/// the mirror quarantine list, and the gossip rate-limit state. Rows hold
/// public gossip data (self-authenticating signatures), so no per-value AEAD:
/// at-rest protection is the file-level SQLCipher seal.
fn migrate_kt_tables(conn: &Connection) -> ApiResult<()> {
    conn.execute_batch(
        r#"CREATE TABLE IF NOT EXISTS kt_tree_heads (
            mirror_id    BLOB NOT NULL,
            tree_size    INTEGER NOT NULL,
            root_hash    BLOB NOT NULL,
            signature    BLOB NOT NULL,
            timestamp_ms INTEGER NOT NULL,
            PRIMARY KEY (mirror_id, tree_size)
        );
        CREATE TABLE IF NOT EXISTS kt_quarantine (
            mirror_id         BLOB PRIMARY KEY,
            expected_size     INTEGER NOT NULL,
            received_size     INTEGER NOT NULL,
            quarantined_at_ms INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS kt_seen (
            mirror_id    BLOB PRIMARY KEY,
            last_seen_ms INTEGER NOT NULL
        );"#,
    )
    .map_err(|error| format!("Unable to migrate KT tables: {error}"))?;
    Ok(())
}

/// Phase 3: MLS epoch marker on groups. `0` means legacy/receive-only (no MLS
/// state yet); any MLS-managed group records an epoch `>= 1`. Existing rows
/// backfill to `0` via the column default; the marker self-heals to the real
/// epoch on the next successful MLS commit, add, remove, or join.
fn migrate_group_mls_epoch(conn: &Connection) -> ApiResult<()> {
    migrate_add_column(
        conn,
        "groups",
        "mls_epoch",
        "ALTER TABLE groups ADD COLUMN mls_epoch INTEGER NOT NULL DEFAULT 0",
    )
}

/// Read the recorded MLS epoch for a group, or `None` when unknown.
pub fn get_group_mls_epoch(group_id: &str) -> Result<Option<u64>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let epoch: Option<i64> = conn
        .query_row(
            "SELECT mls_epoch FROM groups WHERE group_id = ?1",
            rusqlite::params![group_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    epoch
        .map(|value| u64::try_from(value).map_err(|_| "Group MLS epoch out of range".to_string()))
        .transpose()
}

/// Record the MLS epoch after a successful epoch-changing operation.
pub fn set_group_mls_epoch(group_id: &str, epoch: u64) -> ApiResult<()> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|error| error.to_string())?;
    let epoch = i64::try_from(epoch).map_err(|_| "Group MLS epoch out of range".to_string())?;
    conn.execute(
        "UPDATE groups SET mls_epoch = ?1, updated_at = ?2 WHERE group_id = ?3",
        rusqlite::params![epoch, chrono::Utc::now().timestamp_millis(), group_id],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

pub fn store_message(sender: String, text: String, timestamp: i64) -> ApiResult<()> {
    let _ = (sender, text, timestamp);
    Err(r#"Plaintext message persistence is disabled "#.to_string())
}

pub fn get_messages() -> Result<Vec<DbChatMessage>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT sender, ciphertext FROM messages ORDER BY timestamp ASC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(DbChatMessage {
                sender: row.get(0)?,
                text: row.get(1)?,
            })
        })
        .map_err(|e| e.to_string())?;
    let mut msgs = Vec::new();
    for r in rows {
        msgs.push(r.map_err(|e| e.to_string())?);
    }
    Ok(msgs)
}

pub fn store_contact(
    peer_id: String,
    name: Option<String>,
    public_key: String,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO contacts (peer_id, name, public_key, added_at) VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(peer_id) DO UPDATE SET name = excluded.name, public_key = excluded.public_key",
        params![peer_id, name, public_key, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_contacts() -> Result<Vec<(String, Option<String>, String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT peer_id, name, public_key, added_at FROM contacts ORDER BY added_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|e| e.to_string())?;
    let mut contacts = Vec::new();
    for r in rows {
        contacts.push(r.map_err(|e| e.to_string())?);
    }
    Ok(contacts)
}

/// Block a user
pub fn block_user(
    blocker_id: &str,
    blocked_peer_id: &str,
    reason: Option<String>,
) -> Result<(), String> {
    if blocker_id.trim().is_empty() || blocked_peer_id.trim().is_empty() {
        return Err(r#"Blocker ID and blocked peer ID cannot be empty "#.to_string());
    }

    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "INSERT INTO blocked_users (blocker_id, blocked_peer_id, reason, created_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(blocker_id, blocked_peer_id) DO UPDATE SET reason = excluded.reason, created_at = excluded.created_at",
        params![blocker_id, blocked_peer_id, reason, now],
    ).map_err(|e| e.to_string())?;

    log_audit("user_blocked", Some(blocked_peer_id), "warning").ok();
    Ok(())
}

/// Unblock a user
pub fn unblock_user(blocker_id: &str, blocked_peer_id: &str) -> ApiResult<()> {
    if blocker_id.trim().is_empty() || blocked_peer_id.trim().is_empty() {
        return Err(r#"Blocker ID and blocked peer ID cannot be empty "#.to_string());
    }

    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "DELETE FROM blocked_users WHERE blocker_id = ?1 AND blocked_peer_id = ?2",
        params![blocker_id, blocked_peer_id],
    )
    .map_err(|e| e.to_string())?;

    log_audit("user_unblocked", Some(blocked_peer_id), "info").ok();
    Ok(())
}

/// Check if a user is blocked
pub fn is_user_blocked(blocker_id: &str, blocked_peer_id: &str) -> Result<bool, String> {
    if blocker_id.trim().is_empty() || blocked_peer_id.trim().is_empty() {
        return Err(r#"Blocker ID and blocked peer ID cannot be empty "#.to_string());
    }

    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM blocked_users WHERE blocker_id = ?1 AND blocked_peer_id = ?2",
            params![blocker_id, blocked_peer_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;

    Ok(count > 0)
}

/// Get list of blocked users
pub fn get_blocked_users(blocker_id: &str) -> Result<Vec<(String, Option<String>, i64)>, String> {
    if blocker_id.trim().is_empty() {
        return Err(r#"Blocker ID cannot be empty "#.to_string());
    }

    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut stmt = conn.prepare(
        "SELECT blocked_peer_id, reason, created_at FROM blocked_users WHERE blocker_id = ?1 ORDER BY created_at DESC"
    ).map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![blocker_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|e| e.to_string())?;

    let mut blocked = Vec::new();
    for r in rows {
        blocked.push(r.map_err(|e| e.to_string())?);
    }
    Ok(blocked)
}

pub fn store_profile(
    user_id: String,
    display_name: String,
    pin_hash: String,
    pin_salt: String,
    biometric_enabled: bool,
    ed25519_public: String,
    ed25519_private: String,
    x25519_public: String,
    x25519_private: String,
    kyber_public: Option<String>,
    kyber_private: Option<Vec<u8>>,
    device_fingerprint: String,
) -> Result<(), String> {
    validate_encrypted_private_key("ed25519_private", &ed25519_private)?;
    validate_encrypted_private_key("x25519_private", &x25519_private)?;
    if let Some(kyber_private) = kyber_private.as_deref() {
        if kyber_private.len() <= 24 + 16 {
            return Err(r#"kyber_private must contain an encrypted private key "#.to_string());
        }
    }

    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO profiles (user_id, display_name, pin_hash, pin_salt, biometric_enabled, ed25519_public, ed25519_private, x25519_public, x25519_private, kyber_public, kyber_private, device_fingerprint, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
            ON CONFLICT(user_id) DO UPDATE SET display_name = excluded.display_name, pin_hash = excluded.pin_hash, pin_salt = excluded.pin_salt, biometric_enabled = excluded.biometric_enabled, ed25519_public = excluded.ed25519_public, ed25519_private = excluded.ed25519_private, x25519_public = excluded.x25519_public, x25519_private = excluded.x25519_private, kyber_public = excluded.kyber_public, kyber_private = excluded.kyber_private, device_fingerprint = excluded.device_fingerprint, updated_at = excluded.updated_at",
        params![
            user_id,
            display_name,
            pin_hash,
            pin_salt,
            biometric_enabled as i32,
            ed25519_public,
            ed25519_private,
            x25519_public,
            x25519_private,
            kyber_public,
            kyber_private,
            device_fingerprint,
            chrono::Utc::now().timestamp_millis(),
            chrono::Utc::now().timestamp_millis(),
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn store_ml_dsa_identity_key(
    user_id: &str,
    public_key: &[u8],
    encrypted_private_seed: &[u8],
    generation: i64,
) -> Result<(), String> {
    if user_id.trim().is_empty()
        || public_key.len() != core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES
        || encrypted_private_seed.len() < 32
        || generation < 1
    {
        return Err("Invalid ML-DSA-65 identity key record".to_string());
    }
    let conn = DB.get().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|error| error.to_string())?;
    let updated = conn
        .execute(
            "INSERT INTO ml_dsa_identity_keys
            (user_id, public_key, encrypted_private_seed, generation, record_version, updated_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)
         ON CONFLICT(user_id) DO NOTHING",
            params![
                user_id,
                public_key,
                encrypted_private_seed,
                generation,
                chrono::Utc::now().timestamp_millis(),
            ],
        )
        .map_err(|error| format!("Failed to store ML-DSA-65 identity key: {error}"))?;
    if updated == 0 {
        return Err(
            "ML-DSA-65 identity key already exists; use authenticated rotation".to_string(),
        );
    }
    Ok(())
}

#[deprecated(note = "use rotate_ml_dsa_identity_key_verified with a rotation certificate")]
pub fn rotate_ml_dsa_identity_key(
    _user_id: &str,
    _previous_generation: i64,
    _public_key: &[u8],
    _encrypted_private_seed: &[u8],
) -> Result<i64, String> {
    Err("Unauthenticated ML-DSA identity rotation is disabled".to_string())
}

pub fn rotate_ml_dsa_identity_key_verified(
    user_id: &str,
    previous_generation: i64,
    certificate: &core_crypto::MlDsaKeyRotationCertificate,
    ed_identity_public_key: &[u8],
    new_seed: &[u8; 32],
    encrypted_private_seed: &[u8],
) -> Result<i64, String> {
    let generation = previous_generation
        .checked_add(1)
        .ok_or_else(|| "ML-DSA-65 key generation exhausted".to_string())?;
    if user_id.trim().is_empty()
        || ed_identity_public_key.len() != 32
        || encrypted_private_seed.len() < 32
        || previous_generation < 1
    {
        return Err("Invalid ML-DSA-65 key rotation record".to_string());
    }
    let new_key = core_crypto::MlDsaIdentityKeypair::from_seed(new_seed)
        .map_err(|error| format!("Invalid replacement ML-DSA-65 key: {error}"))?;
    if certificate.public_key != new_key.public_key_bytes()
        || certificate.generation
            != u64::try_from(generation)
                .map_err(|_| "ML-DSA-65 key generation is out of range".to_string())?
    {
        return Err("Rotation certificate does not authorize the replacement key".to_string());
    }

    let database = DB.get().ok_or("Database not initialized".to_string())?;
    let mut connection = database.lock().map_err(|error| error.to_string())?;
    let transaction = connection
        .transaction()
        .map_err(|error| format!("Could not begin ML-DSA-65 key rotation: {error}"))?;
    let (current_public_key, current_generation, stored_ed_identity): (Vec<u8>, i64, String) =
        transaction
            .query_row(
                "SELECT ml_dsa_identity_keys.public_key,
                        ml_dsa_identity_keys.generation,
                        profiles.ed25519_public
                 FROM ml_dsa_identity_keys
                 JOIN profiles ON profiles.user_id = ml_dsa_identity_keys.user_id
                 WHERE ml_dsa_identity_keys.user_id = ?1",
                params![user_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(|error| format!("Could not load trusted identity for rotation: {error}"))?;
    if current_generation != previous_generation {
        return Err("ML-DSA-65 identity generation changed; reload before rotating".to_string());
    }
    let stored_ed_identity = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&stored_ed_identity)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(&stored_ed_identity))
        .map_err(|error| format!("Stored Ed25519 identity is invalid: {error}"))?;
    if stored_ed_identity != ed_identity_public_key {
        return Err("Rotation certificate does not match the stored Ed25519 identity".to_string());
    }
    core_crypto::MlDsaIdentityKeypair::verify_key_rotation(
        certificate,
        &current_public_key,
        &stored_ed_identity,
        u64::try_from(current_generation)
            .map_err(|_| "Stored ML-DSA-65 generation is invalid".to_string())?,
    )
    .map_err(|error| format!("ML-DSA-65 rotation certificate is invalid: {error}"))?;

    let updated = transaction
        .execute(
            "UPDATE ml_dsa_identity_keys
             SET public_key = ?1, encrypted_private_seed = ?2, generation = ?3, updated_at = ?4
             WHERE user_id = ?5 AND generation = ?6 AND public_key = ?7 AND record_version = 1",
            params![
                certificate.public_key,
                encrypted_private_seed,
                generation,
                chrono::Utc::now().timestamp_millis(),
                user_id,
                previous_generation,
                current_public_key,
            ],
        )
        .map_err(|error| format!("Failed to rotate ML-DSA-65 identity key: {error}"))?;
    if updated != 1 {
        return Err("ML-DSA-65 identity key changed; reload before rotating".to_string());
    }
    transaction
        .commit()
        .map_err(|error| format!("Could not persist ML-DSA-65 key rotation: {error}"))?;
    Ok(generation)
}

pub fn load_ml_dsa_identity_key(
    user_id: &str,
) -> Result<Option<(Vec<u8>, Vec<u8>, i64, i64)>, String> {
    let conn = DB.get().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|error| error.to_string())?;
    conn.query_row(
        "SELECT public_key, encrypted_private_seed, generation, record_version
         FROM ml_dsa_identity_keys WHERE user_id = ?1",
        params![user_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )
    .optional()
    .map_err(|error| format!("Failed to load ML-DSA-65 identity key: {error}"))
}

fn validate_encrypted_private_key(field: &str, encoded: &str) -> Result<(), String> {
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|error| format!("Invalid {field} encoding: {error}"))?;
    if decoded.len() <= 24 + 16 {
        return Err(format!("{field} must contain an encrypted private key "));
    }
    Ok(())
}

pub fn load_profile() -> Result<Option<ProfileRecord>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    load_profile_from_connection(&conn)
}

fn load_profile_from_connection(conn: &Connection) -> Result<Option<ProfileRecord>, String> {
    let mut stmt = conn
        .prepare("SELECT user_id, display_name, pin_hash, pin_salt, biometric_enabled, ed25519_public, ed25519_private, x25519_public, x25519_private, kyber_public, kyber_private, device_fingerprint, created_at FROM profiles LIMIT 1")
        .map_err(|e| e.to_string())?;
    let mut rows = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get::<_, i32>(4)? != 0,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get::<_, Option<Vec<u8>>>(10)?,
                row.get(11)?,
                row.get(12)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    if let Some(profile) = rows.next() {
        return profile.map(Some).map_err(|e| e.to_string());
    }
    Ok(None)
}

pub fn load_full_profile() -> Result<
    Option<(
        String,
        String,
        Option<String>,
        String,
        String,
        bool,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<Vec<u8>>,
        String,
        i64,
        Option<String>,
        Option<i64>,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT user_id, display_name, username, pin_hash, pin_salt, biometric_enabled, ed25519_public, ed25519_private, x25519_public, x25519_private, kyber_public, kyber_private, device_fingerprint, created_at, registration_lock_pin_hash, registration_lock_enabled FROM profiles LIMIT 1")
        .map_err(|e| e.to_string())?;
    let mut rows = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get::<_, i32>(5)? != 0,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<Vec<u8>>>(11)?,
                row.get(12)?,
                row.get(13)?,
                row.get::<_, Option<String>>(14)?,
                row.get::<_, Option<i64>>(15)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    if let Some(profile) = rows.next() {
        return profile.map(Some).map_err(|e| e.to_string());
    }
    Ok(None)
}

pub fn store_encrypted_message(
    conversation_id: String,
    sender: String,
    receiver: Option<String>,
    ciphertext: String,
    nonce: String,
    aad: Option<String>,
    timestamp: i64,
    status: String,
) -> Result<(), String> {
    let _ = (
        conversation_id,
        sender,
        receiver,
        ciphertext,
        nonce,
        aad,
        timestamp,
        status,
    );
    Err(r#"Legacy message persistence is disabled "#.to_string())
}

pub fn load_conversations() -> Result<Vec<(String, String, Option<String>, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT conversation_id, peer_id, last_message, updated_at FROM conversations ORDER BY updated_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|e| e.to_string())?;
    let mut convs = Vec::new();
    for r in rows {
        convs.push(r.map_err(|e| e.to_string())?);
    }
    Ok(convs)
}

pub fn load_conversations_with_state() -> Result<
    Vec<(
        String,
        String,
        Option<String>,
        i64,
        i32,
        i32,
        i32,
        String,
        i32,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT conversation_id, peer_id, last_message, updated_at, is_pinned, is_muted, is_archived, folder, unread_count FROM conversations ORDER BY is_pinned DESC, updated_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn get_conversation_state(
    conversation_id: &str,
) -> Result<Option<(i32, i32, i32, String, i32)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let result = conn
        .query_row(
            "SELECT is_pinned, is_muted, is_archived, folder, unread_count FROM conversations WHERE conversation_id = ?1",
            params![conversation_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(result)
}

pub fn set_conversation_pinned(conversation_id: &str, pinned: bool) -> ApiResult<()> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_conversation_row_internal(&conn, conversation_id)?;
    conn.execute(
        "UPDATE conversations SET is_pinned = ?1 WHERE conversation_id = ?2",
        params![pinned as i32, conversation_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn set_conversation_muted(conversation_id: &str, muted: bool) -> ApiResult<()> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_conversation_row_internal(&conn, conversation_id)?;
    conn.execute(
        "UPDATE conversations SET is_muted = ?1 WHERE conversation_id = ?2",
        params![muted as i32, conversation_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn set_conversation_archived(conversation_id: &str, archived: bool) -> ApiResult<()> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_conversation_row_internal(&conn, conversation_id)?;
    conn.execute(
        "UPDATE conversations SET is_archived = ?1 WHERE conversation_id = ?2",
        params![archived as i32, conversation_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn set_conversation_folder(conversation_id: &str, folder: &str) -> Result<(), String> {
    let allowed = ["all", "work", "friends", "family", "unread"];
    let f = if allowed.contains(&folder) {
        folder
    } else {
        "all"
    };
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_conversation_row_internal(&conn, conversation_id)?;
    conn.execute(
        "UPDATE conversations SET folder = ?1 WHERE conversation_id = ?2",
        params![f, conversation_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn set_conversation_unread(conversation_id: &str, count: i64) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_conversation_row_internal(&conn, conversation_id)?;
    conn.execute(
        "UPDATE conversations SET unread_count = ?1 WHERE conversation_id = ?2",
        params![count, conversation_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Conversation Privacy Settings
// ============================================================

pub fn get_conversation_privacy_settings(
    conversation_id: &str,
) -> Result<Option<(i32, i32, i32, i32, i64, i32)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let result = conn
        .query_row(
            "SELECT read_receipts_enabled, typing_indicators_enabled, chat_lock_enabled, chat_lock_biometric, disappearing_timer_ms, sealed_sender_enabled FROM conversation_privacy_settings WHERE conversation_id = ?1",
            params![conversation_id],
            |row| Ok((
                row.get::<_, i32>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, i32>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i32>(5)?,
            )),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(result)
}

pub fn set_conversation_read_receipts(conversation_id: &str, enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO conversation_privacy_settings (conversation_id, read_receipts_enabled) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET read_receipts_enabled = excluded.read_receipts_enabled",
        params![conversation_id, enabled as i32],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_conversation_typing_indicators(
    conversation_id: &str,
    enabled: bool,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO conversation_privacy_settings (conversation_id, typing_indicators_enabled) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET typing_indicators_enabled = excluded.typing_indicators_enabled",
        params![conversation_id, enabled as i32],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_conversation_chat_lock(
    conversation_id: &str,
    enabled: bool,
    biometric: bool,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO conversation_privacy_settings (conversation_id, chat_lock_enabled, chat_lock_biometric) VALUES (?1, ?2, ?3)
         ON CONFLICT(conversation_id) DO UPDATE SET chat_lock_enabled = excluded.chat_lock_enabled, chat_lock_biometric = excluded.chat_lock_biometric",
        params![conversation_id, enabled as i32, biometric as i32],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_conversation_disappearing_timer(
    conversation_id: &str,
    timer_ms: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO conversation_privacy_settings (conversation_id, disappearing_timer_ms) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET disappearing_timer_ms = excluded.disappearing_timer_ms",
        params![conversation_id, timer_ms],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_conversation_sealed_sender(conversation_id: &str, enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO conversation_privacy_settings (conversation_id, sealed_sender_enabled) VALUES (?1, ?2)
         ON CONFLICT(conversation_id) DO UPDATE SET sealed_sender_enabled = excluded.sealed_sender_enabled",
        params![conversation_id, enabled as i32],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Global Privacy Settings
// ============================================================

pub fn get_privacy_settings() -> Result<Option<(i32, i32, i32, i32, i32, i32, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let result = conn
        .query_row(
            "SELECT read_receipts_global, typing_indicators_global, incognito_keyboard_enabled, sealed_sender_global, registration_lock_enabled, username_discoverable, updated_at FROM privacy_settings WHERE id = 1",
            [],
            |row| Ok((
                row.get::<_, i32>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, i32>(3)?,
                row.get::<_, i32>(4)?,
                row.get::<_, i32>(5)?,
                row.get::<_, i64>(6)?,
            )),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(result)
}

pub fn set_privacy_read_receipts_global(enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO privacy_settings (id, read_receipts_global, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET read_receipts_global = excluded.read_receipts_global, updated_at = excluded.updated_at",
        params![enabled as i32, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_privacy_typing_indicators_global(enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO privacy_settings (id, typing_indicators_global, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET typing_indicators_global = excluded.typing_indicators_global, updated_at = excluded.updated_at",
        params![enabled as i32, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_privacy_incognito_keyboard(enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO privacy_settings (id, incognito_keyboard_enabled, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET incognito_keyboard_enabled = excluded.incognito_keyboard_enabled, updated_at = excluded.updated_at",
        params![enabled as i32, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_privacy_sealed_sender_global(enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO privacy_settings (id, sealed_sender_global, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET sealed_sender_global = excluded.sealed_sender_global, updated_at = excluded.updated_at",
        params![enabled as i32, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_privacy_registration_lock(enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO privacy_settings (id, registration_lock_enabled, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET registration_lock_enabled = excluded.registration_lock_enabled, updated_at = excluded.updated_at",
        params![enabled as i32, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn set_privacy_username_discoverable(enabled: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO privacy_settings (id, username_discoverable, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET username_discoverable = excluded.username_discoverable, updated_at = excluded.updated_at",
        params![enabled as i32, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn ensure_conversation_row_internal(
    conn: &rusqlite::Connection,
    conversation_id: &str,
) -> Result<(), String> {
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM conversations WHERE conversation_id = ?1",
            params![conversation_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if exists == 0 {
        let peer_id = conversation_id
            .strip_prefix("conv_")
            .unwrap_or(conversation_id);
        conn.execute(
            "INSERT INTO conversations (conversation_id, peer_id, updated_at) VALUES (?1, ?2, ?3)",
            params![
                conversation_id,
                peer_id,
                chrono::Utc::now().timestamp_millis()
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn ensure_conversation(
    peer_id: String,
    last_message: Option<String>,
    updated_at: i64,
) -> Result<String, String> {
    let conversation_id = format!("conv_{}", peer_id);
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO conversations (conversation_id, peer_id, last_message, updated_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(conversation_id) DO UPDATE SET peer_id = excluded.peer_id, last_message = excluded.last_message, updated_at = excluded.updated_at",
        params![conversation_id, peer_id, last_message, updated_at],
    )
    .map_err(|e| e.to_string())?;
    Ok(conversation_id)
}

// ============================================================
// Username / Handle System
// ============================================================

pub fn set_username(user_id: &str, username: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "UPDATE profiles SET username = ?1, username_created_at = ?2, updated_at = ?3 WHERE user_id = ?4",
        params![username, now, now, user_id],
    )
    .map_err(|e| e.to_string())?;

    // Also update username directory
    let profile = load_profile()?;
    if let Some((_, display_name, _, _, _, _, _, _, _, _, _, _, _)) = profile {
        conn.execute(
            "INSERT INTO username_directory (username, user_id, display_name, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(username) DO UPDATE SET user_id = excluded.user_id, display_name = excluded.display_name, updated_at = excluded.updated_at",
            params![username, user_id, display_name, now, now],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn get_username(user_id: &str) -> Result<Option<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let result = conn
        .query_row(
            "SELECT username FROM profiles WHERE user_id = ?1",
            params![user_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    Ok(result)
}

pub fn resolve_username(username: &str) -> Result<Option<(String, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let result = conn
        .query_row(
            "SELECT user_id, display_name FROM username_directory WHERE username = ?1",
            params![username],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(result)
}

pub fn is_username_available(username: &str) -> Result<bool, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM username_directory WHERE username = ?1",
            params![username],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count == 0)
}

pub fn remove_username(user_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    // Get current username
    let username: Option<String> = conn
        .query_row(
            "SELECT username FROM profiles WHERE user_id = ?1",
            params![user_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    // Remove from username directory
    if let Some(un) = username {
        conn.execute(
            "DELETE FROM username_directory WHERE username = ?1",
            params![un],
        )
        .map_err(|e| e.to_string())?;
    }

    // Clear from profile
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "UPDATE profiles SET username = NULL, username_created_at = NULL, updated_at = ?1 WHERE user_id = ?2",
        params![now, user_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Registration Lock
// ============================================================

pub fn set_registration_lock(pin: &str) -> Result<(), String> {
    if pin.len() < 6 {
        return Err(r#"PIN must be at least 6 characters "#.to_string());
    }
    if pin.len() > 32 {
        return Err(r#"PIN is too long "#.to_string());
    }
    if !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err(r#"PIN must contain only digits "#.to_string());
    }

    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);

    let (pin_hash, _) = crate::api::derive_pin_material(pin, &salt)?;

    let pin_hash_encoded = general_purpose::URL_SAFE_NO_PAD.encode(pin_hash);
    let salt_encoded = general_purpose::URL_SAFE_NO_PAD.encode(salt);

    let now = chrono::Utc::now().timestamp_millis();
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO registration_lock (id, pin_hash, pin_salt, enabled, created_at, updated_at) VALUES (1, ?1, ?2, 1, ?3, ?3)
         ON CONFLICT(id) DO UPDATE SET pin_hash = excluded.pin_hash, pin_salt = excluded.pin_salt, enabled = 1, updated_at = excluded.updated_at",
        params![pin_hash_encoded, salt_encoded, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;

    // Also update profiles table
    conn.execute(
        "UPDATE profiles SET registration_lock_pin_hash = ?1, registration_lock_enabled = 1, updated_at = ?2",
        params![pin_hash_encoded, now],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

pub fn verify_registration_lock(pin: &str) -> Result<bool, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT pin_hash, pin_salt FROM registration_lock WHERE id = 1 AND enabled = 1",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    if let Some((stored_hash, salt)) = result {
        let salt_bytes = general_purpose::URL_SAFE_NO_PAD
            .decode(&salt)
            .map_err(|e| format!("Invalid salt encoding: {}", e))?;
        let (pin_hash, _) = crate::api::derive_pin_material(pin, &salt_bytes)?;
        let pin_hash_encoded = general_purpose::URL_SAFE_NO_PAD.encode(pin_hash);
        Ok(pin_hash_encoded == stored_hash)
    } else {
        Ok(false)
    }
}

pub fn remove_registration_lock() -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "UPDATE registration_lock SET enabled = 0, updated_at = ?1 WHERE id = 1",
        params![chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;

    conn.execute(
        "UPDATE profiles SET registration_lock_pin_hash = NULL, registration_lock_enabled = 0, updated_at = ?1",
        params![chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

pub fn get_registration_lock_status() -> Result<Option<bool>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT enabled FROM registration_lock WHERE id = 1",
            [],
            |row| row.get::<_, i32>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result.map(|v| v != 0))
}

// ============================================================
// Sealed Sender
// ============================================================

pub fn get_sealed_sender_config() -> Result<Option<(i32, i32, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT enabled, allow_non_contacts, updated_at FROM sealed_sender_config WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, i32>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(result)
}

pub fn set_sealed_sender_config(enabled: bool, allow_non_contacts: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO sealed_sender_config (id, enabled, allow_non_contacts, updated_at) VALUES (1, ?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled, allow_non_contacts = excluded.allow_non_contacts, updated_at = excluded.updated_at",
        params![enabled as i32, allow_non_contacts as i32, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Incognito Keyboard
// ============================================================

pub fn get_incognito_keyboard_config() -> Result<Option<(i32, i32, i32, i32, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT enabled, disable_learning, disable_suggestions, disable_autocorrect, updated_at FROM incognito_keyboard_config WHERE id = 1",
            [],
            |row| Ok((
                row.get::<_, i32>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, i32>(3)?,
                row.get::<_, i64>(4)?,
            )),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(result)
}

pub fn set_incognito_keyboard_config(
    enabled: bool,
    disable_learning: bool,
    disable_suggestions: bool,
    disable_autocorrect: bool,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO incognito_keyboard_config (id, enabled, disable_learning, disable_suggestions, disable_autocorrect, updated_at) VALUES (1, ?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled, disable_learning = excluded.disable_learning, disable_suggestions = excluded.disable_suggestions, disable_autocorrect = excluded.disable_autocorrect, updated_at = excluded.updated_at",
        params![
            enabled as i32,
            disable_learning as i32,
            disable_suggestions as i32,
            disable_autocorrect as i32,
            chrono::Utc::now().timestamp_millis(),
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Username Claims (for async claiming)
// ============================================================

pub fn create_username_claim(
    user_id: &str,
    username: &str,
    signature: &[u8],
    expires_at: i64,
) -> Result<String, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let claim_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "INSERT INTO username_claims (claim_id, username, user_id, signature, expires_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![claim_id, username, user_id, signature, expires_at, now],
    )
    .map_err(|e| e.to_string())?;

    Ok(claim_id)
}

pub fn verify_username_claim(username: &str, signature: &[u8]) -> Result<Option<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let now = chrono::Utc::now().timestamp_millis();
    let result = conn
        .query_row(
            "SELECT user_id FROM username_claims WHERE username = ?1 AND expires_at > ?2 AND signature = ?3",
            params![username, now, signature],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

pub fn consume_username_claim(username: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "DELETE FROM username_claims WHERE username = ?1",
        params![username],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_messages_for_conversation(
    conversation_id: String,
) -> Result<
    Vec<(
        String,
        Option<String>,
        String,
        String,
        Option<String>,
        i64,
        String,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT sender, receiver, ciphertext, nonce, aad, timestamp, status FROM messages WHERE conversation_id = ?1 ORDER BY timestamp ASC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([conversation_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut messages = Vec::new();
    for r in rows {
        messages.push(r.map_err(|e| e.to_string())?);
    }
    Ok(messages)
}

fn snapshot_database_for_backup() -> Result<Zeroizing<Vec<u8>>, String> {
    const SNAPSHOT_SCHEMA: &str = "backup_snapshot";
    let database = DB.get().ok_or("Database is not initialized")?;
    let mut source = database.lock().map_err(|error| error.to_string())?;
    source
        .execute_batch("ATTACH DATABASE ':memory:' AS backup_snapshot KEY '';")
        .map_err(|error| format!("Unable to prepare in-memory backup snapshot: {error}"))?;

    let snapshot = (|| {
        source
            .query_row("SELECT sqlcipher_export('backup_snapshot')", [], |_| Ok(()))
            .map_err(|error| format!("Unable to snapshot encrypted database: {error}"))?;
        let serialized = source
            .serialize(SNAPSHOT_SCHEMA)
            .map_err(|error| format!("Unable to serialize backup snapshot: {error}"))?;
        Ok(Zeroizing::new(serialized.to_vec()))
    })();
    let detach = source.execute_batch("DETACH DATABASE backup_snapshot;");
    match (snapshot, detach) {
        (Ok(data), Ok(())) => Ok(data),
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(format!(
            "Unable to release in-memory backup snapshot: {error}"
        )),
    }
}

fn write_backup_blob(path: &str, frame: &[u8], audit_event: &str) -> Result<(), String> {
    // No network I/O by design: the sealed frame leaves only through this
    // user-selected local path.
    let blob = Zeroizing::new(backup::encode_backup_blob(frame)?);
    std::fs::write(path, blob.as_bytes()).map_err(|error| error.to_string())?;
    log_audit(audit_event, Some(path), "info").ok();
    Ok(())
}

fn export_backup_inner(path: &str, passphrase: &str) -> Result<(), String> {
    let db_data = snapshot_database_for_backup()?;
    let mut salt = [0u8; backup::BACKUP_SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let key = backup::derive_legacy_backup_key(passphrase, &salt)?;
    let frame = backup::seal_backup(
        &db_data,
        &key,
        &salt,
        backup::BACKUP_MAGIC_V2,
        backup::BACKUP_AAD_V2,
    )?;
    write_backup_blob(path, &frame, "backup_exported")
}

fn export_backup_with_mnemonic_inner(path: &str, mnemonic: &str) -> Result<(), String> {
    let db_data = snapshot_database_for_backup()?;
    let mut salt = [0u8; backup::BACKUP_SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let key = backup::derive_backup_key_from_mnemonic(mnemonic, &salt)?;
    let frame = backup::seal_backup(
        &db_data,
        &key,
        &salt,
        backup::BACKUP_MAGIC_V3,
        backup::BACKUP_AAD_V3,
    )?;
    write_backup_blob(path, &frame, "backup_exported")
}

/// Export an offline backup whose key is derived from a 24-word BIP39 phrase.
pub fn export_backup_with_mnemonic(path: String, mnemonic: String) -> Result<(), String> {
    let mnemonic = Zeroizing::new(mnemonic);
    export_backup_with_mnemonic_inner(&path, &mnemonic)
}

/// Alias for callers that describe the operation as "export to mnemonic".
pub fn export_backup_to_mnemonic(path: String, mnemonic: String) -> Result<(), String> {
    export_backup_with_mnemonic(path, mnemonic)
}

pub fn export_backup_to(path: String, passphrase: String) -> Result<(), String> {
    let result = export_backup_inner(&path, &passphrase);
    let mut passphrase = passphrase;
    passphrase.zeroize();
    result
}

#[cfg(test)]
pub(crate) fn test_export_backup_with_database_mutation(
    path: &Path,
    passphrase: &str,
    mutate: impl FnOnce(&Connection) -> Result<(), String>,
) -> Result<(), String> {
    let db_path = DB_PATH.get().ok_or("DB path unknown")?;
    let database = DB.get().ok_or("Database is not initialized")?;
    let live_connection = database.lock().map_err(|error| error.to_string())?;
    live_connection
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .map_err(|error| error.to_string())?;
    let source_bytes = std::fs::read(db_path).map_err(|error| error.to_string())?;
    drop(live_connection);

    let mutated_path = unique_sibling_path(db_path, "test-mutated");
    std::fs::write(&mutated_path, source_bytes).map_err(|error| error.to_string())?;
    let mutated_connection = Connection::open(&mutated_path).map_err(|error| error.to_string())?;
    if let Err(error) = mutate(&mutated_connection) {
        drop(mutated_connection);
        remove_file_report(&mutated_path);
        return Err(error);
    }
    drop(mutated_connection);
    let db_data = Zeroizing::new(std::fs::read(&mutated_path).map_err(|error| error.to_string())?);
    remove_file_report(&mutated_path);

    let mut salt = [0u8; backup::BACKUP_SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let key = backup::derive_legacy_backup_key(passphrase, &salt)?;
    let frame = backup::seal_backup(
        &db_data,
        &key,
        &salt,
        backup::BACKUP_MAGIC_V2,
        backup::BACKUP_AAD_V2,
    )?;
    let blob = backup::encode_backup_blob(&frame)?;
    std::fs::write(path, blob.as_bytes()).map_err(|error| error.to_string())
}

#[cfg(test)]
pub(crate) fn test_clear_profiles() -> Result<(), String> {
    let database = DB.get().ok_or("Database is not initialized")?;
    let conn = database.lock().map_err(|error| error.to_string())?;

    conn.execute("PRAGMA foreign_keys = OFF", [])
        .map_err(|error| error.to_string())?;
    let result = conn
        .execute("DELETE FROM profiles", [])
        .map(|_| ())
        .map_err(|error| error.to_string());
    conn.execute("PRAGMA foreign_keys = ON", [])
        .map_err(|error| error.to_string())?;
    result
}

pub(crate) fn stage_backup(path: &str, passphrase: &str) -> Result<StagedBackup, String> {
    let credential = Zeroizing::new(passphrase.to_string());
    stage_backup_with_credential(path, &credential)
}

/// Stage a v3 backup using the user's written-down BIP39 phrase.
pub(crate) fn stage_backup_with_mnemonic(
    path: &str,
    mnemonic: &str,
) -> Result<StagedBackup, String> {
    let credential = Zeroizing::new(mnemonic.to_string());
    stage_backup_with_credential(path, &credential)
}

fn stage_backup_with_credential(path: &str, credential: &str) -> Result<StagedBackup, String> {
    let db_path = DB_PATH.get().ok_or(r#"DB path unknown "#.to_string())?;
    // Local file read only. Decoded frames and decrypted database bytes are both
    // `Zeroizing`, so every early return wipes them immediately.
    let source = Zeroizing::new(std::fs::read(path).map_err(|e| e.to_string())?);
    let frame = backup::decode_backup_blob(&source)?;
    let (magic, salt) = backup::frame_header(&frame)?;
    let key = if &magic == backup::BACKUP_MAGIC_V2 {
        backup::derive_legacy_backup_key(credential, &salt)?
    } else {
        backup::derive_backup_key_from_mnemonic(credential, &salt)?
    };
    let db_data = backup::open_backup(&frame, &key)?;

    #[cfg(test)]
    if take_restore_failpoint(RestoreFailpoint::AfterDecrypt) {
        return Err("Injected failure after backup decryption".to_string());
    }

    let restore_path = unique_sibling_path(db_path, "restore-stage");
    {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let write_result = (|| {
            let mut file = options.open(&restore_path)?;
            file.write_all(&db_data)?;
            file.sync_all()
        })();
        if let Err(error) = write_result {
            remove_file_report(&restore_path);
            return Err(error.to_string());
        }
    }
    #[cfg(test)]
    if take_restore_failpoint(RestoreFailpoint::AfterStageWrite) {
        remove_file_report(&restore_path);
        return Err("Injected failure after staged database write".to_string());
    }

    let staged_connection = Connection::open(&restore_path).map_err(|e| {
        remove_file_report(&restore_path);
        format!("Invalid backup database: {e}")
    })?;
    let integrity = staged_connection
        .query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
        .map_err(|e| {
            remove_file_report(&restore_path);
            format!("Backup database integrity check failed: {e}")
        })?;
    if integrity != "ok" {
        drop(staged_connection);
        remove_file_report(&restore_path);
        return Err(format!("Backup database is corrupt: {integrity}"));
    }
    #[cfg(test)]
    if take_restore_failpoint(RestoreFailpoint::AfterIntegrityCheck) {
        drop(staged_connection);
        remove_file_report(&restore_path);
        return Err("Injected failure after staged database integrity check".to_string());
    }

    // Require the expected application tables before presenting staging as usable.
    if let Err(error) = load_profile_from_connection(&staged_connection)
        .and_then(|_| get_active_session_keys_from_connection(&staged_connection).map(|_| ()))
    {
        drop(staged_connection);
        remove_file_report(&restore_path);
        return Err(format!(
            "Backup database is missing required application data: {error}"
        ));
    }

    Ok(StagedBackup {
        path: restore_path,
        connection: Some(staged_connection),
    })
}

pub fn import_backup_from(_path: String, passphrase: String) -> Result<(), String> {
    let mut passphrase = passphrase;
    passphrase.zeroize();
    Err(
        "Backup restore requires profile PIN verification; use import_backup_from_unlock_profile"
            .into(),
    )
}

/// Fully decrypt, authenticate, and integrity-check a mnemonic backup without
/// activating it. The staged copy is removed immediately; no network I/O occurs.
pub fn verify_backup_mnemonic(path: String, mnemonic: String) -> Result<(), String> {
    let staged = stage_backup_with_mnemonic(&path, &mnemonic)?;
    drop(staged);
    Ok(())
}

pub fn add_trusted_device(
    device_id: String,
    device_name: String,
    fingerprint: String,
    public_key: String,
    is_current: bool,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO trusted_devices (device_id, device_name, fingerprint, public_key, is_current_device, added_at, last_seen_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(device_id) DO UPDATE SET last_seen_at = excluded.last_seen_at",
        params![device_id, device_name, fingerprint, public_key, is_current as i32, now, now],
    )
    .map_err(|e| e.to_string())?;
    log_audit("device_added", Some(&device_id), "info").ok();
    Ok(())
}

pub fn add_trusted_device_hybrid(
    device_id: String,
    device_name: String,
    fingerprint: String,
    ed25519_public_key: String,
    ml_dsa_public_key: &[u8],
    ml_dsa_generation: u64,
    is_current: bool,
) -> Result<(), String> {
    let ed_key = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&ed25519_public_key)
        .map_err(|error| format!("Invalid trusted-device Ed25519 key: {error}"))?;
    if device_id.trim().is_empty()
        || ed_key.len() != 32
        || ml_dsa_public_key.len() != core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES
        || ml_dsa_generation == 0
    {
        return Err("Invalid hybrid trusted-device identity record".to_string());
    }

    let conn = DB.get().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|error| error.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let updated = conn
        .execute(
            "INSERT INTO trusted_devices
                (device_id, device_name, fingerprint, public_key, ml_dsa_public_key,
                 ml_dsa_generation, is_current_device, added_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
             ON CONFLICT(device_id) DO UPDATE SET last_seen_at = excluded.last_seen_at
             WHERE trusted_devices.public_key = excluded.public_key
               AND trusted_devices.ml_dsa_public_key = excluded.ml_dsa_public_key
               AND trusted_devices.ml_dsa_generation = excluded.ml_dsa_generation",
            params![
                device_id,
                device_name,
                fingerprint,
                ed25519_public_key,
                ml_dsa_public_key,
                i64::try_from(ml_dsa_generation)
                    .map_err(|_| "Trusted-device generation is out of range".to_string())?,
                is_current as i32,
                now,
            ],
        )
        .map_err(|error| format!("Failed to store hybrid trusted device: {error}"))?;
    if updated != 1 {
        return Err(
            "Conflicting trusted-device identity; authenticate a versioned key rotation first"
                .to_string(),
        );
    }
    log_audit("device_added", Some(&device_id), "info").ok();
    Ok(())
}

pub fn get_trusted_devices() -> Result<Vec<(String, String, String, String, i32, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT device_id, device_name, fingerprint, public_key, is_revoked, last_seen_at FROM trusted_devices WHERE is_revoked = 0 ORDER BY added_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut devices = Vec::new();
    for r in rows {
        devices.push(r.map_err(|e| e.to_string())?);
    }
    Ok(devices)
}

/// Load groups for a user
pub fn load_groups_for_user(
    user_id: &str,
) -> Result<Vec<(String, String, String, i32, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT g.group_id, g.group_name, g.owner_id, g.member_count, g.created_at
         FROM groups g
         JOIN group_members gm ON g.group_id = gm.group_id
         WHERE gm.user_id = ?1 AND gm.is_active = 1 AND g.is_active = 1
         ORDER BY g.created_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![user_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut groups = Vec::new();
    for r in rows {
        groups.push(r.map_err(|e| e.to_string())?);
    }
    Ok(groups)
}

pub fn revoke_device(device_id: String) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE trusted_devices SET is_revoked = 1 WHERE device_id = ?1",
        params![device_id.clone()],
    )
    .map_err(|e| e.to_string())?;
    log_audit("device_revoked", Some(&device_id), "warning").ok();
    Ok(())
}

pub fn save_backup_metadata(
    backup_id: String,
    device_id: String,
    checksum: String,
    encrypted_size: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO backup_metadata (backup_id, backup_timestamp, device_id, checksum, encrypted_size, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![backup_id, now, device_id, checksum, encrypted_size, now],
    )
    .map_err(|e| e.to_string())?;
    log_audit("backup_created", None, "info").ok();
    Ok(())
}

pub fn get_backup_metadata() -> Result<Vec<(String, i64, String, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT backup_id, backup_timestamp, device_id, checksum FROM backup_metadata ORDER BY backup_timestamp DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|e| e.to_string())?;
    let mut backups = Vec::new();
    for r in rows {
        backups.push(r.map_err(|e| e.to_string())?);
    }
    Ok(backups)
}

pub fn log_audit(event_type: &str, data: Option<&str>, severity: &str) -> Result<(), String> {
    let Some(conn) = DB.get() else {
        return Ok(());
    };
    // Use try_lock to avoid deadlock when caller already holds DB lock
    // (e.g., store_session_key holds lock and then logs). If busy, skip audit.
    let Ok(conn) = conn.try_lock() else {
        return Ok(());
    };
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO audit_log (event_type, event_data, timestamp, severity) VALUES (?1, ?2, ?3, ?4)",
        params![event_type, data, now, severity],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn create_group(
    group_id: &str,
    group_name: &str,
    owner_id: &str,
    group_key_id: &str,
    now: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO groups (group_id, group_name, owner_id, member_count, created_at, updated_at, group_key_id, group_key_rotation)
         VALUES (?1, ?2, ?3, 1, ?4, ?4, ?5, ?6)",
        params![group_id, group_name, owner_id, now, group_key_id, now + 7 * 24 * 3600 * 1000],
    )
    .map_err(|error| error.to_string())?;
    conn.execute(
        "INSERT INTO group_members (member_id, group_id, user_id, display_name, role, joined_at, last_seen)
         VALUES (?1, ?2, ?3, ?4, 'owner', ?5, ?5)",
        params![uuid::Uuid::new_v4().to_string(), group_id, owner_id, owner_id, now],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn migrate_group_call_participants(conn: &rusqlite::Connection) -> Result<(), String> {
    let current_columns: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('group_call_participants') WHERE name IN ('is_host', 'tracks_json')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if current_columns == 2 {
        return Ok(());
    }

    conn.execute_batch("SAVEPOINT group_call_participants_migration;")
        .map_err(|error| error.to_string())?;
    let migration_result = (|| -> Result<(), String> {
        conn.execute_batch(
            "DROP TABLE IF EXISTS group_call_participants_migrated;
             CREATE TABLE group_call_participants_migrated (
            call_id TEXT NOT NULL,
            participant_id TEXT NOT NULL,
            display_name TEXT NOT NULL,
            is_host INTEGER NOT NULL DEFAULT 0,
            joined_at INTEGER NOT NULL,
            tracks_json TEXT NOT NULL,
            PRIMARY KEY (call_id, participant_id),
            FOREIGN KEY (call_id) REFERENCES group_call_sessions(call_id) ON DELETE CASCADE
        );",
        )
        .map_err(|error| error.to_string())?;

        let legacy_rows: Vec<(String, String, String, String, i64, Option<String>)> = {
            let mut statement = conn
                .prepare(
                    "SELECT participant_id, call_id, user_id, display_name, joined_at, media_session_json FROM group_call_participants",
                )
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                })
                .map_err(|error| error.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        };

        for (participant_id, call_id, user_id, display_name, joined_at, media_json) in legacy_rows {
            let host_id: Option<String> = conn
                .query_row(
                    "SELECT host_id FROM group_call_sessions WHERE call_id = ?1",
                    [&call_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|error| error.to_string())?;
            let tracks: Vec<crate::api::MediaTrack> = media_json
                .as_deref()
                .and_then(|json| serde_json::from_str(json).ok())
                .unwrap_or_default();
            let tracks_json = serde_json::to_string(&tracks).map_err(|error| error.to_string())?;
            conn.execute(
                "INSERT INTO group_call_participants_migrated (call_id, participant_id, display_name, is_host, joined_at, tracks_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    call_id,
                    participant_id,
                    display_name,
                    i64::from(host_id.as_deref() == Some(user_id.as_str())),
                    joined_at,
                    tracks_json,
                ],
            )
            .map_err(|error| error.to_string())?;
        }

        conn.execute_batch(
            "DROP TABLE group_call_participants;
             ALTER TABLE group_call_participants_migrated RENAME TO group_call_participants;
             CREATE INDEX IF NOT EXISTS idx_group_call_participants_call_id ON group_call_participants(call_id);",
        )
        .map_err(|error| error.to_string())
    })();

    match migration_result {
        Ok(()) => conn
            .execute_batch("RELEASE group_call_participants_migration;")
            .map_err(|error| error.to_string()),
        Err(error) => {
            conn.execute_batch(
                "ROLLBACK TO group_call_participants_migration;
                 RELEASE group_call_participants_migration;",
            )
            .map_err(|rollback_error| {
                format!("{error}; group-call migration rollback failed: {rollback_error}")
            })?;
            Err(error)
        }
    }
}

pub fn add_group_member(
    group_id: &str,
    user_id: &str,
    display_name: &str,
    role: &str,
    now: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO group_members (member_id, group_id, user_id, display_name, role, joined_at, last_seen)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
         ON CONFLICT(group_id, user_id) DO UPDATE SET is_active = 1, display_name = excluded.display_name, last_seen = excluded.last_seen",
        params![uuid::Uuid::new_v4().to_string(), group_id, user_id, display_name, role, now],
    ).map_err(|e| e.to_string())?;
    conn.execute("UPDATE groups SET member_count = (SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND is_active = 1), updated_at = ?2 WHERE group_id = ?1", params![group_id, now]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn remove_group_member(group_id: &str, user_id: &str, now: i64) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute("UPDATE group_members SET is_active = 0, last_seen = ?1 WHERE group_id = ?2 AND user_id = ?3", params![now, group_id, user_id]).map_err(|e| e.to_string())?;
    conn.execute("UPDATE groups SET member_count = (SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND is_active = 1), updated_at = ?2 WHERE group_id = ?1", params![group_id, now]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn save_group_state(
    group_id: &str,
    group_key_id: &str,
    epoch: u64,
    state: &[u8],
    now: i64,
) -> Result<(), String> {
    save_group_state_with_membership(group_id, group_key_id, epoch, state, now, &[], &[])
}

pub fn save_group_state_with_membership(
    group_id: &str,
    group_key_id: &str,
    epoch: u64,
    state: &[u8],
    now: i64,
    added_members: &[(String, String)],
    removed_members: &[String],
) -> Result<(), String> {
    if state.len() <= 24 + 16 {
        return Err("Group state must be encrypted before persistence".to_string());
    }
    let epoch =
        i64::try_from(epoch).map_err(|_| "Group epoch exceeds SQLite INTEGER range".to_string())?;
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let mut conn = conn.lock().map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let group_exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM groups WHERE group_id = ?1)",
            params![group_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !group_exists {
        return Err("Cannot save group state for an unknown group".to_string());
    }
    tx.execute(
        "INSERT INTO group_keys (group_key_id, group_id, key_material, version, created_at, expires_at, creator_id)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, owner_id FROM groups WHERE group_id = ?2
         ON CONFLICT(group_key_id) DO UPDATE SET key_material = excluded.key_material, version = excluded.version, expires_at = excluded.expires_at",
        params![group_key_id, group_id, state, epoch, now, now + 30 * 24 * 3600 * 1000],
    ).map_err(|e| e.to_string())?;
    for (member_id, display_name) in added_members {
        tx.execute(
            "INSERT INTO group_members (member_id, group_id, user_id, display_name, role, joined_at, last_seen)
             VALUES (?1, ?2, ?3, ?4, 'member', ?5, ?5)
             ON CONFLICT(group_id, user_id) DO UPDATE
             SET is_active = 1, display_name = excluded.display_name, last_seen = excluded.last_seen",
            params![uuid::Uuid::new_v4().to_string(), group_id, member_id, display_name, now],
        )
        .map_err(|e| e.to_string())?;
    }
    for member_id in removed_members {
        let changed = tx
            .execute(
                "UPDATE group_members SET is_active = 0, last_seen = ?1
                 WHERE group_id = ?2 AND user_id = ?3 AND is_active = 1",
                params![now, group_id, member_id],
            )
            .map_err(|e| e.to_string())?;
        if changed != 1 {
            return Err(format!(
                "Cannot remove inactive or unknown group member {member_id}"
            ));
        }
    }
    tx.execute(
        "UPDATE groups
         SET group_key_id = ?1, group_key_rotation = ?2, updated_at = ?3,
             member_count = (SELECT COUNT(*) FROM group_members WHERE group_id = ?4 AND is_active = 1)
         WHERE group_id = ?4",
        params![group_key_id, now + 7 * 24 * 3600 * 1000, now, group_id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_group_state(group_id: &str) -> Result<Option<(String, u64, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.query_row("SELECT group_key_id, version, key_material FROM group_keys WHERE group_id = ?1 ORDER BY version DESC LIMIT 1", params![group_id], |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64, row.get(2)?))).optional().map_err(|e| e.to_string())
}

pub fn load_group_members(group_id: &str) -> Result<Vec<(String, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT user_id, display_name FROM group_members WHERE group_id = ?1 AND is_active = 1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![group_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|e| e.to_string())?;
    rows.map(|row| row.map_err(|e| e.to_string())).collect()
}

pub fn store_group_message(
    message_id: &str,
    group_id: &str,
    sender_id: &str,
    timestamp: i64,
    sequence_number: u64,
    group_key_id: Option<&str>,
    encrypted_payload: &[u8],
    nonce: &[u8],
    signature: &[u8],
) -> Result<(), String> {
    let sequence_number = i64::try_from(sequence_number)
        .map_err(|_| "Group message sequence exceeds SQLite INTEGER range".to_string())?;
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute("INSERT INTO group_messages (message_id, group_id, sender_id, content, timestamp, sequence_number, group_key_id, encrypted_payload, nonce, signature) VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, ?9)", params![message_id, group_id, sender_id, timestamp, sequence_number, group_key_id, encrypted_payload, nonce, signature]).map_err(|e| e.to_string())?;
    Ok(())
}

/// Group Call Session Database Functions
/// These support the SFU (Selective Forwarding Unit) group call architecture
/// Initialize group call tables
fn ensure_group_call_tables(conn: &rusqlite::Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_call_sessions (
            call_id TEXT PRIMARY KEY,
            group_id TEXT NOT NULL,
            host_id TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            max_participants INTEGER NOT NULL DEFAULT 10,
            recording_enabled INTEGER NOT NULL DEFAULT 0,
            screen_share_enabled INTEGER NOT NULL DEFAULT 1,
            is_active INTEGER NOT NULL DEFAULT 1,
            session_json TEXT NOT NULL
        );
        
        CREATE TABLE IF NOT EXISTS group_call_participants (
            call_id TEXT NOT NULL,
            participant_id TEXT NOT NULL,
            display_name TEXT NOT NULL,
            is_host INTEGER NOT NULL DEFAULT 0,
            joined_at INTEGER NOT NULL,
            tracks_json TEXT NOT NULL,
            PRIMARY KEY (call_id, participant_id),
            FOREIGN KEY (call_id) REFERENCES group_call_sessions(call_id) ON DELETE CASCADE
        );
        
        CREATE TABLE IF NOT EXISTS screen_share_sessions (
            session_id TEXT PRIMARY KEY,
            call_id TEXT NOT NULL,
            participant_id TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            ended_at INTEGER,
            is_active INTEGER NOT NULL DEFAULT 1,
            FOREIGN KEY (call_id) REFERENCES group_call_sessions(call_id) ON DELETE CASCADE
        );
        
        CREATE INDEX IF NOT EXISTS idx_group_call_sessions_group_id ON group_call_sessions(group_id);
        CREATE INDEX IF NOT EXISTS idx_group_call_participants_call_id ON group_call_participants(call_id);
        CREATE INDEX IF NOT EXISTS idx_screen_share_sessions_call_id ON screen_share_sessions(call_id);
        ",
    ).map_err(|e| e.to_string())?;
    migrate_group_call_participants(conn)
}

/// Create a new group call session
pub fn create_group_call_session(session: &crate::api::GroupCallSession) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_group_call_tables(&conn)?;

    let session_json = serde_json::to_string(session).map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "INSERT INTO group_call_sessions (call_id, group_id, host_id, created_at, updated_at, max_participants, recording_enabled, screen_share_enabled, is_active, session_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            &session.call_id,
            &session.group_id,
            &session.host_id,
            session.created_at,
            now,
            session.max_participants,
            if session.recording_enabled { 1 } else { 0 },
            if session.screen_share_enabled { 1 } else { 0 },
            1,
            &session_json
        ],
    ).map_err(|e| e.to_string())?;

    // Insert host as first participant
    let host_participant = session.participants.first().cloned().unwrap_or_else(|| {
        crate::api::ParticipantMediaState {
            participant_id: session.host_id.clone(),
            display_name: "Host".to_string(),
            tracks: vec![],
            is_host: true,
            joined_at: now,
        }
    });
    let tracks_json = serde_json::to_string(&host_participant.tracks).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO group_call_participants (call_id, participant_id, display_name, is_host, joined_at, tracks_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            &session.call_id,
            &host_participant.participant_id,
            &host_participant.display_name,
            if host_participant.is_host { 1 } else { 0 },
            host_participant.joined_at,
            &tracks_json
        ],
    ).map_err(|e| e.to_string())?;

    log_audit("group_call_created", Some(&session.call_id), "info").ok();
    Ok(())
}

/// Get an active group call session for a group
pub fn get_active_group_call(
    group_id: &str,
) -> Result<Option<crate::api::GroupCallSession>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_group_call_tables(&conn)?;

    let mut stmt = conn
        .prepare("SELECT session_json FROM group_call_sessions WHERE group_id = ?1 AND is_active = 1 ORDER BY created_at DESC LIMIT 1")
        .map_err(|e| e.to_string())?;

    let session_json: Option<String> = stmt
        .query_row([group_id], |row| row.get(0))
        .optional()
        .map_err(|e| e.to_string())?;

    if let Some(json) = session_json {
        let session: crate::api::GroupCallSession =
            serde_json::from_str(&json).map_err(|e| e.to_string())?;
        Ok(Some(session))
    } else {
        Ok(None)
    }
}

/// Get a group call session by call_id
pub fn get_group_call_session(
    call_id: &str,
) -> Result<Option<crate::api::GroupCallSession>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_group_call_tables(&conn)?;

    let session_json: Option<String> = conn
        .query_row(
            "SELECT session_json FROM group_call_sessions WHERE call_id = ?1 AND is_active = 1",
            [call_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    if let Some(json) = session_json {
        let mut session: crate::api::GroupCallSession =
            serde_json::from_str(&json).map_err(|e| e.to_string())?;

        // Load participants
        let mut stmt = conn
            .prepare("SELECT participant_id, display_name, is_host, joined_at, tracks_json FROM group_call_participants WHERE call_id = ?1")
            .map_err(|e| e.to_string())?;
        let participants: Vec<crate::api::ParticipantMediaState> = stmt
            .query_map([call_id], |row| {
                let participant_id: String = row.get(0)?;
                let display_name: String = row.get(1)?;
                let is_host: i64 = row.get(2)?;
                let joined_at: i64 = row.get(3)?;
                let tracks_json: String = row.get(4)?;
                let tracks: Vec<crate::api::MediaTrack> =
                    serde_json::from_str(&tracks_json).unwrap_or_default();
                Ok(crate::api::ParticipantMediaState {
                    participant_id,
                    display_name,
                    tracks,
                    is_host: is_host != 0,
                    joined_at,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        session.participants = participants;
        Ok(Some(session))
    } else {
        Ok(None)
    }
}

/// Update group call session
pub fn update_group_call_session(session: &crate::api::GroupCallSession) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_group_call_tables(&conn)?;

    let session_json = serde_json::to_string(session).map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "UPDATE group_call_sessions SET host_id = ?1, updated_at = ?2, max_participants = ?3, recording_enabled = ?4, screen_share_enabled = ?5, session_json = ?6 WHERE call_id = ?7",
        params![
            &session.host_id,
            now,
            session.max_participants,
            if session.recording_enabled { 1 } else { 0 },
            if session.screen_share_enabled { 1 } else { 0 },
            &session_json,
            &session.call_id
        ],
    ).map_err(|e| e.to_string())?;

    // Update participants
    for participant in &session.participants {
        let tracks_json = serde_json::to_string(&participant.tracks).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT OR REPLACE INTO group_call_participants (call_id, participant_id, display_name, is_host, joined_at, tracks_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                &session.call_id,
                &participant.participant_id,
                &participant.display_name,
                if participant.is_host { 1 } else { 0 },
                participant.joined_at,
                &tracks_json
            ],
        ).map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// End group call session
pub fn end_group_call_session(call_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_group_call_tables(&conn)?;

    conn.execute(
        "UPDATE group_call_sessions SET is_active = 0 WHERE call_id = ?1",
        [call_id],
    )
    .map_err(|e| e.to_string())?;

    log_audit("group_call_ended", Some(call_id), "info").ok();
    Ok(())
}

/// List group calls for a group
pub fn list_group_calls(group_id: &str) -> Result<Vec<crate::api::GroupCallSession>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_group_call_tables(&conn)?;

    // First get all session JSONs
    let mut stmt = conn
        .prepare("SELECT session_json FROM group_call_sessions WHERE group_id = ?1 AND is_active = 1 ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;

    let session_jsons: Vec<String> = stmt
        .query_map([group_id], |row| row.get(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    let mut calls = Vec::new();
    for json in session_jsons {
        let mut session: crate::api::GroupCallSession =
            serde_json::from_str(&json).map_err(|e| e.to_string())?;

        // Load participants
        let mut p_stmt = conn
            .prepare("SELECT participant_id, display_name, is_host, joined_at, tracks_json FROM group_call_participants WHERE call_id = ?1")
            .map_err(|e| e.to_string())?;
        let participants = p_stmt
            .query_map([&session.call_id], |row| {
                let participant_id: String = row.get(0)?;
                let display_name: String = row.get(1)?;
                let is_host: i64 = row.get(2)?;
                let joined_at: i64 = row.get(3)?;
                let tracks_json: String = row.get(4)?;
                let tracks: Vec<crate::api::MediaTrack> =
                    serde_json::from_str(&tracks_json).unwrap_or_default();
                Ok(crate::api::ParticipantMediaState {
                    participant_id,
                    display_name,
                    tracks,
                    is_host: is_host != 0,
                    joined_at,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        session.participants = participants;
        calls.push(session);
    }
    Ok(calls)
}

/// Get screen share sessions for a call
pub fn get_screen_share_sessions(
    call_id: &str,
) -> Result<Vec<crate::api::ScreenShareSession>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_group_call_tables(&conn)?;

    let mut stmt = conn
        .prepare("SELECT session_id, call_id, participant_id, started_at, ended_at, is_active FROM screen_share_sessions WHERE call_id = ?1 ORDER BY started_at DESC")
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([call_id], |row| {
            Ok(crate::api::ScreenShareSession {
                session_id: row.get(0)?,
                call_id: row.get(1)?,
                participant_id: row.get(2)?,
                started_at: row.get(3)?,
                ended_at: row.get(4)?,
                is_active: row.get::<_, i64>(5)? != 0,
            })
        })
        .map_err(|e| e.to_string())?;

    let mut sessions = Vec::new();
    for r in rows {
        sessions.push(r.map_err(|e| e.to_string())?);
    }
    Ok(sessions)
}

/// Check if user is a group member
pub fn is_group_member(group_id: &str, user_id: &str) -> Result<bool, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND user_id = ?2 AND is_active = 1",
            params![group_id, user_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;

    Ok(count > 0)
}

/// Get contact name
pub fn get_contact_name(user_id: &str) -> Result<Option<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let name: Option<String> = conn
        .query_row(
            "SELECT name FROM contacts WHERE peer_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(name)
}

pub fn get_audit_log(limit: i64) -> Result<Vec<(String, Option<String>, i64, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT event_type, event_data, timestamp, severity FROM audit_log ORDER BY timestamp DESC LIMIT ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([limit], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|e| e.to_string())?;
    let mut logs = Vec::new();
    for r in rows {
        logs.push(r.map_err(|e| e.to_string())?);
    }
    Ok(logs)
}

// Phase 2: Message Management Functions

/// Store a message envelope in the database
pub fn store_message_envelope(
    message_id: String,
    sender_id: String,
    recipient_id: String,
    conversation_id: String,
    timestamp: i64,
    sequence_number: u64,
    encrypted_payload: Vec<u8>,
    nonce: Vec<u8>,
    signature: Vec<u8>,
    session_key_id: String,
) -> Result<(), String> {
    let sequence_number = i64::try_from(sequence_number)
        .map_err(|_| "Message sequence exceeds SQLite INTEGER range".to_string())?;
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    // P0 fix: envelopes must not fail when no `conversations` row exists yet
    // (1:1 `conv_<peer>` is implicit on first message). Upsert the parent row
    // so the insert below never hits `FOREIGN KEY constraint failed`.
    // `peer_id` best-effort: recipient unless it is ourselves.
    let now_ms = chrono::Utc::now().timestamp_millis();
    let peer_hint = if !recipient_id.trim().is_empty() {
        recipient_id.clone()
    } else {
        sender_id.clone()
    };
    let _ = conn.execute(
        "INSERT OR IGNORE INTO conversations (conversation_id, peer_id, updated_at)
         VALUES (?1, ?2, ?3)",
        params![&conversation_id, &peer_hint, now_ms],
    );
    conn.execute(
        "INSERT INTO message_envelopes 
         (message_id, sender_id, recipient_id, conversation_id, timestamp, sequence_number,
          encrypted_payload, nonce, signature, session_key_id, delivery_status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            &message_id,
            &sender_id,
            &recipient_id,
            &conversation_id,
            timestamp,
            sequence_number,
            encrypted_payload,
            nonce,
            signature,
            &session_key_id,
            "pending"
        ],
    )
    .map_err(|e| e.to_string())?;

    log_audit("message_stored", Some(&message_id), "info").ok();
    Ok(())
}

pub fn next_message_sequence(conversation_id: &str, sender_id: &str) -> Result<u64, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let next: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(sequence_number), -1) + 1
             FROM message_envelopes WHERE conversation_id = ?1 AND sender_id = ?2",
            params![conversation_id, sender_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    u64::try_from(next).map_err(|_| "Message sequence overflow".to_string())
}

/// Store a message in the SQLCipher-backed Dart outbox spool.
pub fn enqueue_dart_outbox(message: &str) -> Result<i64, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO dart_outbox_spool (message, created_at, delivered) VALUES (?1, ?2, 0)",
        params![message, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(conn.last_insert_rowid())
}

pub fn get_pending_dart_outbox(limit: usize) -> Result<Vec<(i64, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT id, message FROM dart_outbox_spool
             WHERE delivered = 0 ORDER BY id ASC LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get_pending_mailbox_deliveries(limit: usize) -> Result<Vec<(i64, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT id, message FROM dart_outbox_spool
             WHERE delivered = 0 AND dedup_key LIKE 'mailbox:%'
             ORDER BY id ASC LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Persist a mailbox DHT relay job until a quorum write succeeds.
pub fn enqueue_mailbox_relay(envelope_id: &str, envelope: &[u8]) -> Result<(), String> {
    if envelope_id.trim().is_empty()
        || envelope.is_empty()
        || envelope.len() > crate::protocol::MAX_PACKET_BYTES
    {
        return Err("Mailbox relay job has invalid identifier or size".to_string());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let existing: Option<Vec<u8>> = conn
        .query_row(
            "SELECT envelope FROM mailbox_relay_outbox WHERE envelope_id = ?1",
            [envelope_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(existing) = existing {
        return if existing == envelope {
            Ok(())
        } else {
            Err("Mailbox relay envelope ID conflicts with a pending job".to_string())
        };
    }
    conn.execute(
        "INSERT INTO mailbox_relay_outbox (envelope_id, envelope, created_at)
         VALUES (?1, ?2, ?3)",
        params![envelope_id, envelope, chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_pending_mailbox_relays(limit: usize) -> Result<Vec<(String, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT envelope_id, envelope FROM mailbox_relay_outbox
             ORDER BY created_at ASC LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit.min(100) as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn acknowledge_mailbox_relay(envelope_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM mailbox_relay_outbox WHERE envelope_id = ?1",
        [envelope_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Read undelivered messages from the durable spool in insertion order.
pub fn drain_dart_outbox(limit: usize) -> Result<Vec<String>, String> {
    get_pending_dart_outbox(limit)
        .map(|rows| rows.into_iter().map(|(_, message)| message).collect())
}

/// Remove acknowledged messages from the durable spool.
pub fn mark_dart_outbox_delivered(ids: &[i64]) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let placeholders = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "DELETE FROM dart_outbox_spool WHERE id IN ({})",
        placeholders
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let param_values: Vec<i64> = ids.to_vec();
    stmt.execute(rusqlite::params_from_iter(param_values.iter()))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Get count of undelivered messages in dart_outbox
pub fn dart_outbox_pending_count() -> Result<usize, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM dart_outbox_spool WHERE delivered = 0",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count as usize)
}

pub fn get_communities() -> Result<Vec<(String, String, String, Vec<String>)>, String> {
    let database = DB
        .get()
        .ok_or_else(|| "Database not initialized".to_string())?;
    let connection = database.lock().map_err(|error| error.to_string())?;
    let mut communities_statement = connection
        .prepare("SELECT community_id, name, description FROM communities ORDER BY rowid")
        .map_err(|error| error.to_string())?;
    let communities = communities_statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    let mut result = Vec::with_capacity(communities.len());
    for (community_id, name, description) in communities {
        let mut groups_statement = connection
            .prepare(
                "SELECT group_id FROM community_groups
                 WHERE community_id = ?1 ORDER BY position, rowid",
            )
            .map_err(|error| error.to_string())?;
        let group_ids = groups_statement
            .query_map(params![community_id], |row| row.get::<_, String>(0))
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        result.push((community_id, name, description, group_ids));
    }
    Ok(result)
}

pub fn save_community(
    community_id: &str,
    name: &str,
    description: &str,
    group_ids: &[String],
) -> Result<(), String> {
    if community_id.trim().is_empty() || name.trim().is_empty() {
        return Err("Community ID and name must not be empty".to_string());
    }
    let database = DB
        .get()
        .ok_or_else(|| "Database not initialized".to_string())?;
    let mut connection = database.lock().map_err(|error| error.to_string())?;
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "INSERT INTO communities (community_id, name, description)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(community_id) DO UPDATE SET
                name = excluded.name, description = excluded.description",
            params![community_id, name.trim(), description],
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "DELETE FROM community_groups WHERE community_id = ?1",
            params![community_id],
        )
        .map_err(|error| error.to_string())?;
    {
        let mut statement = transaction
            .prepare(
                "INSERT INTO community_groups (community_id, group_id, position)
                 VALUES (?1, ?2, ?3)",
            )
            .map_err(|error| error.to_string())?;
        for (position, group_id) in group_ids.iter().enumerate() {
            if group_id.trim().is_empty() {
                return Err("Community group ID must not be empty".to_string());
            }
            statement
                .execute(params![community_id, group_id, position as i64])
                .map_err(|error| error.to_string())?;
        }
    }
    transaction.commit().map_err(|error| error.to_string())
}

pub fn delete_community(community_id: &str) -> Result<(), String> {
    let database = DB
        .get()
        .ok_or_else(|| "Database not initialized".to_string())?;
    let mut connection = database.lock().map_err(|error| error.to_string())?;
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "DELETE FROM community_groups WHERE community_id = ?1",
            params![community_id],
        )
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "DELETE FROM communities WHERE community_id = ?1",
            params![community_id],
        )
        .map_err(|error| error.to_string())?;
    transaction.commit().map_err(|error| error.to_string())
}

pub fn get_group_member_roles() -> Result<Vec<(String, String, String)>, String> {
    let database = DB
        .get()
        .ok_or_else(|| "Database not initialized".to_string())?;
    let connection = database.lock().map_err(|error| error.to_string())?;
    let mut statement = connection
        .prepare(
            "SELECT group_id, peer_id, role FROM group_member_roles
             ORDER BY group_id, peer_id",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub fn save_group_member_roles(group_id: &str, roles: &[(String, String)]) -> Result<(), String> {
    if group_id.trim().is_empty() {
        return Err("Group ID must not be empty".to_string());
    }
    if roles
        .iter()
        .any(|(peer_id, role)| peer_id.trim().is_empty() || (role != "admin" && role != "member"))
    {
        return Err("Group roles contain an invalid peer ID or role".to_string());
    }
    let database = DB
        .get()
        .ok_or_else(|| "Database not initialized".to_string())?;
    let mut connection = database.lock().map_err(|error| error.to_string())?;
    let transaction = connection
        .transaction()
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "DELETE FROM group_member_roles WHERE group_id = ?1",
            params![group_id],
        )
        .map_err(|error| error.to_string())?;
    {
        let mut statement = transaction
            .prepare(
                "INSERT INTO group_member_roles (group_id, peer_id, role)
                 VALUES (?1, ?2, ?3)",
            )
            .map_err(|error| error.to_string())?;
        for (peer_id, role) in roles {
            statement
                .execute(params![group_id, peer_id, role])
                .map_err(|error| error.to_string())?;
        }
    }
    transaction.commit().map_err(|error| error.to_string())
}

/// Get messages for a conversation
pub fn get_messages_for_conversation(
    conversation_id: &str,
    limit: i64,
) -> Result<Vec<(String, String, i64, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare(
            "SELECT message_id, sender_id, timestamp, delivery_status 
             FROM message_envelopes
             WHERE conversation_id = ?1
             ORDER BY timestamp DESC
             LIMIT ?2",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![conversation_id, limit], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|e| e.to_string())?;

    let mut messages = Vec::new();
    for r in rows {
        messages.push(r.map_err(|e| e.to_string())?);
    }

    Ok(messages)
}

/// Store a session key
pub fn store_session_key(
    session_id: String,
    sender_id: String,
    recipient_id: String,
    root_key: Vec<u8>,
    chain_key: Vec<u8>,
    created_at: i64,
    expires_at: i64,
) -> Result<(), String> {
    if root_key.len() <= 24 + 16 || chain_key.len() <= 24 + 16 {
        return Err("Session keys must be encrypted before persistence".to_string());
    }
    {
        let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
        let conn = conn.lock().map_err(|e| e.to_string())?;

        conn.execute(
            "INSERT OR REPLACE INTO session_keys 
             (session_id, sender_id, recipient_id, root_key, chain_key, created_at, expires_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                &session_id,
                &sender_id,
                &recipient_id,
                root_key,
                chain_key,
                created_at,
                expires_at,
                "active"
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    // Release DB lock before audit log to avoid self-deadlock (log_audit locks DB)
    log_audit("session_key_created", Some(&session_id), "info").ok();
    Ok(())
}

pub fn store_session_key_with_ratchet_state(
    session_id: String,
    sender_id: String,
    recipient_id: String,
    root_key: Vec<u8>,
    chain_key: Vec<u8>,
    ratchet_state: Vec<u8>,
    created_at: i64,
    expires_at: i64,
) -> Result<(), String> {
    if root_key.len() <= 24 + 16 || chain_key.len() < 24 + 16 || ratchet_state.len() <= 24 + 16 {
        return Err(
            "Ratchet state and session keys must be encrypted before persistence".to_string(),
        );
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let mut conn = conn.lock().map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO session_keys
         (session_id, sender_id, recipient_id, root_key, chain_key, created_at,
          expires_at, status, dh_ephemeral_private)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', ?8)",
        params![
            session_id,
            sender_id,
            recipient_id,
            root_key,
            chain_key,
            created_at,
            expires_at,
            ratchet_state
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;

    drop(conn);
    log_audit("session_key_created", Some(&session_id), "info").ok();
    Ok(())
}

/// Get a session key
pub fn get_session_key(
    sender_id: &str,
    recipient_id: &str,
) -> Result<Option<(String, Vec<u8>, Vec<u8>, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT session_id, root_key, chain_key, expires_at 
             FROM session_keys
             WHERE sender_id = ?1 AND recipient_id = ?2 AND status = 'active'",
            params![sender_id, recipient_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

/// Get session key by its ID
pub fn get_session_key_by_id(session_id: &str) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT root_key, chain_key FROM session_keys WHERE session_id = ?1",
            params![session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

pub fn get_session_key_for_pair(
    session_id: &str,
    sender_id: &str,
    recipient_id: &str,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.query_row(
        "SELECT root_key, chain_key FROM session_keys
         WHERE session_id = ?1 AND sender_id = ?2 AND recipient_id = ?3
         AND status = 'active' AND expires_at > ?4",
        params![session_id, sender_id, recipient_id, now],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn get_active_session_keys(
) -> Result<Vec<(String, String, String, Vec<u8>, Vec<u8>, Option<Vec<u8>>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    get_active_session_keys_from_connection(&conn)
}

fn get_active_session_keys_from_connection(
    conn: &Connection,
) -> Result<Vec<ActiveSessionRow>, String> {
    let now = chrono::Utc::now().timestamp_millis();
    let mut statement = conn
        .prepare(
            "SELECT session_id, sender_id, recipient_id, root_key, chain_key,
                    dh_ephemeral_private
             FROM session_keys WHERE status = 'active' AND expires_at > ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(params![now], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    rows.map(|row| row.map_err(|e| e.to_string())).collect()
}

/// Update message status
pub fn update_message_status(message_id: &str, status: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "UPDATE message_envelopes 
         SET delivery_status = ?1, updated_at = ?2
         WHERE message_id = ?3",
        params![status, now, message_id],
    )
    .map_err(|e| e.to_string())?;

    log_audit("message_status_updated", Some(message_id), "info").ok();
    Ok(())
}

/// Store delivery receipt
pub fn store_delivery_receipt(
    receipt_id: String,
    message_id: String,
    recipient_id: String,
    receipt_type: String,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "INSERT OR REPLACE INTO delivery_receipts 
         (receipt_id, message_id, recipient_id, receipt_type, timestamp)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![&receipt_id, &message_id, &recipient_id, &receipt_type, now],
    )
    .map_err(|e| e.to_string())?;

    log_audit("delivery_receipt_stored", Some(&message_id), "info").ok();
    Ok(())
}

/// Get unread message count
pub fn get_unread_count(conversation_id: &str, user_id: &str) -> Result<u32, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let count: u32 = conn
        .query_row(
            "SELECT COUNT(*) FROM message_envelopes 
             WHERE conversation_id = ?1 
             AND recipient_id = ?2 
             AND delivery_status IN ('pending', 'delivered')",
            params![conversation_id, user_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;

    Ok(count)
}

/// Push Token Management
pub fn register_push_token(user_id: &str, token: &str, platform: &str) -> Result<(), String> {
    let db = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let mut conn = db.lock().map_err(|e| e.to_string())?;
    let transaction = conn.transaction().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let updated = transaction
        .execute(
            "UPDATE push_tokens SET user_id = ?1, platform = ?2, updated_at = ?3 WHERE token = ?4",
            params![user_id, platform, now, token],
        )
        .map_err(|e| e.to_string())?;
    let token_id = if updated == 0 {
        let token_id = uuid::Uuid::new_v4().to_string();
        transaction
            .execute(
                "INSERT INTO push_tokens (token_id, user_id, token, platform, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
                params![token_id, user_id, token, platform, now],
            )
            .map_err(|e| e.to_string())?;
        token_id
    } else {
        transaction
            .query_row(
                "SELECT token_id FROM push_tokens WHERE token = ?1 LIMIT 1",
                params![token],
                |row| row.get::<_, String>(0),
            )
            .map_err(|e| e.to_string())?
    };
    transaction.commit().map_err(|e| e.to_string())?;

    log_audit("push_token_registered", Some(&token_id), "info").ok();
    Ok(())
}

pub fn get_push_tokens(user_id: &str) -> Result<Vec<(String, String, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare("SELECT token_id, token, platform FROM push_tokens WHERE user_id = ?1")
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![user_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|e| e.to_string())?;

    let mut tokens = Vec::new();
    for r in rows {
        tokens.push(r.map_err(|e| e.to_string())?);
    }
    Ok(tokens)
}

pub fn remove_push_token(token: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute("DELETE FROM push_tokens WHERE token = ?1", params![token])
        .map_err(|e| e.to_string())?;

    log_audit("push_token_removed", Some("redacted"), "info").ok();
    Ok(())
}

// Pre-key bundle management for async X3DH
// alongside the Ed25519 `identity_key` (signature identity) so hybrid X3DH
// never confuses the two curves.
pub fn store_prekey_bundle(
    user_id: &str,
    bundle_id: &str,
    identity_key: &[u8],
    identity_x25519_key: &[u8],
    signed_prekey_id: &str,
    signed_prekey_public: &[u8],
    signed_prekey_signature: &[u8],
    signed_prekey_created_at: i64,
    one_time_prekeys_json: &str,
    kyber_public_key: &[u8],
    expires_at: i64,
    signed_prekey_secret_enc: &[u8],
) -> Result<(), String> {
    if identity_x25519_key.len() != 32 {
        return Err("X25519 identity key must be 32 bytes".to_string());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "INSERT INTO prekey_bundles
         (bundle_id, user_id, identity_key, identity_x25519_key, signed_prekey_id, signed_prekey_public,
          signed_prekey_signature, signed_prekey_created_at, one_time_prekeys_json,
          kyber_public_key, created_at, expires_at, signed_prekey_secret_enc)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(bundle_id) DO UPDATE SET
          identity_key = excluded.identity_key,
          identity_x25519_key = excluded.identity_x25519_key,
          signed_prekey_id = excluded.signed_prekey_id,
          signed_prekey_public = excluded.signed_prekey_public,
          signed_prekey_signature = excluded.signed_prekey_signature,
          signed_prekey_created_at = excluded.signed_prekey_created_at,
          one_time_prekeys_json = excluded.one_time_prekeys_json,
          kyber_public_key = excluded.kyber_public_key,
          expires_at = excluded.expires_at,
          signed_prekey_secret_enc = excluded.signed_prekey_secret_enc",
        params![
            bundle_id,
            user_id,
            identity_key,
            identity_x25519_key,
            signed_prekey_id,
            signed_prekey_public,
            signed_prekey_signature,
            signed_prekey_created_at,
            one_time_prekeys_json,
            kyber_public_key,
            now,
            expires_at,
            signed_prekey_secret_enc,
        ],
    )
    .map_err(|e| e.to_string())?;

    log_audit("prekey_bundle_stored", Some(bundle_id), "info").ok();
    Ok(())
}

/// Returns `(bundle_id, ed_identity, x_identity_opt, spk_id, spk_pub,
/// spk_sig, spk_created_at, otps_json, kyber_pub, expires_at, spk_secret_enc)`.
///
/// callers must fail closed (regenerate the bundle) instead of substituting
/// the Ed25519 key as an X25519 key.
pub fn get_prekey_bundle(
    user_id: &str,
) -> Result<
    Option<(
        String,
        Vec<u8>,
        Option<Vec<u8>>,
        String,
        Vec<u8>,
        Vec<u8>,
        i64,
        String,
        Vec<u8>,
        i64,
        Option<Vec<u8>>,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT bundle_id, identity_key, identity_x25519_key, signed_prekey_id, signed_prekey_public,
                signed_prekey_signature, signed_prekey_created_at, one_time_prekeys_json,
                kyber_public_key, expires_at, signed_prekey_secret_enc
         FROM prekey_bundles WHERE user_id = ?1 AND expires_at > ?2
         ORDER BY created_at DESC LIMIT 1",
            params![user_id, chrono::Utc::now().timestamp_millis()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                    row.get(8)?,
                    row.get(9)?,
                    row.get(10)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

pub fn get_mailbox_peer_x25519_identities(
    local_user_id: &str,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT bundle.user_id, bundle.identity_x25519_key
             FROM prekey_bundles AS bundle
             WHERE bundle.user_id != ?1 AND length(bundle.identity_x25519_key) = 32
               AND (
                   bundle.expires_at > ?2 - 604800000
                   OR bundle.created_at = (
                       SELECT MAX(latest.created_at)
                       FROM prekey_bundles AS latest
                       WHERE latest.user_id = bundle.user_id
                   )
               )",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![local_user_id, now], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn consume_one_time_prekey(
    user_id: &str,
    prekey_id: &str,
) -> Result<Option<(String, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    // Get the bundle
    let bundle: Option<(String, String)> = conn.query_row(
        "SELECT bundle_id, one_time_prekeys_json FROM prekey_bundles WHERE user_id = ?1 ORDER BY created_at DESC LIMIT 1",
        params![user_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).map_err(|e| e.to_string()).ok();

    if let Some((bundle_id, prekeys_json)) = bundle {
        let mut prekeys: serde_json::Value =
            serde_json::from_str(&prekeys_json).map_err(|e| e.to_string())?;
        if let Some(arr) = prekeys.as_array_mut() {
            for i in 0..arr.len() {
                if arr[i]["prekey_id"].as_str() == Some(prekey_id) {
                    let private_key = arr[i]["private_key"]
                        .as_str()
                        .ok_or("Missing private key")?;
                    let private_key = private_key.to_string();
                    // Remove the used prekey
                    arr.remove(i);
                    let updated_json =
                        serde_json::to_string(&prekeys).map_err(|e| e.to_string())?;

                    let now = chrono::Utc::now().timestamp_millis();
                    conn.execute(
                        "UPDATE prekey_bundles SET one_time_prekeys_json = ?1, updated_at = ?2 WHERE user_id = ?3",
                        params![updated_json, now, user_id],
                    ).map_err(|e| e.to_string())?;

                    return Ok(Some((bundle_id, private_key)));
                }
            }
        }
    }
    Ok(None)
}

/// ── Track 5: Searchable Encryption blind index ────────────────────────────
/// The blind index stores only HMAC-SHA256 tokens derived via HKDF from a
/// per-device search root key, so a stolen DB file cannot recover keywords.
/// FTS is metadata-only and never stores decrypted message content.
///
/// Ensure blind-index tables exist (idempotent, for old installs).
fn ensure_search_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS message_search_tokens (
            message_id TEXT NOT NULL,
            token TEXT NOT NULL,
            PRIMARY KEY (message_id, token),
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_message_search_tokens_token ON message_search_tokens(token);
        CREATE INDEX IF NOT EXISTS idx_message_search_tokens_message ON message_search_tokens(message_id);
        CREATE TABLE IF NOT EXISTS search_key_store (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            key BLOB NOT NULL
        );
        CREATE TABLE IF NOT EXISTS message_search_encrypted (
            message_id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL,
            nonce BLOB NOT NULL,
            ciphertext BLOB NOT NULL,
            FOREIGN KEY (message_id) REFERENCES message_envelopes(message_id) ON DELETE CASCADE
        );
        CREATE TRIGGER IF NOT EXISTS message_envelopes_after_delete_token_cleanup
        AFTER DELETE ON message_envelopes
        BEGIN
            DELETE FROM message_search_tokens WHERE message_id = old.message_id;
            DELETE FROM message_search_encrypted WHERE message_id = old.message_id;
        END;",
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Normalize content into searchable terms: lowercased, split on
/// non-alphanumeric, min 3 chars, deduplicated. Porter-style is
/// approximated via lowercasing; FTS still does true stemming.
pub fn extract_search_terms(content: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in content.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        let t = raw.trim();
        if t.len() < 3 {
            continue;
        }
        if seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    }
    out
}

/// Get or create the per-device search root key (32 bytes). Stored
/// plaintext locally (device-bound like Signal's search key); the
/// threat model is offline DB theft without the key.
pub fn get_or_create_search_key() -> Result<[u8; 32], String> {
    let conn = crate::db::get_db().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_search_tables(&conn)?;
    let existing: Option<Vec<u8>> = conn
        .query_row("SELECT key FROM search_key_store WHERE id = 1", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(k) = existing {
        if k.len() == 32 {
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&k);
            return Ok(arr);
        }
    }
    let mut key = [0u8; 32];
    OsRng.fill_bytes(&mut key);
    conn.execute(
        "INSERT OR REPLACE INTO search_key_store (id, key) VALUES (1, ?1)",
        params![key.to_vec()],
    )
    .map_err(|e| e.to_string())?;
    Ok(key)
}

/// Derive a blind-index token for a normalized word using HMAC-SHA256
/// with the per-device search key. Deterministic, no plaintext stored.
pub fn derive_search_token(word: &str, key: &[u8; 32]) -> Result<String, String> {
    let mut mac =
        <HmacSha256 as Mac>::new_from_slice(key).map_err(|e| format!("HMAC init failed: {e}"))?;
    mac.update(word.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

/// HKDF variant: derive per-message / per-conversation token if a
/// conversation key is supplied. Salt is the search root; info binds
/// conversation_id + word so cross-conversation token reuse is avoided
/// when callers want it. If conversation_key_b64 is None, plain HMAC
/// with the root key is used.
pub fn derive_search_token_with_conversation(
    word: &str,
    conversation_key: Option<&[u8; 32]>,
) -> Result<String, String> {
    let root = Zeroizing::new(get_or_create_search_key()?);
    if let Some(ck) = conversation_key {
        let hk = Hkdf::<Sha256>::new(Some(&root[..]), ck);
        let mut token_key = Zeroizing::new([0u8; 32]);
        hk.expand(word.as_bytes(), &mut *token_key)
            .map_err(|e| e.to_string())?;
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&*token_key)
            .map_err(|e| format!("HMAC init failed: {e}"))?;
        mac.update(b"ghost:search-token:v1");
        Ok(hex::encode(mac.finalize().into_bytes()))
    } else {
        derive_search_token(word, &root)
    }
}

/// Index tokens for a message. Called from update_message_search_content
/// after decryption. Returns number of tokens stored.
pub fn index_message_tokens(message_id: &str, decrypted_content: &str) -> Result<usize, String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }
    let mut terms = extract_search_terms(decrypted_content);
    if decrypted_content.contains("http://") || decrypted_content.contains("https://") {
        terms.push("ghost:search:contains-link:v1".to_string());
    }
    let key = get_or_create_search_key()?;
    let mut tokens = Vec::with_capacity(terms.len());
    for w in &terms {
        tokens.push(derive_search_token(w, &key)?);
    }

    let conn = crate::db::get_db().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_search_tables(&conn)?;

    conn.execute(
        "DELETE FROM message_search_tokens WHERE message_id = ?1",
        params![message_id],
    )
    .map_err(|e| e.to_string())?;

    let mut inserted = 0usize;
    for tok in tokens {
        conn.execute(
            "INSERT OR IGNORE INTO message_search_tokens (message_id, token) VALUES (?1, ?2)",
            params![message_id, tok],
        )
        .map_err(|e| e.to_string())?;
        inserted += 1;
    }

    // Also store an encrypted copy of the content for “no plaintext on
    // disk” consumers: unified core_crypto AEAD with the search key, AAD
    // binds message_id. This is not used for search, only for recovering
    // snippets without the FTS plaintext.
    if !decrypted_content.is_empty() {
        // nonce||ciphertext for the existing (nonce, ciphertext) columns.
        let combined =
            core_crypto::aead::encrypt(&key, decrypted_content.as_bytes(), message_id.as_bytes())
                .map_err(|e| e.to_string())?;
        let (nonce, ct) = combined.split_at(24);
        let nonce = nonce.to_vec();
        let ct = ct.to_vec();
        // Need conversation_id for bookkeeping; look it up
        let conv: Option<String> = conn
            .query_row(
                "SELECT conversation_id FROM message_envelopes WHERE message_id = ?1",
                params![message_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let conv_id = conv.unwrap_or_default();
        conn.execute(
            "INSERT OR REPLACE INTO message_search_encrypted (message_id, conversation_id, nonce, ciphertext) VALUES (?1, ?2, ?3, ?4)",
            params![message_id, conv_id, nonce.to_vec(), ct],
        )
        .map_err(|e| e.to_string())?;
    }

    Ok(inserted)
}

/// Retrieve stored tokens for a message (debug / audit).
pub fn get_search_tokens_for_message(message_id: &str) -> Result<Vec<String>, String> {
    let conn = crate::db::get_db().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_search_tables(&conn)?;
    let mut stmt = conn
        .prepare("SELECT token FROM message_search_tokens WHERE message_id = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![message_id], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn clear_message_search_tokens(message_id: &str) -> Result<(), String> {
    let conn = crate::db::get_db().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_search_tables(&conn)?;
    conn.execute(
        "DELETE FROM message_search_tokens WHERE message_id = ?1",
        params![message_id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM message_search_encrypted WHERE message_id = ?1",
        params![message_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Blind-index-only search (no FTS). Used when strict encrypted search
/// is desired. Implements AND semantics: message must contain ALL query
/// tokens.
pub fn search_by_tokens(
    query: &str,
    conversation_id: Option<&str>,
    limit: i64,
) -> Result<Vec<(String, String, String, i64, String)>, String> {
    let terms = extract_search_terms(query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let key = get_or_create_search_key()?;
    let mut tokens = Vec::with_capacity(terms.len());
    for w in &terms {
        tokens.push(derive_search_token(w, &key)?);
    }

    let conn = crate::db::get_db().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_search_tables(&conn)?;

    // Build IN clause dynamically
    let placeholders = tokens.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
    let token_count = tokens.len() as i64;

    let sql = if conversation_id.is_some() {
        format!(
            "SELECT m.message_id, m.conversation_id, m.sender_id, m.timestamp, '' as snippet
             FROM message_search_tokens t
             JOIN message_envelopes m ON m.message_id = t.message_id
             WHERE t.token IN ({placeholders}) AND m.conversation_id = ?
             GROUP BY m.message_id
             HAVING COUNT(DISTINCT t.token) = ?
             ORDER BY m.timestamp DESC
             LIMIT ?"
        )
    } else {
        format!(
            "SELECT m.message_id, m.conversation_id, m.sender_id, m.timestamp, '' as snippet
             FROM message_search_tokens t
             JOIN message_envelopes m ON m.message_id = t.message_id
             WHERE t.token IN ({placeholders})
             GROUP BY m.message_id
             HAVING COUNT(DISTINCT t.token) = ?
             ORDER BY m.timestamp DESC
             LIMIT ?"
        )
    };

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut params_vec: Vec<rusqlite::types::Value> = tokens
        .into_iter()
        .map(rusqlite::types::Value::Text)
        .collect();
    if let Some(cid) = conversation_id {
        params_vec.push(rusqlite::types::Value::Text(cid.to_string()));
    }
    params_vec.push(rusqlite::types::Value::Integer(token_count));
    params_vec.push(rusqlite::types::Value::Integer(limit));
    let param_refs: Vec<&dyn rusqlite::ToSql> = params_vec
        .iter()
        .map(|v| v as &dyn rusqlite::ToSql)
        .collect();

    let rows = stmt
        .query_map(param_refs.as_slice(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// Search message content exclusively through the HMAC blind index.
pub fn search_messages(
    query: &str,
    conversation_id: Option<&str>,
    limit: i64,
) -> Result<Vec<(String, String, String, i64, String)>, String> {
    if query.trim().is_empty() {
        return Err("Query cannot be empty".to_string());
    }
    if limit <= 0 || limit > 100 {
        return Err("Limit must be between 1 and 100".to_string());
    }

    search_by_tokens(query, conversation_id, limit)
}

/// Index decrypted text without persisting it in the plaintext FTS table.
pub fn update_message_search_content(
    message_id: &str,
    decrypted_content: &str,
) -> Result<(), String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_search_tables(&conn)?;
    drop(conn);
    index_message_tokens(message_id, decrypted_content)?;
    Ok(())
}

/// Clear blind tokens for re-index on next decrypt.
pub fn rebuild_message_search_index() -> Result<usize, String> {
    let conn = crate::db::get_db().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    ensure_search_tables(&conn)?;

    conn.execute("DELETE FROM message_search_tokens", [])
        .map_err(|e| e.to_string())?;
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM message_envelopes", [], |row| {
            row.get(0)
        })
        .map_err(|e| e.to_string())?;

    log_audit("search_index_rebuilt", Some(&count.to_string()), "info").ok();
    Ok(count as usize)
}

pub fn publish_prekey_bundle_to_dht(
    bundle_id: &str,
    dht_key: &str,
    expires_at: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let publication_id = uuid::Uuid::new_v4().to_string();

    conn.execute(
        "INSERT INTO prekey_bundle_publications (publication_id, bundle_id, dht_key, published_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![publication_id, bundle_id, dht_key, now, expires_at],
    ).map_err(|e| e.to_string())?;

    log_audit("prekey_bundle_published", Some(dht_key), "info").ok();
    Ok(())
}

pub fn get_prekey_bundle_by_dht_key(dht_key: &str) -> Result<Option<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn.query_row(
        "SELECT bundle_id FROM prekey_bundle_publications WHERE dht_key = ?1 AND expires_at > ?2",
        params![dht_key, chrono::Utc::now().timestamp_millis()],
        |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;

    Ok(result)
}

pub fn get_prekey_bundle_by_owner(bundle_id: &str) -> Result<Option<PrekeyBundleData>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT bundle_id, user_id, identity_key, identity_x25519_key, signed_prekey_id, signed_prekey_public,
                signed_prekey_signature, signed_prekey_created_at, one_time_prekeys_json,
                kyber_public_key, created_at, expires_at
         FROM prekey_bundles WHERE bundle_id = ?1",
            params![bundle_id],
            |row| {
                Ok(PrekeyBundleData {
                    bundle_id: row.get(0)?,
                    user_id: row.get(1)?,
                    identity_key: row.get(2)?,
                    identity_x25519_key: row.get(3)?,
                    signed_prekey_id: row.get(4)?,
                    signed_prekey_public: row.get(5)?,
                    signed_prekey_signature: row.get(6)?,
                    signed_prekey_created_at: row.get(7)?,
                    one_time_prekeys_json: row.get(8)?,
                    kyber_public_key: row.get(9)?,
                    created_at: row.get(10)?,
                    expires_at: row.get(11)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct PrekeyBundleData {
    pub bundle_id: String,
    pub user_id: String,
    pub identity_key: Vec<u8>,
    pub identity_x25519_key: Option<Vec<u8>>,
    pub signed_prekey_id: String,
    pub signed_prekey_public: Vec<u8>,
    pub signed_prekey_signature: Vec<u8>,
    pub signed_prekey_created_at: i64,
    pub one_time_prekeys_json: String,
    pub kyber_public_key: Vec<u8>,
    pub created_at: i64,
    pub expires_at: i64,
}

/// Multi-device sync session keys
pub fn store_sync_session_keys(
    session_id: &str,
    local_id: &str,
    target_device_id: &str,
    encrypt_key_combined: &[u8],
    decrypt_key_combined: &[u8],
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let expires_at = now + 30 * 24 * 3600 * 1000; // 30 days

    conn.execute(
        "INSERT OR REPLACE INTO sync_sessions 
         (session_id, local_id, target_device_id, encrypt_key, decrypt_key, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            session_id,
            local_id,
            target_device_id,
            encrypt_key_combined,
            decrypt_key_combined,
            now,
            expires_at
        ],
    )
    .map_err(|e| e.to_string())?;

    log_audit("sync_session_created", Some(session_id), "info").ok();
    Ok(())
}

/// Get sync session keys
pub fn get_sync_session_keys(
    session_id: &str,
    local_id: &str,
    target_device_id: &str,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    let result = conn
        .query_row(
            "SELECT encrypt_key, decrypt_key FROM sync_sessions
         WHERE session_id = ?1 AND local_id = ?2 AND target_device_id = ?3 AND expires_at > ?4",
            params![session_id, local_id, target_device_id, now],
            |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

/// Get trusted device public key (base64 encoded)
pub fn get_trusted_device_public_key(device_id: &str) -> Result<Option<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT public_key FROM trusted_devices WHERE device_id = ?1 AND is_revoked = 0",
            params![device_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct UpgradeRecord {
    pub old_id: String,
    pub new_id: String,
    pub upgrade_type: String,
    pub reason: String,
    pub timestamp: i64,
    pub upgraded_by: String,
}

/// Session/Group Upgrade Protocol database functions
/// Get session by ID
pub fn get_session_by_id(
    session_id: &str,
    local_id: &str,
) -> Result<Option<(String, String, String, i64, i64, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn
        .query_row(
            "SELECT session_id, sender_id, recipient_id, created_at, expires_at, status 
         FROM session_keys WHERE session_id = ?1 AND (sender_id = ?2 OR recipient_id = ?2)",
            params![session_id, local_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(result)
}

/// Mark session as superseded
pub fn supersede_session(
    old_session_id: &str,
    new_session_id: &str,
    local_id: &str,
    _reason: &str,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "UPDATE session_keys SET status = 'superseded', rotated_at = ?1 
         WHERE session_id = ?2 AND (sender_id = ?3 OR recipient_id = ?3)",
        params![now, old_session_id, local_id],
    )
    .map_err(|e| e.to_string())?;

    // Add superseded_by column if not exists (handled by schema migration)
    migrate_add_column(
        &conn,
        "session_keys",
        "superseded_by",
        "ALTER TABLE session_keys ADD COLUMN superseded_by TEXT DEFAULT ''",
    )?;

    conn.execute(
        "UPDATE session_keys SET superseded_by = ?1 WHERE session_id = ?2",
        params![new_session_id, old_session_id],
    )
    .map_err(|e| e.to_string())?;

    log_audit("session_superseded", Some(old_session_id), "info").ok();
    Ok(())
}

/// Get group by ID
pub fn get_group_by_id(
    group_id: &str,
) -> Result<Option<(String, String, String, i32, i64, i64, String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn.query_row(
        "SELECT group_id, group_name, owner_id, member_count, created_at, updated_at, group_key_id, group_key_rotation
         FROM groups WHERE group_id = ?1 AND is_active = 1",
        params![group_id],
        |row| Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i32>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, i64>(7)?,
        )),
    ).optional().map_err(|e| e.to_string())?;

    Ok(result)
}

/// Mark group as superseded
pub fn supersede_group(
    old_group_id: &str,
    new_group_id: &str,
    local_id: &str,
    _reason: &str,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    // Add superseded_by column if not exists
    migrate_add_column(
        &conn,
        "groups",
        "superseded_by",
        "ALTER TABLE groups ADD COLUMN superseded_by TEXT DEFAULT ''",
    )?;

    conn.execute(
        "UPDATE groups SET is_active = 0, superseded_by = ?1, updated_at = ?2 WHERE group_id = ?3 AND owner_id = ?4",
        params![new_group_id, now, old_group_id, local_id],
    ).map_err(|e| e.to_string())?;

    log_audit("group_superseded", Some(old_group_id), "info").ok();
    Ok(())
}

/// Store upgrade record
pub fn store_upgrade_record(record: &UpgradeRecord) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    // Create upgrade_records table if not exists
    conn.execute(
        "CREATE TABLE IF NOT EXISTS upgrade_records (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            old_id TEXT NOT NULL,
            new_id TEXT NOT NULL,
            upgrade_type TEXT NOT NULL,
            reason TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            upgraded_by TEXT NOT NULL
        )",
        [],
    )
    .map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO upgrade_records (old_id, new_id, upgrade_type, reason, timestamp, upgraded_by)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            &record.old_id,
            &record.new_id,
            &record.upgrade_type,
            &record.reason,
            record.timestamp,
            &record.upgraded_by
        ],
    )
    .map_err(|e| e.to_string())?;

    log_audit("upgrade_recorded", Some(&record.old_id), "info").ok();
    Ok(())
}

/// Get upgrade history for an entity
pub fn get_upgrade_history(entity_id: &str) -> Result<Vec<UpgradeRecord>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare(
            "SELECT old_id, new_id, upgrade_type, reason, timestamp, upgraded_by
         FROM upgrade_records
         WHERE old_id = ?1 OR new_id = ?1
         ORDER BY timestamp ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![entity_id], |row| {
            Ok(UpgradeRecord {
                old_id: row.get(0)?,
                new_id: row.get(1)?,
                upgrade_type: row.get(2)?,
                reason: row.get(3)?,
                timestamp: row.get(4)?,
                upgraded_by: row.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?;

    let mut records = Vec::new();
    for r in rows {
        records.push(r.map_err(|e| e.to_string())?);
    }
    Ok(records)
}

/// Get current active version following upgrade chain
pub fn get_current_version(entity_id: &str, entity_type: &str) -> Result<String, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut current = entity_id.to_string();
    let mut visited = std::collections::HashSet::new();

    loop {
        if !visited.insert(current.clone()) {
            // Cycle detected
            break;
        }

        let table = if entity_type == "session" {
            "session_keys"
        } else {
            "groups"
        };
        let id_col = if entity_type == "session" {
            "session_id"
        } else {
            "group_id"
        };
        let superseded_col = "superseded_by";

        let result: Option<String> = conn
            .query_row(
                &format!(
                    "SELECT {} FROM {} WHERE {} = ?1 AND {} != ''",
                    superseded_col, table, id_col, superseded_col
                ),
                params![&current],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        match result {
            Some(next) if !next.is_empty() => current = next,
            _ => break,
        }
    }

    Ok(current)
}

// ── Surpass pack: polls / stories / edits / deletes / scheduled / saved ──
pub fn edit_message_envelope(
    message_id: &str,
    new_ciphertext: Vec<u8>,
    new_nonce: Vec<u8>,
    editor_id: &str,
    signature: Vec<u8>,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let old: Option<(Vec<u8>, Vec<u8>)> = conn
        .query_row(
            "SELECT encrypted_payload, nonce FROM message_envelopes WHERE message_id = ?1",
            params![message_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let (old_ct, _old_nonce) = old.ok_or("Message not found for edit")?;
    let edit_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("INSERT INTO message_edits (edit_id, message_id, editor_id, old_ciphertext, new_ciphertext, new_nonce, edited_at, signature) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)", params![edit_id, message_id, editor_id, old_ct, new_ciphertext.clone(), new_nonce.clone(), now, signature]).map_err(|e| e.to_string())?;
    conn.execute("UPDATE message_envelopes SET encrypted_payload = ?1, nonce = ?2, updated_at = ?3 WHERE message_id = ?4", params![new_ciphertext, new_nonce, now, message_id]).map_err(|e| e.to_string())?;
    // Stale blind-index entries must not survive an edit; the caller
    // should re-hydrate via update_message_search_content with new plaintext.
    let _ = conn.execute(
        "DELETE FROM message_search_tokens WHERE message_id = ?1",
        params![message_id],
    );
    let _ = conn.execute(
        "DELETE FROM message_search_encrypted WHERE message_id = ?1",
        params![message_id],
    );
    log_audit("message_edited", Some(message_id), "info").ok();
    Ok(())
}
pub fn delete_message_envelope(
    message_id: &str,
    deleter_id: &str,
    signature: Vec<u8>,
    for_everyone: bool,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("INSERT OR REPLACE INTO message_deletes (message_id, deleter_id, deleted_at, signature, delete_for_everyone) VALUES (?1,?2,?3,?4,?5)", params![message_id, deleter_id, now, signature, for_everyone as i32]).map_err(|e| e.to_string())?;
    if for_everyone {
        conn.execute("UPDATE message_envelopes SET delivery_status = 'deleted', encrypted_payload = x'', nonce = x'' WHERE message_id = ?1", params![message_id]).map_err(|e| e.to_string())?;
        // Purge blind-index tokens and encrypted snippet for deleted content
        let _ = conn.execute(
            "DELETE FROM message_search_tokens WHERE message_id = ?1",
            params![message_id],
        );
        let _ = conn.execute(
            "DELETE FROM message_search_encrypted WHERE message_id = ?1",
            params![message_id],
        );
    }
    log_audit("message_deleted", Some(message_id), "warning").ok();
    Ok(())
}
pub fn is_message_deleted(message_id: &str) -> Result<bool, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let c: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM message_deletes WHERE message_id = ?1",
            params![message_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(c > 0)
}
pub fn create_poll(
    poll_id: String,
    conversation_id: String,
    group_id: Option<String>,
    creator_id: String,
    question: String,
    options_json: String,
    allow_multiple: bool,
    is_anonymous: bool,
) -> Result<(), String> {
    if question.trim().is_empty() {
        return Err("Poll question empty".into());
    }
    let opts: Vec<String> = serde_json::from_str(&options_json).map_err(|e| e.to_string())?;
    if opts.len() < 2 || opts.len() > 10 {
        return Err("Poll needs 2-10 options".into());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("INSERT INTO polls (poll_id, conversation_id, group_id, creator_id, question, options_json, allow_multiple, is_anonymous, is_closed, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,0,?9)", params![poll_id, conversation_id, group_id, creator_id, question, options_json, allow_multiple as i32, is_anonymous as i32, now]).map_err(|e| e.to_string())?;
    log_audit("poll_created", Some(&poll_id), "info").ok();
    Ok(())
}
pub fn vote_poll(
    poll_id: &str,
    voter_id: &str,
    option_index: i64,
    signature: Vec<u8>,
) -> Result<String, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let row: Option<(String, i32, i32)> = conn
        .query_row(
            "SELECT options_json, allow_multiple, is_closed FROM polls WHERE poll_id = ?1",
            params![poll_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let (opts_json, allow_multiple, is_closed) = row.ok_or("Poll not found")?;
    if is_closed != 0 {
        return Err("Poll closed".into());
    }
    let opts: Vec<String> = serde_json::from_str(&opts_json).map_err(|e| e.to_string())?;
    if option_index < 0 || option_index as usize >= opts.len() {
        return Err("Option out of range".into());
    }
    if allow_multiple == 0 {
        let existing: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM poll_votes WHERE poll_id = ?1 AND voter_id = ?2",
                params![poll_id, voter_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if existing > 0 {
            conn.execute(
                "DELETE FROM poll_votes WHERE poll_id = ?1 AND voter_id = ?2",
                params![poll_id, voter_id],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    let vote_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("INSERT INTO poll_votes (vote_id, poll_id, voter_id, option_index, voted_at, signature) VALUES (?1,?2,?3,?4,?5,?6)", params![vote_id, poll_id, voter_id, option_index, now, signature]).map_err(|e| e.to_string())?;
    Ok(vote_id)
}
pub fn get_polls_for_conversation(
    conversation_id: &str,
) -> Result<Vec<(String, String, String, String, i32, i32, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT poll_id, creator_id, question, options_json, allow_multiple, is_closed, created_at FROM polls WHERE conversation_id = ?1 ORDER BY created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![conversation_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn get_poll_votes(poll_id: &str) -> Result<Vec<(String, String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT vote_id, voter_id, option_index FROM poll_votes WHERE poll_id = ?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![poll_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn close_poll(poll_id: &str, closer_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let creator: Option<String> = conn
        .query_row(
            "SELECT creator_id FROM polls WHERE poll_id = ?1",
            params![poll_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if creator.as_deref() != Some(closer_id) {
        return Err("Only creator can close poll".into());
    }
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "UPDATE polls SET is_closed = 1, closed_at = ?1 WHERE poll_id = ?2",
        params![now, poll_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn create_story(
    story_id: String,
    creator_id: String,
    media_type: String,
    encrypted_payload: Vec<u8>,
    nonce: Vec<u8>,
    caption: Option<String>,
) -> Result<(), String> {
    create_story_with_privacy(
        story_id,
        creator_id,
        media_type,
        encrypted_payload,
        nonce,
        caption,
        "contacts".to_string(),
    )
}
pub fn create_story_with_privacy(
    story_id: String,
    creator_id: String,
    media_type: String,
    encrypted_payload: Vec<u8>,
    nonce: Vec<u8>,
    caption: Option<String>,
    privacy: String,
) -> Result<(), String> {
    if media_type.trim().is_empty() {
        return Err("media_type empty".into());
    }
    let allowed_media = ["text", "image", "video"];
    if !allowed_media.contains(&media_type.as_str()) {
        return Err(format!("unsupported media_type: {}", media_type));
    }
    if encrypted_payload.is_empty() {
        return Err("encrypted_payload empty".into());
    }
    if nonce.len() != 24 {
        return Err("nonce must be 24 bytes".into());
    }
    let privacy_norm = match privacy.as_str() {
        "contacts" | "close_friends" | "custom" | "public" => privacy,
        _ => "contacts".to_string(),
    };
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let expires = now + 24 * 3600 * 1000;
    // Ensure privacy column exists for old DBs
    migrate_add_column(
        &conn,
        "stories",
        "privacy",
        r#"ALTER TABLE stories ADD COLUMN privacy TEXT NOT NULL DEFAULT "contacts"  "#,
    )?;
    conn.execute("INSERT INTO stories (story_id, creator_id, media_type, encrypted_payload, nonce, caption, created_at, expires_at, viewers_json, privacy) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'[]',?9)", params![story_id, creator_id, media_type, encrypted_payload, nonce, caption, now, expires, privacy_norm]).map_err(|e| e.to_string())?;
    log_audit("story_created", Some(&story_id), "info").ok();
    Ok(())
}
pub fn get_active_stories(
    user_id: &str,
) -> Result<Vec<(String, String, String, Option<String>, i64, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("DELETE FROM stories WHERE expires_at <= ?1", params![now])
        .map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT story_id, creator_id, media_type, caption, created_at, expires_at FROM stories WHERE creator_id = ?1 AND expires_at > ?2 ORDER BY created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![user_id, now], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn get_all_active_stories() -> Result<
    Vec<(
        String,
        String,
        String,
        Option<String>,
        i64,
        i64,
        String,
        String,
    )>,
    String,
> {
    let viewer_id = load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("DELETE FROM stories WHERE expires_at <= ?1", params![now])
        .map_err(|e| e.to_string())?;
    migrate_add_column(
        &conn,
        "stories",
        "privacy",
        r#"ALTER TABLE stories ADD COLUMN privacy TEXT NOT NULL DEFAULT "contacts"  "#,
    )?;
    let mut stmt = conn.prepare("SELECT story_id, creator_id, media_type, caption, created_at, expires_at, COALESCE(privacy,'contacts'), COALESCE(viewers_json,'[]') FROM stories WHERE expires_at > ?1 AND (creator_id = ?2 OR privacy = 'public' OR (privacy = 'contacts' AND EXISTS (SELECT 1 FROM contacts WHERE contacts.peer_id = stories.creator_id))) ORDER BY created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![now, viewer_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn get_story_by_id(
    story_id: &str,
) -> Result<
    Option<(
        String,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<String>,
        i64,
        i64,
        String,
        String,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    migrate_add_column(
        &conn,
        "stories",
        "privacy",
        r#"ALTER TABLE stories ADD COLUMN privacy TEXT NOT NULL DEFAULT "contacts"  "#,
    )?;
    let row = conn.query_row("SELECT story_id, creator_id, encrypted_payload, nonce, caption, created_at, expires_at, COALESCE(privacy,'contacts'), COALESCE(viewers_json,'[]') FROM stories WHERE story_id=?1", params![story_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))).optional().map_err(|e| e.to_string())?;
    Ok(row)
}
pub fn delete_story(story_id: &str, requester_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let creator: Option<String> = conn
        .query_row(
            "SELECT creator_id FROM stories WHERE story_id=?1",
            params![story_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    match creator {
        Some(c) if c == requester_id => {
            conn.execute("DELETE FROM stories WHERE story_id=?1", params![story_id])
                .map_err(|e| e.to_string())?;
            conn.execute(
                "DELETE FROM story_viewers WHERE story_id=?1",
                params![story_id],
            )
            .map_err(|e| e.to_string())?;
            conn.execute(
                "DELETE FROM story_replies WHERE story_id=?1",
                params![story_id],
            )
            .map_err(|e| e.to_string())?;
            log_audit("story_deleted", Some(story_id), "info").ok();
            Ok(())
        }
        Some(_) => Err("Only creator can delete story".into()),
        None => Err("Story not found".into()),
    }
}
pub fn mark_story_viewed(story_id: &str, viewer_id: &str) -> Result<(), String> {
    if story_id.trim().is_empty() || viewer_id.trim().is_empty() {
        return Err("story_id/viewer_id empty".into());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    // Validate story exists and not expired
    let exists: Option<(String, i64)> = conn
        .query_row(
            "SELECT creator_id, expires_at FROM stories WHERE story_id=?1",
            params![story_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let (creator_id, expires_at) = exists.ok_or("Story not found")?;
    if expires_at <= now {
        return Err("Story expired".into());
    }
    if creator_id == viewer_id {
        return Ok(());
    } // creator viewing own story not counted
    conn.execute(
        "INSERT OR IGNORE INTO story_viewers (story_id, viewer_id, viewed_at) VALUES (?1,?2,?3)",
        params![story_id, viewer_id, now],
    )
    .map_err(|e| e.to_string())?;
    // Keep viewers_json in sync for backward compat (array of {viewer_id, viewed_at})
    let viewers: Vec<(String, i64)> = {
        let mut stmt = conn.prepare("SELECT viewer_id, viewed_at FROM story_viewers WHERE story_id=?1 ORDER BY viewed_at ASC").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![story_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    let json_arr: Vec<serde_json::Value> = viewers
        .iter()
        .map(|(vid, ts)| serde_json::json!({"viewer_id": vid, "viewed_at": ts}))
        .collect();
    let json_str = serde_json::to_string(&json_arr).unwrap_or("[]".into());
    conn.execute(
        "UPDATE stories SET viewers_json=?1 WHERE story_id=?2",
        params![json_str, story_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn get_story_viewers(story_id: &str) -> Result<Vec<(String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT viewer_id, viewed_at FROM story_viewers WHERE story_id=?1 ORDER BY viewed_at ASC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![story_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn mute_story_creator(user_id: &str, creator_id: &str) -> Result<(), String> {
    if user_id.trim().is_empty() || creator_id.trim().is_empty() {
        return Err("user_id/creator_id empty".into());
    }
    if user_id == creator_id {
        return Err("Cannot mute self".into());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute("INSERT OR REPLACE INTO muted_stories (user_id, muted_creator_id, muted_at) VALUES (?1,?2,?3)", params![user_id, creator_id, now]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn unmute_story_creator(user_id: &str, creator_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM muted_stories WHERE user_id=?1 AND muted_creator_id=?2",
        params![user_id, creator_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn get_muted_story_creators(user_id: &str) -> Result<Vec<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT muted_creator_id FROM muted_stories WHERE user_id=?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![user_id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}
pub fn is_story_muted(user_id: &str, creator_id: &str) -> Result<bool, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let c: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM muted_stories WHERE user_id=?1 AND muted_creator_id=?2",
            params![user_id, creator_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(c > 0)
}
pub fn create_story_reply(
    reply_id: String,
    story_id: String,
    replier_id: String,
    message: String,
) -> Result<(), String> {
    if message.trim().is_empty() {
        return Err("Reply message empty".into());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    // Validate story exists
    let exists: Option<String> = conn
        .query_row(
            "SELECT story_id FROM stories WHERE story_id=?1 AND expires_at > ?2",
            params![story_id, now],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if exists.is_none() {
        return Err("Story not found or expired".into());
    }
    conn.execute("INSERT INTO story_replies (reply_id, story_id, replier_id, message, created_at) VALUES (?1,?2,?3,?4,?5)", params![reply_id, story_id, replier_id, message, now]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn get_story_replies(story_id: &str) -> Result<Vec<(String, String, String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT reply_id, replier_id, message, created_at FROM story_replies WHERE story_id=?1 ORDER BY created_at ASC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![story_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn schedule_message(
    scheduled_id: String,
    conversation_id: String,
    sender_id: String,
    plaintext: Vec<u8>,
    scheduled_at: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    if scheduled_at <= now {
        return Err("Scheduled time must be in future".into());
    }
    conn.execute("INSERT INTO scheduled_messages (scheduled_id, conversation_id, sender_id, plaintext, scheduled_at, status, created_at) VALUES (?1,?2,?3,?4,?5,'pending',?6)", params![scheduled_id, conversation_id, sender_id, plaintext, scheduled_at, now]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn get_due_scheduled_messages() -> Result<Vec<(String, String, String, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let mut stmt = conn.prepare("SELECT scheduled_id, conversation_id, sender_id, plaintext FROM scheduled_messages WHERE status = 'pending' AND scheduled_at <= ?1").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![now], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn mark_scheduled_sent(scheduled_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE scheduled_messages SET status='sent' WHERE scheduled_id=?1",
        params![scheduled_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
/// P0 helper: fetch `scheduled_at` for AAD reconstruction of sealed rows.
pub fn get_scheduled_at(scheduled_id: &str) -> Result<i64, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT scheduled_at FROM scheduled_messages WHERE scheduled_id=?1",
        params![scheduled_id],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}
pub fn set_contact_verified(peer_id: &str, verified: bool) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    // Ensure column exists (migration idempotency for old installs)
    migrate_add_column(
        &conn,
        "contacts",
        "verified",
        "ALTER TABLE contacts ADD COLUMN verified INTEGER NOT NULL DEFAULT 0",
    )?;
    conn.execute(
        "UPDATE contacts SET verified=?1 WHERE peer_id=?2",
        params![verified as i32, peer_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn is_contact_verified(peer_id: &str) -> Result<bool, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    migrate_add_column(
        &conn,
        "contacts",
        "verified",
        "ALTER TABLE contacts ADD COLUMN verified INTEGER NOT NULL DEFAULT 0",
    )?;
    let v: Option<i64> = conn
        .query_row(
            "SELECT verified FROM contacts WHERE peer_id=?1",
            params![peer_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(v.unwrap_or(0) != 0)
}

// ── Track 3: Channels / Broadcast ──────────────────────────────────────────
pub fn create_channel(
    channel_id: &str,
    name: &str,
    description: Option<&str>,
    owner_id: &str,
    is_public: bool,
    is_broadcast: bool,
    invite_link: &str,
    channel_key_id: &str,
    now: i64,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Channel name cannot be empty".to_string());
    }
    if name.len() > 128 {
        return Err("Channel name too long".to_string());
    }
    if channel_id.trim().is_empty() {
        return Err("Channel ID empty".to_string());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO channels (channel_id, name, description, owner_id, is_public, is_broadcast, invite_link, subscriber_count, created_at, updated_at, is_active, channel_key_id, channel_key_rotation) VALUES (?1,?2,?3,?4,?5,?6,?7,1,?8,?8,1,?9,?10)",
        params![channel_id, name, description, owner_id, is_public as i32, is_broadcast as i32, invite_link, now, channel_key_id, now + 30*24*3600*1000],
    ).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO channel_members (member_id, channel_id, user_id, display_name, role, joined_at, last_seen) VALUES (?1,?2,?3,?4,'owner',?5,?5)",
        params![uuid::Uuid::new_v4().to_string(), channel_id, owner_id, owner_id, now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn save_channel_key(
    channel_key_id: &str,
    channel_id: &str,
    key_material: &[u8],
    version: i64,
    creator_id: &str,
    now: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO channel_keys (channel_key_id, channel_id, key_material, version, created_at, expires_at, creator_id) VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(channel_key_id) DO UPDATE SET key_material=excluded.key_material, version=excluded.version",
        params![channel_key_id, channel_id, key_material, version, now, now + 30*24*3600*1000, creator_id],
    ).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn add_channel_member(
    channel_id: &str,
    user_id: &str,
    display_name: &str,
    role: &str,
    now: i64,
) -> Result<(), String> {
    let role = match role {
        "owner" | "admin" | "subscriber" => role,
        _ => "subscriber",
    };
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    // verify channel exists and active
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM channels WHERE channel_id=?1 AND is_active=1",
            params![channel_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if exists == 0 {
        return Err("Channel not found or inactive".to_string());
    }
    conn.execute(
        "INSERT INTO channel_members (member_id, channel_id, user_id, display_name, role, joined_at, last_seen) VALUES (?1,?2,?3,?4,?5,?6,?6) ON CONFLICT(channel_id, user_id) DO UPDATE SET is_active=1, display_name=excluded.display_name, last_seen=excluded.last_seen, role=excluded.role",
        params![uuid::Uuid::new_v4().to_string(), channel_id, user_id, display_name, role, now],
    ).map_err(|e| e.to_string())?;
    conn.execute("UPDATE channels SET subscriber_count=(SELECT COUNT(*) FROM channel_members WHERE channel_id=?1 AND is_active=1), updated_at=?2 WHERE channel_id=?1", params![channel_id, now]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn remove_channel_member(channel_id: &str, user_id: &str, now: i64) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE channel_members SET is_active=0, last_seen=?1 WHERE channel_id=?2 AND user_id=?3",
        params![now, channel_id, user_id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute("UPDATE channels SET subscriber_count=(SELECT COUNT(*) FROM channel_members WHERE channel_id=?1 AND is_active=1), updated_at=?2 WHERE channel_id=?1", params![channel_id, now]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn set_channel_member_role(channel_id: &str, user_id: &str, role: &str) -> Result<(), String> {
    if !["owner", "admin", "subscriber"].contains(&role) {
        return Err("Invalid role".to_string());
    }
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let changed = conn
        .execute(
            "UPDATE channel_members SET role=?1 WHERE channel_id=?2 AND user_id=?3 AND is_active=1",
            params![role, channel_id, user_id],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Member not found".to_string());
    }
    Ok(())
}
pub fn get_channel_role(channel_id: &str, user_id: &str) -> Result<Option<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let role: Option<String> = conn
        .query_row(
            "SELECT role FROM channel_members WHERE channel_id=?1 AND user_id=?2 AND is_active=1",
            params![channel_id, user_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(role)
}
pub fn is_channel_admin(channel_id: &str, user_id: &str) -> Result<bool, String> {
    match get_channel_role(channel_id, user_id)? {
        Some(r) => Ok(r == "owner" || r == "admin"),
        None => Ok(false),
    }
}
pub fn load_channels_for_user(
    user_id: &str,
) -> Result<Vec<(String, String, String, String, i32, i32, String, i64, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT c.channel_id, c.name, c.description, c.owner_id, c.is_public, c.is_broadcast, c.invite_link, c.subscriber_count, c.created_at FROM channels c JOIN channel_members m ON c.channel_id=m.channel_id WHERE m.user_id=?1 AND m.is_active=1 AND c.is_active=1 ORDER BY c.created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![user_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn load_public_channels(
    limit: i64,
) -> Result<Vec<(String, String, String, String, i32, String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT channel_id, name, description, owner_id, subscriber_count, invite_link, created_at FROM channels WHERE is_public=1 AND is_active=1 ORDER BY subscriber_count DESC LIMIT ?1").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn load_channel_by_id(
    channel_id: &str,
) -> Result<Option<(String, String, String, String, i32, i32, String, i32, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let row = conn.query_row("SELECT channel_id, name, description, owner_id, is_public, is_broadcast, invite_link, subscriber_count, created_at FROM channels WHERE channel_id=?1 AND is_active=1", params![channel_id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default(), r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))).optional().map_err(|e| e.to_string())?;
    Ok(row)
}
pub fn load_channel_members(channel_id: &str) -> Result<Vec<(String, String, String)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT user_id, display_name, role FROM channel_members WHERE channel_id=?1 AND is_active=1 ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END, joined_at ASC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![channel_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn store_channel_message(
    message_id: &str,
    channel_id: &str,
    sender_id: &str,
    timestamp: i64,
    sequence_number: i64,
    channel_key_id: &str,
    encrypted_payload: &[u8],
    nonce: &[u8],
    signature: &[u8],
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute("INSERT INTO channel_messages (message_id, channel_id, sender_id, content, timestamp, sequence_number, channel_key_id, encrypted_payload, nonce, signature) VALUES (?1,?2,?3,'',?4,?5,?6,?7,?8,?9)", params![message_id, channel_id, sender_id, timestamp, sequence_number, channel_key_id, encrypted_payload, nonce, signature]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn get_channel_messages(
    channel_id: &str,
    limit: i64,
) -> Result<Vec<(String, String, Vec<u8>, Vec<u8>, i64, i64, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT message_id, sender_id, encrypted_payload, nonce, timestamp, sequence_number, signature FROM channel_messages WHERE channel_id=?1 ORDER BY timestamp DESC LIMIT ?2").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![channel_id, limit], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
pub fn next_channel_sequence(channel_id: &str) -> Result<i64, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let next: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(sequence_number), -1)+1 FROM channel_messages WHERE channel_id=?1",
            params![channel_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(next)
}
pub fn delete_channel(channel_id: &str, requester_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let owner: Option<String> = conn
        .query_row(
            "SELECT owner_id FROM channels WHERE channel_id=?1",
            params![channel_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if owner.as_deref() != Some(requester_id) {
        return Err("Only owner can delete channel".to_string());
    }
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "UPDATE channels SET is_active=0, updated_at=?1 WHERE channel_id=?2",
        params![now, channel_id],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE channel_members SET is_active=0 WHERE channel_id=?1",
        params![channel_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn load_channel_key(channel_id: &str) -> Result<Option<(String, Vec<u8>, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let row = conn.query_row("SELECT channel_key_id, key_material, version FROM channel_keys WHERE channel_id=?1 ORDER BY version DESC LIMIT 1", params![channel_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(|e| e.to_string())?;
    Ok(row)
}
// Broadcast lists helpers
pub fn create_broadcast_list(
    broadcast_id: &str,
    name: &str,
    owner_id: &str,
    now: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute("INSERT INTO broadcast_lists (broadcast_id, name, owner_id, created_at, updated_at) VALUES (?1,?2,?3,?4,?4)", params![broadcast_id, name, owner_id, now]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn add_broadcast_recipient(broadcast_id: &str, user_id: &str, now: i64) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute("INSERT OR IGNORE INTO broadcast_recipients (broadcast_id, user_id, added_at) VALUES (?1,?2,?3)", params![broadcast_id, user_id, now]).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn get_broadcast_recipients(broadcast_id: &str) -> Result<Vec<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT user_id FROM broadcast_recipients WHERE broadcast_id=?1")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![broadcast_id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

// ── Track 4: Sesame device sync chains & device messages ───────────────────
pub fn store_device_sync_chain(
    chain_id: &str,
    device_id: &str,
    chain_key: &[u8],
    chain_index: i64,
    root_key: &[u8],
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO device_sync_chains (chain_id, device_id, chain_key, chain_index, root_key, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?6)
         ON CONFLICT(device_id) DO UPDATE SET chain_key=excluded.chain_key, chain_index=excluded.chain_index, root_key=excluded.root_key, updated_at=excluded.updated_at",
        params![chain_id, device_id, chain_key, chain_index, root_key, now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_device_sync_chain(
    device_id: &str,
) -> Result<Option<(String, Vec<u8>, i64, Vec<u8>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT chain_id, chain_key, chain_index, root_key FROM device_sync_chains WHERE device_id=?1",
        params![device_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).optional().map_err(|e| e.to_string())
}

pub fn advance_device_chain(device_id: &str) -> Result<Vec<u8>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let mut conn = conn.lock().map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let (chain_id, chain_key, idx, root_key): (String, Vec<u8>, i64, Vec<u8>) = tx
        .query_row(
            "SELECT chain_id, chain_key, chain_index, root_key
             FROM device_sync_chains WHERE device_id=?1",
            params![device_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "chain not found".to_string())?;
    let chain_key = Zeroizing::new(chain_key);
    let root_key = Zeroizing::new(root_key);
    let chain_key = Zeroizing::new(
        <[u8; 32]>::try_from(chain_key.as_slice())
            .map_err(|_| "invalid sync chain key length".to_string())?,
    );
    if root_key.len() != 32 {
        return Err("invalid sync chain root key length".to_string());
    }
    if idx < 0 {
        return Err("invalid sync chain index".to_string());
    }
    let next_index = idx
        .checked_add(1)
        .ok_or_else(|| "sync chain index overflow".to_string())?;
    let mut okm = Zeroizing::new([0u8; 64]);
    {
        use hkdf::Hkdf;
        use sha2::Sha256;
        Hkdf::<Sha256>::new(None, &chain_key[..])
            .expand(b"ghost:sesame:ratchet:v1", &mut *okm)
            .map_err(|e| e.to_string())?;
    }
    let mut next_chain = Zeroizing::new([0u8; 32]);
    let msg_key = Zeroizing::new([0u8; 32]);
    next_chain.copy_from_slice(&okm[..32]);
    let mut msg_key = msg_key;
    msg_key.copy_from_slice(&okm[32..]);
    let now = chrono::Utc::now().timestamp_millis();
    let updated = tx
        .execute(
            "UPDATE device_sync_chains
             SET chain_key=?1, chain_index=?2, updated_at=?3
             WHERE device_id=?4 AND chain_id=?5 AND chain_index=?6",
            params![&next_chain[..], next_index, now, device_id, chain_id, idx],
        )
        .map_err(|e| e.to_string())?;
    if updated != 1 {
        return Err("sync chain changed during advancement".to_string());
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(msg_key.to_vec())
}

pub fn store_device_message(
    envelope_id: &str,
    device_id: &str,
    message_id: &str,
    conversation_id: &str,
    sender_id: &str,
    sequence_number: i64,
    encrypted_payload: &[u8],
    nonce: &[u8],
    signature: &[u8],
    session_key_id: &str,
    timestamp: i64,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let merkle_hash =
        crate::sync::hash_envelope(message_id, encrypted_payload, nonce, sequence_number as u64);
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT OR REPLACE INTO device_messages (envelope_id, device_id, message_id, conversation_id, sender_id, sequence_number, encrypted_payload, nonce, signature, session_key_id, timestamp, merkle_hash, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
        params![envelope_id, device_id, message_id, conversation_id, sender_id, sequence_number, encrypted_payload, nonce, signature, session_key_id, timestamp, merkle_hash, now],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_device_messages_for_sync(
    device_id: &str,
    after_sequence: i64,
    limit: i64,
) -> Result<
    Vec<(
        String,
        String,
        String,
        i64,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        String,
        i64,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare(
        "SELECT envelope_id, message_id, conversation_id, sequence_number, encrypted_payload, nonce, signature, session_key_id, timestamp
         FROM device_messages WHERE device_id=?1 AND sequence_number > ?2 ORDER BY sequence_number ASC LIMIT ?3"
    ).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![device_id, after_sequence, limit], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

pub fn compute_device_merkle_root(device_id: &str) -> Result<Vec<u8>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT merkle_hash FROM device_messages WHERE device_id=?1 ORDER BY sequence_number ASC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![device_id], |r| r.get::<_, Vec<u8>>(0))
        .map_err(|e| e.to_string())?;
    let mut hashes: Vec<Vec<u8>> = Vec::new();
    for r in rows {
        hashes.push(r.map_err(|e| e.to_string())?);
    }
    if hashes.is_empty() {
        // fallback to message_envelopes hashes for this device as sender
        let mut stmt2 = conn.prepare("SELECT message_id, encrypted_payload, nonce, sequence_number FROM message_envelopes WHERE sender_id=?1 ORDER BY sequence_number ASC").map_err(|e| e.to_string())?;
        let rows2 = stmt2
            .query_map(params![device_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut hashes2: Vec<Vec<u8>> = Vec::new();
        for r in rows2 {
            let (mid, ct, nonce, seq) = r.map_err(|e| e.to_string())?;
            let seq = u64::try_from(seq)
                .map_err(|_| "negative message sequence in device Merkle tree".to_string())?;
            hashes2.push(crate::sync::hash_envelope(&mid, &ct, &nonce, seq));
        }
        hashes2.sort();
        return Ok(crate::sync::compute_merkle_root(&hashes2));
    }
    hashes.sort();
    Ok(crate::sync::compute_merkle_root(&hashes))
}

pub fn list_device_sync_chains() -> Result<Vec<(String, String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT chain_id, device_id, chain_index FROM device_sync_chains")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

// ============================================================
// Saved Messages / Bookmarks
// ============================================================

pub fn save_message_bookmark(
    message_id: &str,
    user_id: &str,
    folder_id: Option<&str>,
    tags: Option<&str>,
    notes: Option<&str>,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let saved_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT OR REPLACE INTO saved_messages (saved_id, message_id, user_id, saved_at, folder_id, tags_json, notes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![saved_id, message_id, user_id, now, folder_id, tags, notes],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn unsave_message_bookmark(message_id: &str, user_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM saved_messages WHERE message_id = ?1 AND user_id = ?2",
        params![message_id, user_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn is_message_saved(message_id: &str, user_id: &str) -> Result<bool, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM saved_messages WHERE message_id = ?1 AND user_id = ?2",
            params![message_id, user_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count > 0)
}

pub fn get_saved_messages(
    user_id: &str,
    folder_id: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<
    Vec<(
        String,
        String,
        i64,
        Option<String>,
        Option<String>,
        Option<String>,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let query = if let Some(_folder) = folder_id {
        "SELECT saved_id, message_id, saved_at, folder_id, tags_json, notes FROM saved_messages WHERE user_id = ?1 AND folder_id = ?2 ORDER BY saved_at DESC LIMIT ?3 OFFSET ?4"
    } else {
        "SELECT saved_id, message_id, saved_at, folder_id, tags_json, notes FROM saved_messages WHERE user_id = ?1 ORDER BY saved_at DESC LIMIT ?2 OFFSET ?3"
    };

    let mut stmt = conn.prepare(query).map_err(|e| e.to_string())?;

    let map_row = |r: &rusqlite::Row| -> Result<
        (
            String,
            String,
            i64,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
        rusqlite::Error,
    > {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    };

    let rows = if let Some(folder) = folder_id {
        stmt.query_map(params![user_id, folder, limit, offset], map_row)
    } else {
        stmt.query_map(params![user_id, limit, offset], map_row)
    }
    .map_err(|e| e.to_string())?;

    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn create_saved_message_folder(
    user_id: &str,
    name: &str,
    icon: Option<&str>,
    color: Option<&str>,
    is_default: bool,
) -> Result<String, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let folder_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO saved_message_folders (folder_id, user_id, name, icon, color, is_default, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![folder_id, user_id, name, icon, color, is_default as i64, now, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(folder_id)
}

pub fn get_saved_message_folders(
    user_id: &str,
) -> Result<
    Vec<(
        String,
        String,
        Option<String>,
        Option<String>,
        i64,
        i64,
        i64,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT folder_id, name, icon, color, is_default, created_at, updated_at FROM saved_message_folders WHERE user_id = ?1 ORDER BY is_default DESC, created_at ASC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![user_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn update_saved_message_folder(
    folder_id: &str,
    user_id: &str,
    name: Option<&str>,
    icon: Option<&str>,
    color: Option<&str>,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    let mut updates = Vec::new();
    let mut params_vec = Vec::new();

    if let Some(name) = name {
        updates.push("name = ?");
        params_vec.push(name.to_string());
    }
    if let Some(icon) = icon {
        updates.push("icon = ?");
        params_vec.push(icon.to_string());
    }
    if let Some(color) = color {
        updates.push("color = ?");
        params_vec.push(color.to_string());
    }
    if updates.is_empty() {
        return Ok(());
    }
    updates.push("updated_at = ?");
    params_vec.push(now.to_string());
    params_vec.push(folder_id.to_string());
    params_vec.push(user_id.to_string());

    let query = format!(
        "UPDATE saved_message_folders SET {} WHERE folder_id = ? AND user_id = ?",
        updates.join(", ")
    );
    let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
    stmt.execute(rusqlite::params_from_iter(params_vec.iter()))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_saved_message_folder(folder_id: &str, user_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    // Move messages in this folder to no folder
    conn.execute(
        "UPDATE saved_messages SET folder_id = NULL WHERE folder_id = ?1",
        params![folder_id],
    )
    .map_err(|e| e.to_string())?;

    conn.execute(
        "DELETE FROM saved_message_folders WHERE folder_id = ?1 AND user_id = ?2",
        params![folder_id, user_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Pinned Messages
// ============================================================

pub fn pin_message(
    conversation_id: &str,
    message_id: &str,
    pinned_by: &str,
    expires_at: Option<i64>,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let pinned_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT OR REPLACE INTO pinned_messages (pinned_id, conversation_id, message_id, pinned_by, pinned_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![pinned_id, conversation_id, message_id, pinned_by, now, expires_at],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn unpin_message(conversation_id: &str, message_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM pinned_messages WHERE conversation_id = ?1 AND message_id = ?2",
        params![conversation_id, message_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_pinned_messages(
    conversation_id: &str,
) -> Result<Vec<(String, String, String, i64, Option<i64>)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT pinned_id, message_id, pinned_by, pinned_at, expires_at FROM pinned_messages WHERE conversation_id = ?1 AND (expires_at IS NULL OR expires_at > ?2) ORDER BY pinned_at DESC")
        .map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    let rows = stmt
        .query_map(params![conversation_id, now], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

// ============================================================
// Message Threads
// ============================================================

pub fn create_message_thread(
    root_message_id: &str,
    conversation_id: &str,
    title: Option<&str>,
) -> Result<String, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let thread_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO message_threads (thread_id, root_message_id, conversation_id, title, participant_count, last_activity_at, is_archived, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, 1, ?5, 0, ?5, ?5)",
        params![thread_id, root_message_id, conversation_id, title, now],
    )
    .map_err(|e| e.to_string())?;

    // Add root message to thread
    conn.execute(
        "INSERT INTO thread_messages (message_id, thread_id, sequence_number) VALUES (?1, ?2, 0)",
        params![root_message_id, thread_id],
    )
    .map_err(|e| e.to_string())?;

    Ok(thread_id)
}

pub fn add_message_to_thread(
    thread_id: &str,
    message_id: &str,
    user_id: &str,
) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    // Get next sequence number
    let seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(sequence_number), -1) + 1 FROM thread_messages WHERE thread_id = ?1",
            params![thread_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO thread_messages (message_id, thread_id, sequence_number) VALUES (?1, ?2, ?3)",
        params![message_id, thread_id, seq],
    )
    .map_err(|e| e.to_string())?;

    // Update thread activity
    conn.execute(
        "UPDATE message_threads SET last_activity_at = ?1, updated_at = ?1, participant_count = (SELECT COUNT(DISTINCT user_id) FROM thread_participants WHERE thread_id = ?2) WHERE thread_id = ?2",
        params![now, thread_id],
    )
    .map_err(|e| e.to_string())?;

    // Add participant if not exists
    conn.execute(
        "INSERT OR IGNORE INTO thread_participants (thread_id, user_id, joined_at) VALUES (?1, ?2, ?3)",
        params![thread_id, user_id, now],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

pub fn get_thread_messages(
    thread_id: &str,
    limit: i64,
    offset: i64,
) -> Result<Vec<(String, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT message_id, sequence_number FROM thread_messages WHERE thread_id = ?1 ORDER BY sequence_number ASC LIMIT ?2 OFFSET ?3")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![thread_id, limit, offset], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn get_threads_for_conversation(
    conversation_id: &str,
    limit: i64,
    offset: i64,
) -> Result<Vec<(String, String, Option<String>, i64, i64, i64, i64, i64)>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT thread_id, root_message_id, title, participant_count, last_activity_at, is_archived, created_at, updated_at FROM message_threads WHERE conversation_id = ?1 AND is_archived = 0 ORDER BY last_activity_at DESC LIMIT ?2 OFFSET ?3")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![conversation_id, limit, offset], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn get_thread_for_message(message_id: &str) -> Result<Option<String>, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let thread_id: Option<String> = conn
        .query_row(
            "SELECT thread_id FROM thread_messages WHERE message_id = ?1",
            params![message_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(thread_id)
}

pub fn archive_thread(thread_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "UPDATE message_threads SET is_archived = 1, updated_at = ?1 WHERE thread_id = ?2",
        params![now, thread_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Search Filters
// ============================================================

pub fn create_search_filter(
    user_id: &str,
    name: &str,
    query: Option<&str>,
    conversation_id: Option<&str>,
    sender_id: Option<&str>,
    media_types: Option<&str>,
    date_from: Option<i64>,
    date_to: Option<i64>,
    has_media: Option<bool>,
    has_links: Option<bool>,
    has_polls: Option<bool>,
    is_pinned: Option<bool>,
    is_saved: Option<bool>,
) -> Result<String, String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let filter_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT INTO search_filters (filter_id, user_id, name, query, conversation_id, sender_id, media_types_json, date_from, date_to, has_media, has_links, has_polls, is_pinned, is_saved, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![filter_id, user_id, name, query, conversation_id, sender_id, media_types, date_from, date_to, has_media, has_links, has_polls, is_pinned, is_saved, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(filter_id)
}

pub fn get_search_filters(
    user_id: &str,
) -> Result<
    Vec<(
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        i64,
    )>,
    String,
> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT filter_id, name, query, conversation_id, sender_id, media_types_json, date_from, date_to, has_media, has_links, has_polls, is_pinned, is_saved, created_at FROM search_filters WHERE user_id = ?1 ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![user_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<i64>>(7)?,
                r.get::<_, Option<i64>>(8)?,
                r.get::<_, Option<i64>>(9)?,
                r.get::<_, Option<i64>>(10)?,
                r.get::<_, Option<i64>>(11)?,
                r.get::<_, Option<i64>>(12)?,
                r.get::<_, i64>(13)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn delete_search_filter(filter_id: &str, user_id: &str) -> Result<(), String> {
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM search_filters WHERE filter_id = ?1 AND user_id = ?2",
        params![filter_id, user_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================
// Advanced Search
// ============================================================

pub fn search_messages_advanced(
    query: &str,
    conversation_id: Option<&str>,
    sender_id: Option<&str>,
    media_types: Option<&Vec<String>>,
    date_from: Option<i64>,
    date_to: Option<i64>,
    has_media: Option<bool>,
    has_links: Option<bool>,
    has_polls: Option<bool>,
    is_pinned: Option<bool>,
    is_saved: Option<bool>,
    user_id: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<Vec<(String, String, String, i64, String)>, String> {
    let query_terms = extract_search_terms(query);
    if !query.trim().is_empty() && query_terms.is_empty() {
        return Ok(Vec::new());
    }
    let search_key = if !query.trim().is_empty() || has_links.is_some() {
        Some(get_or_create_search_key()?)
    } else {
        None
    };
    let conn = DB.get().ok_or(r#"Database not initialized "#.to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut conditions = Vec::new();
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

    if !query.is_empty() {
        let key = search_key
            .as_ref()
            .ok_or_else(|| "Blind-index search key is unavailable".to_string())?;
        for term in query_terms {
            conditions.push(
                "EXISTS (SELECT 1 FROM message_search_tokens t WHERE t.message_id = message_envelopes.message_id AND t.token = ?)"
                    .to_string(),
            );
            params.push(Box::new(derive_search_token(&term, key)?));
        }
    }

    if let Some(conv) = conversation_id {
        conditions.push("message_envelopes.conversation_id = ?".to_string());
        params.push(Box::new(conv.to_string()));
    }

    if let Some(sender) = sender_id {
        conditions.push("message_envelopes.sender_id = ?".to_string());
        params.push(Box::new(sender.to_string()));
    }

    if let Some(from) = date_from {
        conditions.push("message_envelopes.timestamp >= ?".to_string());
        params.push(Box::new(from));
    }

    if let Some(to) = date_to {
        conditions.push("message_envelopes.timestamp <= ?".to_string());
        params.push(Box::new(to));
    }

    if let Some(pinned) = is_pinned {
        if pinned {
            conditions.push("EXISTS (SELECT 1 FROM pinned_messages pm WHERE pm.message_id = message_envelopes.message_id AND (pm.expires_at IS NULL OR pm.expires_at > ?))".to_string());
            params.push(Box::new(chrono::Utc::now().timestamp_millis()));
        }
    }

    if let Some(saved) = is_saved {
        if saved {
            if let Some(uid) = user_id {
                conditions.push("EXISTS (SELECT 1 FROM saved_messages sm WHERE sm.message_id = message_envelopes.message_id AND sm.user_id = ?)".to_string());
                params.push(Box::new(uid.to_string()));
            }
        }
    }

    // Media type filter would require joining with media_attachments
    if let Some(types) = media_types {
        if !types.is_empty() {
            let placeholders = types.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            conditions.push(format!("EXISTS (SELECT 1 FROM media_attachments ma WHERE ma.message_id = message_envelopes.message_id AND ma.media_type IN ({}))", placeholders));
            for t in types {
                params.push(Box::new(t.clone()));
            }
        }
    }

    if let Some(h) = has_media {
        if h {
            conditions.push("EXISTS (SELECT 1 FROM media_attachments ma WHERE ma.message_id = message_envelopes.message_id)".to_string());
        } else {
            conditions.push("NOT EXISTS (SELECT 1 FROM media_attachments ma WHERE ma.message_id = message_envelopes.message_id)".to_string());
        }
    }

    if let Some(h) = has_links {
        let key = search_key
            .as_ref()
            .ok_or_else(|| "Blind-index search key is unavailable".to_string())?;
        let token = derive_search_token("ghost:search:contains-link:v1", key)?;
        conditions.push(if h {
            "EXISTS (SELECT 1 FROM message_search_tokens t WHERE t.message_id = message_envelopes.message_id AND t.token = ?)"
                .to_string()
        } else {
            "NOT EXISTS (SELECT 1 FROM message_search_tokens t WHERE t.message_id = message_envelopes.message_id AND t.token = ?)"
                .to_string()
        });
        params.push(Box::new(token));
    }

    if let Some(h) = has_polls {
        if h {
            conditions.push("EXISTS (SELECT 1 FROM polls p WHERE p.conversation_id = message_envelopes.conversation_id AND p.created_at <= message_envelopes.timestamp)".to_string());
        }
    }

    let where_clause = if conditions.is_empty() {
        "1=1".to_string()
    } else {
        conditions.join(" AND ")
    };

    let sql = format!(
        "SELECT message_envelopes.message_id, message_envelopes.sender_id, message_envelopes.conversation_id, message_envelopes.timestamp, ''
         FROM message_envelopes
         WHERE {} 
         ORDER BY message_envelopes.timestamp DESC 
         LIMIT ? OFFSET ?",
        where_clause
    );

    params.push(Box::new(limit));
    params.push(Box::new(offset));

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(params.iter()), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    Ok(rows.filter_map(|r| r.ok()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn received_message_conversation_uses_remote_sender_as_peer() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let directory = tempfile::tempdir().unwrap();
        test_init_db(
            directory
                .path()
                .join("received-conversation-peer.db")
                .to_string_lossy()
                .to_string(),
        );

        let suffix = uuid::Uuid::new_v4().to_string();
        let message_id = format!("message-{suffix}");
        let conversation_id = format!("conv-{suffix}");
        let sender_id = format!("remote-peer-{suffix}");
        let recipient_id = format!("local-user-{suffix}");
        let session_key_id = format!("session-{suffix}");
        let encrypted_payload = [0x11; 64];
        let signature = [0x22; 64];
        let root_key = [0x33; 64];
        let chain_key = [0x44; 64];
        let ratchet_state = [0x55; 64];

        assert!(store_received_message_envelope(
            &message_id,
            &sender_id,
            &recipient_id,
            &conversation_id,
            chrono::Utc::now().timestamp_millis(),
            0,
            &encrypted_payload,
            &signature,
            &session_key_id,
            b"test plaintext",
            &recipient_id,
            &sender_id,
            &root_key,
            &chain_key,
            &ratchet_state,
        )
        .unwrap());

        let database = DB.get().unwrap();
        let connection = database.lock().unwrap();
        let stored_peer_id: String = connection
            .query_row(
                "SELECT peer_id FROM conversations WHERE conversation_id = ?1",
                [&conversation_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_peer_id, sender_id);
    }

    #[test]
    fn device_pairing_claim_is_persistent_and_expires() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let directory = tempfile::tempdir().unwrap();
        test_init_db(
            directory
                .path()
                .join("pairing-claims.db")
                .to_string_lossy()
                .to_string(),
        );

        let pairing_id = uuid::Uuid::new_v4().to_string();
        let expiry = chrono::Utc::now().timestamp_millis() + 60_000;
        claim_device_pairing_id(&pairing_id, expiry).unwrap();
        assert!(claim_device_pairing_id(&pairing_id, expiry).is_err());
        assert!(claim_device_pairing_id(
            &uuid::Uuid::new_v4().to_string(),
            chrono::Utc::now().timestamp_millis() - 1
        )
        .is_err());
    }

    #[test]
    fn ml_dsa_identity_generation_cannot_be_rolled_back() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let directory = tempfile::tempdir().unwrap();
        test_init_db(
            directory
                .path()
                .join("mldsa.db")
                .to_string_lossy()
                .to_string(),
        );

        let identity = crate::crypto::IdentityKeypair::new().unwrap();
        let user_id = format!("mldsa-test-{}", uuid::Uuid::new_v4());
        store_profile(
            user_id.clone(),
            "ML-DSA test".to_string(),
            "pin-hash".to_string(),
            "pin-salt".to_string(),
            false,
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public),
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([0xA1; 64]),
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&identity.x_public),
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([0xA2; 64]),
            None,
            None,
            "fingerprint".to_string(),
        )
        .unwrap();
        let initial = core_crypto::MlDsaIdentityKeypair::from_seed(
            &identity.ml_dsa_seed.as_slice().try_into().unwrap(),
        )
        .unwrap();
        store_ml_dsa_identity_key(&user_id, &initial.public_key_bytes(), &[0xA3; 64], 1).unwrap();

        let initial_seed: [u8; 32] = identity.ml_dsa_seed.as_slice().try_into().unwrap();
        let ed_seed: [u8; 32] = identity.ed_private.as_slice().try_into().unwrap();
        let replacement_seed = [0x73; 32];
        let replacement = core_crypto::MlDsaIdentityKeypair::from_seed(&replacement_seed).unwrap();
        let certificate = core_crypto::MlDsaIdentityKeypair::create_rotation_certificate(
            &ed_seed,
            &initial_seed,
            &replacement_seed,
            1,
        )
        .unwrap();
        assert_eq!(
            rotate_ml_dsa_identity_key_verified(
                &user_id,
                1,
                &certificate,
                &identity.ed_public,
                &replacement_seed,
                &[0xA4; 64],
            )
            .unwrap(),
            2
        );
        assert!(rotate_ml_dsa_identity_key_verified(
            &user_id,
            1,
            &certificate,
            &identity.ed_public,
            &replacement_seed,
            &[0xA5; 64],
        )
        .is_err());
        assert!(
            store_ml_dsa_identity_key(&user_id, &initial.public_key_bytes(), &[0xA5; 64], 3,)
                .is_err()
        );
        let (stored_public, _, generation, record_version) =
            load_ml_dsa_identity_key(&user_id).unwrap().unwrap();
        assert_eq!(stored_public, replacement.public_key_bytes());
        assert_eq!(generation, 2);
        assert_eq!(record_version, 1);
    }

    #[test]
    fn sqlcipher_database_requires_the_correct_key_and_hides_sqlite_header() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("encrypted.db");
        let key = [0x42; 32];

        let connection = open_database_for_init(&path, Some(&key)).unwrap();
        connection
            .execute("CREATE TABLE secrets (value TEXT NOT NULL)", [])
            .unwrap();
        connection
            .execute(
                "INSERT INTO secrets (value) VALUES ('database-key-test')",
                [],
            )
            .unwrap();
        drop(connection);

        assert!(!has_plaintext_sqlite_header(&path).unwrap());

        let connection = open_database(&path, Some(&key)).unwrap();
        let value: String = connection
            .query_row("SELECT value FROM secrets", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "database-key-test");

        assert!(open_database(&path, Some(&[0x24; 32])).is_err());
    }

    #[test]
    fn sqlcipher_initialization_migrates_a_legacy_plaintext_database() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.db");
        let legacy = Connection::open(&path).unwrap();
        legacy
            .execute("CREATE TABLE legacy_messages (body TEXT NOT NULL)", [])
            .unwrap();
        legacy
            .execute(
                "INSERT INTO legacy_messages (body) VALUES ('preserve-this-record')",
                [],
            )
            .unwrap();
        drop(legacy);

        assert!(has_plaintext_sqlite_header(&path).unwrap());
        let connection = open_database_for_init(&path, Some(&[0x71; 32])).unwrap();
        let body: String = connection
            .query_row("SELECT body FROM legacy_messages", [], |row| row.get(0))
            .unwrap();
        assert_eq!(body, "preserve-this-record");
        assert!(!has_plaintext_sqlite_header(&path).unwrap());
    }

    #[test]
    fn corrupt_legacy_database_is_rejected_without_modifying_source_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("corrupt-legacy.db");
        let corrupt_data = b"SQLite format 3\0this is not a valid SQLite database";
        std::fs::write(&path, corrupt_data).unwrap();

        let error = open_database_for_init(&path, Some(&[0x63; 32]))
            .expect_err("corrupted legacy database must not be accepted");

        assert!(error.contains("Unable to"));
        assert_eq!(
            std::fs::read(&path).unwrap(),
            corrupt_data,
            "failed migration must preserve the original database bytes"
        );
        let temp_artifacts = std::fs::read_dir(directory.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .contains(".ghost-encrypted-")
            })
            .count();
        assert_eq!(
            temp_artifacts, 0,
            "failed migration should clean its temporary output"
        );
    }

    #[test]
    fn group_message_migration_preserves_legacy_rows_and_allows_mls_messages() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE groups (group_id TEXT PRIMARY KEY);
                 CREATE TABLE group_keys (group_key_id TEXT PRIMARY KEY);
                 CREATE TABLE group_messages (
                    message_id TEXT PRIMARY KEY,
                    group_id TEXT NOT NULL,
                    sender_id TEXT NOT NULL,
                    content TEXT NOT NULL,
                    timestamp INTEGER NOT NULL,
                    sequence_number INTEGER NOT NULL,
                    group_key_id TEXT NOT NULL,
                    encrypted_payload BLOB NOT NULL,
                    nonce BLOB NOT NULL,
                    signature BLOB NOT NULL,
                    delivery_count INTEGER DEFAULT 0,
                    status TEXT DEFAULT 'pending',
                    FOREIGN KEY (group_id) REFERENCES groups(group_id),
                    FOREIGN KEY (group_key_id) REFERENCES group_keys(group_key_id)
                 );
                 CREATE INDEX idx_group_messages_group
                    ON group_messages(group_id, timestamp DESC);
                 CREATE INDEX idx_group_messages_sender
                    ON group_messages(sender_id, timestamp DESC);
                 INSERT INTO groups (group_id) VALUES ('group-1');
                 INSERT INTO group_keys (group_key_id) VALUES ('key-1');
                 INSERT INTO group_messages (
                    message_id, group_id, sender_id, content, timestamp,
                    sequence_number, group_key_id, encrypted_payload, nonce, signature
                 ) VALUES ('legacy-1', 'group-1', 'sender-1', '', 1, 2, 'key-1', X'01', X'02', X'03');",
            )
            .unwrap();

        migrate_group_messages_for_mls(&connection).unwrap();

        let legacy: (String, String) = connection
            .query_row(
                "SELECT message_id, group_key_id FROM group_messages",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(legacy, ("legacy-1".to_string(), "key-1".to_string()));

        let key_column_nullable: i64 = connection
            .query_row(
                "SELECT \"notnull\" FROM pragma_table_info('group_messages') WHERE name = 'group_key_id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(key_column_nullable, 0);

        let group_key_foreign_keys: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_foreign_key_list('group_messages') WHERE \"table\" = 'group_keys'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(group_key_foreign_keys, 0);

        connection
            .execute(
                "INSERT INTO group_messages (
                    message_id, group_id, sender_id, content, timestamp,
                    sequence_number, group_key_id, encrypted_payload, nonce, signature
                 ) VALUES ('mls-1', 'group-1', 'sender-2', '', 2, 3, NULL, X'04', X'', X'')",
                [],
            )
            .unwrap();
        let rows: i64 = connection
            .query_row("SELECT COUNT(*) FROM group_messages", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 2);
        let foreign_key_violations: i64 = connection
            .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(foreign_key_violations, 0);
    }

    #[test]
    fn failed_group_message_migration_rolls_back_without_losing_legacy_rows() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE groups (group_id TEXT PRIMARY KEY);
                 CREATE TABLE group_keys (group_key_id TEXT PRIMARY KEY);
                 CREATE TABLE group_messages (
                    message_id TEXT PRIMARY KEY,
                    group_id TEXT NOT NULL,
                    sender_id TEXT NOT NULL,
                    content TEXT NOT NULL,
                    timestamp INTEGER NOT NULL,
                    sequence_number INTEGER NOT NULL,
                    group_key_id TEXT NOT NULL,
                    encrypted_payload BLOB NOT NULL,
                    nonce BLOB NOT NULL,
                    signature BLOB NOT NULL,
                    delivery_count INTEGER DEFAULT 0,
                    status TEXT DEFAULT 'pending',
                    FOREIGN KEY (group_id) REFERENCES groups(group_id),
                    FOREIGN KEY (group_key_id) REFERENCES group_keys(group_key_id)
                 );
                 INSERT INTO group_messages (
                    message_id, group_id, sender_id, content, timestamp,
                    sequence_number, group_key_id, encrypted_payload, nonce, signature
                 ) VALUES ('orphan-1', 'missing-group', 'sender-1', '', 1, 2, 'missing-key', X'01', X'02', X'03');",
            )
            .unwrap();
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .unwrap();

        let error = migrate_group_messages_for_mls(&connection)
            .expect_err("migration must reject rows that violate the new foreign key");
        assert!(error.contains("migration failed"));

        let legacy_row: (String, String, String) = connection
            .query_row(
                "SELECT message_id, group_id, group_key_id FROM group_messages",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("original group message must remain available");
        assert_eq!(
            legacy_row,
            (
                "orphan-1".to_string(),
                "missing-group".to_string(),
                "missing-key".to_string()
            )
        );

        let key_column_not_null: i64 = connection
            .query_row(
                "SELECT \"notnull\" FROM pragma_table_info('group_messages') WHERE name = 'group_key_id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(key_column_not_null, 1);

        let migration_table_exists: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'group_messages_mls_migration'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(migration_table_exists, 0);
    }

    #[test]
    fn database_key_with_wrong_length_is_rejected_without_creating_a_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("invalid-key.db");

        let error = db_init_with_key(path.to_string_lossy().to_string(), &[0x42; 31])
            .expect_err("short database key must be rejected");

        assert!(error.contains("exactly 32 bytes"));
        assert!(!path.exists());
    }

    #[test]
    fn outbox_spool_preserves_insertion_order_until_acknowledged() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let directory = tempfile::tempdir().unwrap();
        test_init_db(
            directory
                .path()
                .join("outbox_spool.db")
                .to_string_lossy()
                .to_string(),
        );

        let marker = uuid::Uuid::new_v4().to_string();
        let first = enqueue_dart_outbox(&format!("{marker}:first")).unwrap();
        let second = enqueue_dart_outbox(&format!("{marker}:second")).unwrap();
        let pending = get_pending_dart_outbox(100_000).unwrap();
        let first_position = pending.iter().position(|(id, _)| *id == first).unwrap();
        let second_position = pending.iter().position(|(id, _)| *id == second).unwrap();

        assert!(first_position < second_position);
        assert_eq!(pending[first_position].1, format!("{marker}:first"));
        assert_eq!(pending[second_position].1, format!("{marker}:second"));

        mark_dart_outbox_delivered(&[first]).unwrap();
        let pending = get_pending_dart_outbox(100_000).unwrap();
        assert!(!pending.iter().any(|(id, _)| *id == first));
        assert!(pending.iter().any(|(id, _)| *id == second));
        mark_dart_outbox_delivered(&[second]).unwrap();
    }

    #[test]
    fn communities_and_group_roles_persist_in_encrypted_database() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let directory = tempfile::tempdir().unwrap();
        test_init_db(
            directory
                .path()
                .join("communities_roles.db")
                .to_string_lossy()
                .to_string(),
        );

        let community_id = format!("community-{}", uuid::Uuid::new_v4());
        let group_ids = vec!["group-b".to_string(), "group-a".to_string()];
        save_community(&community_id, "Test", "description", &group_ids).unwrap();
        assert!(get_communities()
            .unwrap()
            .iter()
            .any(|row| { row.0 == community_id && row.3 == group_ids }));
        delete_community(&community_id).unwrap();
        assert!(!get_communities()
            .unwrap()
            .iter()
            .any(|row| row.0 == community_id));

        let group_id = format!("group-{}", uuid::Uuid::new_v4());
        let roles = vec![
            ("peer-a".to_string(), "admin".to_string()),
            ("peer-b".to_string(), "member".to_string()),
        ];
        save_group_member_roles(&group_id, &roles).unwrap();
        let stored_roles = get_group_member_roles().unwrap();
        assert!(roles.iter().all(|(peer_id, role)| stored_roles.iter().any(
            |(stored_group, stored_peer, stored_role)| {
                stored_group == &group_id && stored_peer == peer_id && stored_role == role
            }
        )));
        assert!(
            save_group_member_roles(&group_id, &[("peer-c".to_string(), "owner".to_string())])
                .is_err()
        );
    }

    fn restore_test_backup(path: &str, passphrase: &str) -> Result<(), String> {
        stage_backup(path, passphrase)?.activate(|| {})
    }

    #[test]
    fn group_membership_and_encrypted_epoch_state_commit_atomically() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let directory = tempfile::tempdir().unwrap();
        test_init_db(
            directory
                .path()
                .join("group_membership_atomic.db")
                .to_string_lossy()
                .to_string(),
        );

        let group_id = format!("group-{}", uuid::Uuid::new_v4());
        create_group(&group_id, "Atomic group", "owner", "initial", 1).unwrap();
        save_group_state(&group_id, "initial", 1, &[1; 41], 2).unwrap();

        let failed = save_group_state_with_membership(
            &group_id,
            "rolled-back",
            2,
            &[2; 41],
            3,
            &[("member".to_string(), "Member".to_string())],
            &["missing".to_string()],
        );
        assert!(failed.is_err());
        assert_eq!(load_group_members(&group_id).unwrap().len(), 1);
        assert_eq!(load_group_state(&group_id).unwrap().unwrap().1, 1);

        save_group_state_with_membership(
            &group_id,
            "added",
            2,
            &[3; 41],
            4,
            &[("member".to_string(), "Member".to_string())],
            &[],
        )
        .unwrap();
        assert_eq!(load_group_members(&group_id).unwrap().len(), 2);
        assert_eq!(load_group_state(&group_id).unwrap().unwrap().1, 2);

        save_group_state_with_membership(
            &group_id,
            "removed",
            3,
            &[4; 41],
            5,
            &[],
            &["member".to_string()],
        )
        .unwrap();
        assert_eq!(load_group_members(&group_id).unwrap().len(), 1);
        assert_eq!(load_group_state(&group_id).unwrap().unwrap().1, 3);
    }

    #[test]
    fn group_call_schema_migrates_legacy_participants() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE group_call_sessions (
                call_id TEXT PRIMARY KEY,
                group_id TEXT NOT NULL,
                host_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                max_participants INTEGER NOT NULL DEFAULT 10,
                recording_enabled INTEGER NOT NULL DEFAULT 0,
                screen_share_enabled INTEGER NOT NULL DEFAULT 1,
                is_active INTEGER NOT NULL DEFAULT 1,
                session_json TEXT NOT NULL
            );
            INSERT INTO group_call_sessions (call_id, group_id, host_id, created_at, updated_at, session_json)
                VALUES ('call-1', 'group-1', 'host-1', 1, 1, '{}');
            CREATE TABLE group_call_participants (
                participant_id TEXT PRIMARY KEY,
                call_id TEXT NOT NULL,
                user_id TEXT NOT NULL,
                display_name TEXT NOT NULL,
                joined_at INTEGER NOT NULL,
                left_at INTEGER,
                is_muted INTEGER NOT NULL DEFAULT 0,
                is_video_enabled INTEGER NOT NULL DEFAULT 1,
                is_screen_sharing INTEGER NOT NULL DEFAULT 0,
                audio_level INTEGER DEFAULT 0,
                connection_quality TEXT,
                media_session_json TEXT,
                UNIQUE(call_id, user_id)
            );
            INSERT INTO group_call_participants (participant_id, call_id, user_id, display_name, joined_at, media_session_json)
                VALUES ('host-1', 'call-1', 'host-1', 'Host', 1, '[]'),
                       ('peer-1', 'call-1', 'peer-1', 'Peer', 2, '[]');",
        )
        .unwrap();

        ensure_group_call_tables(&conn).unwrap();

        let participants: Vec<(String, i64, String)> = conn
            .prepare(
                "SELECT participant_id, is_host, tracks_json FROM group_call_participants WHERE call_id = 'call-1' ORDER BY participant_id",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(participants.len(), 2);
        assert_eq!(participants[0], ("host-1".to_string(), 1, "[]".to_string()));
        assert_eq!(participants[1], ("peer-1".to_string(), 0, "[]".to_string()));
    }

    #[test]
    fn group_call_schema_migration_rolls_back_on_error() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE group_call_sessions (
                call_id TEXT PRIMARY KEY,
                group_id TEXT NOT NULL,
                host_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                session_json TEXT NOT NULL
            );
            INSERT INTO group_call_sessions VALUES ('call-2', 'group-2', 'host-2', 1, 1, '{}');
            CREATE TABLE group_call_participants (
                participant_id TEXT PRIMARY KEY,
                call_id TEXT NOT NULL,
                user_id TEXT NOT NULL,
                display_name TEXT NOT NULL,
                joined_at INTEGER NOT NULL
            );
            INSERT INTO group_call_participants VALUES ('host-2', 'call-2', 'host-2', 'Host', 1);",
        )
        .unwrap();

        assert!(ensure_group_call_tables(&conn).is_err());
        let original_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM group_call_participants", [], |row| {
                row.get(0)
            })
            .unwrap();
        let migration_table_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'group_call_participants_migrated'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(original_rows, 1);
        assert_eq!(migration_table_count, 0);
    }

    #[test]
    fn legacy_group_state_migration_registers_and_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE groups (
                group_id TEXT PRIMARY KEY,
                group_key_rotation INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO groups (group_id, group_key_rotation) VALUES ('g-1', 3), ('g-2', 0);",
        )
        .unwrap();

        migrate_legacy_group_state(&conn).unwrap();
        migrate_legacy_group_state(&conn).unwrap();

        let rows: Vec<(String, String, i64)> = conn
            .prepare(
                "SELECT group_id, protocol, legacy_key_rotations \
                 FROM group_crypto_migration ORDER BY group_id",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("g-1".to_string(), "legacy".to_string(), 3),
                ("g-2".to_string(), "legacy".to_string(), 0),
            ]
        );

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM group_crypto_migration", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn legacy_message_persistence_is_rejected() {
        let result = store_encrypted_message(
            "conv_peer-1".to_string(),
            "me".to_string(),
            Some("peer-1".to_string()),
            "ciphertext".to_string(),
            "nonce".to_string(),
            Some("aad".to_string()),
            2,
            "sent".to_string(),
        );
        assert!(result.is_err());
    }

    #[test]
    fn received_message_claim_is_atomic_and_idempotent() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let dir = std::env::temp_dir().join(format!("ghost_dedup_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        test_init_db(dir.join("dedup.db").to_string_lossy().to_string());

        let message_id = format!("dedup-{}", uuid::Uuid::new_v4());
        assert!(claim_received_message(&message_id).unwrap());
        assert!(!claim_received_message(&message_id).unwrap());
    }

    #[test]
    fn received_message_and_dedup_claim_commit_atomically() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let dir = std::env::temp_dir().join(format!("ghost_inbox_txn_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        test_init_db(dir.join("inbox.db").to_string_lossy().to_string());

        let message_id = format!("inbox-{}", uuid::Uuid::new_v4());
        let conversation_id = format!("conv-{}", uuid::Uuid::new_v4());
        let ratchet_local_id = format!("local-{}", message_id);
        let ratchet_peer_id = format!("peer-{}", message_id);
        assert!(store_received_message_envelope(
            &message_id,
            "sender",
            "recipient",
            &conversation_id,
            1,
            4,
            b"authenticated-ciphertext",
            b"signature",
            &message_id,
            b"verified-plaintext",
            &ratchet_local_id,
            &ratchet_peer_id,
            &[0u8; 64],
            &[0u8; 64],
            &[0u8; 64],
        )
        .unwrap());
        assert!(!store_received_message_envelope(
            &message_id,
            "sender",
            "recipient",
            &conversation_id,
            1,
            4,
            b"authenticated-ciphertext",
            b"signature",
            &message_id,
            b"verified-plaintext",
            &ratchet_local_id,
            &ratchet_peer_id,
            &[0u8; 64],
            &[0u8; 64],
            &[0u8; 64],
        )
        .unwrap());
        assert!(has_received_message(&message_id).unwrap());

        let conn = get_db().unwrap();
        let conn = conn.lock().unwrap();
        let stored_content: Vec<u8> = conn
            .query_row(
                "SELECT plaintext FROM received_message_content WHERE message_id = ?1",
                [&message_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_content, b"verified-plaintext");
        let outbox_delivery: String = conn
            .query_row(
                "SELECT message FROM dart_outbox_spool WHERE dedup_key = ?1",
                [format!("mailbox:{message_id}")],
                |row| row.get(0),
            )
            .unwrap();
        let outbox_delivery: serde_json::Value = serde_json::from_str(&outbox_delivery).unwrap();
        assert_eq!(outbox_delivery["type"].as_str(), Some("mailbox_delivery"));
        assert_eq!(
            outbox_delivery["message_id"].as_str(),
            Some(message_id.as_str())
        );
        assert_eq!(
            outbox_delivery["plaintext"].as_str(),
            Some(
                general_purpose::STANDARD
                    .encode(b"verified-plaintext")
                    .as_str()
            )
        );
        let stored_ratchet_state: Vec<u8> = conn
            .query_row(
                "SELECT dh_ephemeral_private FROM session_keys WHERE session_id = ?1",
                [&message_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_ratchet_state, vec![0u8; 64]);
        drop(conn);

        let relay_id = format!("relay-{}", uuid::Uuid::new_v4());
        let relay_envelope = br#"{"envelope_id":"durable"}"#;
        enqueue_mailbox_relay(&relay_id, relay_envelope).unwrap();
        enqueue_mailbox_relay(&relay_id, relay_envelope).unwrap();
        assert_eq!(
            get_pending_mailbox_relays(10).unwrap(),
            vec![(relay_id.clone(), relay_envelope.to_vec())]
        );
        acknowledge_mailbox_relay(&relay_id).unwrap();
        assert!(get_pending_mailbox_relays(10).unwrap().is_empty());

        let failed_message_id = format!("inbox-failed-{}", uuid::Uuid::new_v4());
        assert!(store_received_message_envelope(
            &failed_message_id,
            "sender",
            "recipient",
            &format!("conv-{}", uuid::Uuid::new_v4()),
            1,
            5,
            b"authenticated-ciphertext",
            b"signature",
            &failed_message_id,
            b"verified-plaintext",
            "recipient",
            "sender",
            &[0u8; 8],
            &[0u8; 8],
            &[0u8; 8],
        )
        .is_err());
        assert!(!has_received_message(&failed_message_id).unwrap());
        let conn = get_db().unwrap();
        let conn = conn.lock().unwrap();
        let failed_outbox_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dart_outbox_spool WHERE dedup_key = ?1",
                [format!("mailbox:{failed_message_id}")],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(failed_outbox_count, 0);
        let session_exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM session_keys WHERE session_id = ?1)",
                [&failed_message_id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!session_exists);
    }

    #[test]
    fn backup_round_trip_and_key_material_never_written() {
        // Serialize against other global-DB suites; export/import swap the
        // process-global DB_PATH/conn and must not interleave.
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();

        let dir = std::env::temp_dir().join(format!("ghost_backup_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let backup_path = dir.join("test.bak");

        // Own the globals when free; tolerate a sibling suite having already
        // initialized them (identical schema) instead of poisoning the slot
        // with a connection over a raw byte file.
        test_init_db(dir.join("test.db").to_string_lossy().to_string());

        let identity = crate::crypto::IdentityKeypair::new().unwrap();
        let pin_key = [0x73u8; 32];
        let encrypt_private = |private: &[u8], aad: &[u8]| {
            let payload = crate::crypto::encrypt_payload(&pin_key, private, aad).unwrap();
            let mut sealed = payload.nonce;
            sealed.extend_from_slice(&payload.ciphertext);
            sealed
        };
        let user_id = general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public);
        store_profile(
            user_id.clone(),
            "ML-KEM backup restore test".to_string(),
            "test-pin-hash".to_string(),
            "test-pin-salt".to_string(),
            false,
            general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public),
            general_purpose::URL_SAFE_NO_PAD
                .encode(encrypt_private(&identity.ed_private, b"ghost:ed25519:v1")),
            general_purpose::URL_SAFE_NO_PAD.encode(&identity.x_public),
            general_purpose::URL_SAFE_NO_PAD
                .encode(encrypt_private(&identity.x_private, b"ghost:x25519:v1")),
            Some(general_purpose::URL_SAFE_NO_PAD.encode(&identity.kyber_public)),
            Some(encrypt_private(
                &identity.kyber_private,
                b"ghost:kyber-secret:v1",
            )),
            "test-device-fingerprint".to_string(),
        )
        .expect("test profile insertion failed");
        export_backup_to(
            backup_path.to_string_lossy().to_string(),
            "correct horse".to_string(),
        )
        .expect(r#"export failed "#);

        let exported = std::fs::read(&backup_path).unwrap();
        assert_eq!(
            &exported[..8],
            backup::BACKUP_MAGIC_V2,
            r#"v2 magic header required "#
        );
        assert!(exported.len() > backup::BACKUP_HEADER_LEN);
        assert!(
            exported.windows(13).all(|w| w != b"correct horse"),
            r#"passphrase must not appear in backup "#
        );
        assert!(
            exported.len() > backup::BACKUP_HEADER_LEN + 16,
            "exported frame must contain an authenticated database snapshot"
        );

        let mnemonic = generate_backup_mnemonic().expect("mnemonic generation failed");
        assert_eq!(mnemonic.split_whitespace().count(), 24);
        let mnemonic_path = dir.join("mnemonic.bak");
        export_backup_with_mnemonic(
            mnemonic_path.to_string_lossy().to_string(),
            mnemonic.clone(),
        )
        .expect("mnemonic export failed");
        let mnemonic_blob = std::fs::read_to_string(&mnemonic_path).expect("read failed");
        assert!(mnemonic_blob.starts_with("GHSTBK03:B64:"));
        verify_backup_mnemonic(
            mnemonic_path.to_string_lossy().to_string(),
            mnemonic.clone(),
        )
        .expect("mnemonic verification failed");
        assert!(verify_backup_mnemonic(
            mnemonic_path.to_string_lossy().to_string(),
            "not a valid bip39 phrase".to_string(),
        )
        .is_err());

        let replacement_identity = crate::crypto::IdentityKeypair::new().unwrap();
        let replacement_private = encrypt_private(
            &replacement_identity.kyber_private,
            b"ghost:kyber-secret:v1",
        );
        {
            let conn = DB.get().expect("database must be initialized");
            let conn = conn.lock().expect("database lock poisoned");
            conn.execute(
                "UPDATE profiles SET kyber_public = ?1, kyber_private = ?2 WHERE user_id = ?3",
                params![
                    general_purpose::URL_SAFE_NO_PAD.encode(&replacement_identity.kyber_public),
                    replacement_private,
                    user_id,
                ],
            )
            .expect("test profile mutation failed");
        }

        restore_test_backup(&backup_path.to_string_lossy(), "correct horse")
            .expect(r#"import with correct passphrase failed "#);

        let (restored_public, restored_private) = {
            let conn = DB.get().expect("database must be initialized");
            let conn = conn.lock().expect("database lock poisoned");
            conn.query_row(
                "SELECT kyber_public, kyber_private FROM profiles WHERE user_id = ?1",
                params![user_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .expect("restored profile's ML-KEM keys are missing")
        };
        let restored_public = general_purpose::URL_SAFE_NO_PAD
            .decode(restored_public)
            .expect("restored ML-KEM public key encoding is invalid");
        let mut restored_private = crate::crypto::decrypt_payload(
            &pin_key,
            &restored_private[..crate::crypto::NONCE_LENGTH],
            &restored_private[crate::crypto::NONCE_LENGTH..],
            b"ghost:kyber-secret:v1",
        )
        .expect("restored ML-KEM private key decryption failed");
        let restored_pair = core_crypto::identity::HybridKyberKeyPair::from_bytes(
            &restored_public,
            &restored_private,
        )
        .expect("backup did not restore the original ML-KEM keypair");
        assert_eq!(restored_public, identity.kyber_public);
        assert_eq!(restored_private, identity.kyber_private);
        restored_pair
            .verify_consistency()
            .expect("restored ML-KEM keypair is inconsistent");
        restored_private.zeroize();

        let result = stage_backup(&backup_path.to_string_lossy(), "wrong");
        assert!(result.is_err(), "wrong passphrase must be rejected");

        let corrupted_backup_path = dir.join("corrupted.bak");
        let mut corrupted_backup = exported;
        let last_byte = corrupted_backup
            .last_mut()
            .expect("exported backup must contain authenticated ciphertext");
        *last_byte ^= 0x01;
        std::fs::write(&corrupted_backup_path, corrupted_backup)
            .expect("corrupted backup fixture must be written");
        let result = stage_backup(&corrupted_backup_path.to_string_lossy(), "correct horse");
        assert!(result.is_err(), "corrupted backup must be rejected");
        let (public_after_fail, private_after_fail) = {
            let conn = DB.get().expect("database must remain initialized");
            let conn = conn.lock().expect("database lock must remain available");
            conn.query_row(
                "SELECT kyber_public, kyber_private FROM profiles WHERE user_id = ?1",
                params![user_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .expect("failed import must preserve the active database profile")
        };
        assert_eq!(
            general_purpose::URL_SAFE_NO_PAD
                .decode(public_after_fail)
                .expect("active ML-KEM public key encoding remains valid"),
            identity.kyber_public
        );
        let mut private_after_fail = crate::crypto::decrypt_payload(
            &pin_key,
            &private_after_fail[..crate::crypto::NONCE_LENGTH],
            &private_after_fail[crate::crypto::NONCE_LENGTH..],
            b"ghost:kyber-secret:v1",
        )
        .expect("failed import must preserve decryptable ML-KEM private material");
        assert_eq!(private_after_fail, identity.kyber_private);
        private_after_fail.zeroize();

        let mut legacy = Vec::new();
        legacy.extend_from_slice(&[0u8; 24]);
        legacy.extend_from_slice(&[0xABu8; 16]);
        legacy.extend_from_slice(&[0x42u8; 32]);
        let legacy_path = dir.join("legacy.bak");
        std::fs::write(&legacy_path, &legacy).unwrap();
        let result = stage_backup(&legacy_path.to_string_lossy(), "x");
        assert!(
            result.is_err(),
            r#"v1 key-embedded backups must be rejected "#
        );

        let conn = DB.get().expect("database must be initialized");
        conn.lock()
            .expect("database lock poisoned")
            .execute("DELETE FROM profiles WHERE user_id = ?1", params![user_id])
            .expect("test profile cleanup failed");

        // Leave files in place: sibling suites may have inherited this
        // process-global DB path and must not lose their backing file.
    }

    #[test]
    fn blind_index_extract_terms() {
        assert_eq!(
            extract_search_terms("Hello World! hello"),
            vec!["hello".to_string(), "world".to_string()]
        );
        assert_eq!(extract_search_terms("a an it"), Vec::<String>::new());
        assert_eq!(
            extract_search_terms("ghost-sovereign: Encrypted Search."),
            vec![
                "ghost".to_string(),
                "sovereign".to_string(),
                "encrypted".to_string(),
                "search".to_string()
            ]
        );
    }

    #[test]
    fn blind_index_token_determinism_and_conversation_binding() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let dir = std::env::temp_dir().join(format!("ghost_blind_det_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        test_init_db(dir.join("blind_det.db").to_string_lossy().to_string());
        let key = get_or_create_search_key().unwrap();
        let t1 = derive_search_token("hello", &key).unwrap();
        let t2 = derive_search_token("hello", &key).unwrap();
        assert_eq!(t1, t2);
        assert_eq!(t1.len(), 64);
        // Different word -> different token
        let t3 = derive_search_token("world", &key).unwrap();
        assert_ne!(t1, t3);
        // Conversation-bound token differs from global
        let ck = [7u8; 32];
        let ct = derive_search_token_with_conversation("hello", Some(&ck)).unwrap();
        let gt = derive_search_token_with_conversation("hello", None).unwrap();
        let ct_again = derive_search_token_with_conversation("hello", Some(&ck)).unwrap();
        let ct_other_key =
            derive_search_token_with_conversation("hello", Some(&[8u8; 32])).unwrap();
        assert_eq!(ct.len(), 64);
        assert_eq!(gt.len(), 64);
        assert_eq!(ct, ct_again);
        assert_ne!(ct, gt);
        assert_ne!(ct, ct_other_key);
    }

    #[test]
    fn blind_index_index_and_search_encrypted() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let dir = std::env::temp_dir().join(format!("ghost_blind_search_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        test_init_db(dir.join("blind_search.db").to_string_lossy().to_string());

        // Need message_envelopes rows for foreign-key target; insert via helper
        let conn = DB.get().unwrap().lock().unwrap();
        let ts = chrono::Utc::now().timestamp_millis();
        // Ensure conversation row exists for FK
        let _ = conn.execute(
            "INSERT OR IGNORE INTO conversations (conversation_id, peer_id, updated_at) VALUES ('conv_bob', 'bob', ?1)",
            rusqlite::params![ts],
        );
        // Insert 3 envelopes with unique IDs per run to avoid cross-test pollution on shared global DB
        let uniq = &uuid::Uuid::new_v4().to_string()[..8];
        let m1 = format!("msg-blind-1-{uniq}");
        let m2 = format!("msg-blind-2-{uniq}");
        let m3 = format!("msg-blind-3-{uniq}");
        for (idx, mid) in [&m1, &m2, &m3].iter().enumerate() {
            let seq = idx as i64;
            let res = conn.execute(
                "INSERT OR IGNORE INTO message_envelopes (message_id, sender_id, recipient_id, conversation_id, timestamp, sequence_number, encrypted_payload, nonce, signature, session_key_id, delivery_status)
                 VALUES (?1, 'alice', 'bob', 'conv_bob', ?2, ?3, x'00', x'00', x'00', 'sess1', 'delivered')",
                rusqlite::params![mid, ts, seq],
            );
            match res {
                Ok(0) => panic!("envelope insert {mid} ignored (unique violation) seq={seq}"),
                Ok(_) => {}
                Err(e) => panic!("envelope insert {mid} failed: {e}"),
            }
        }
        drop(conn);

        // Index tokens — debug envelope existence
        for (mid, txt) in [
            (m1.as_str(), "hello world from ghost"),
            (m2.as_str(), "hello sovereign world"),
            (m3.as_str(), "goodbye world"),
        ] {
            index_message_tokens(mid, txt).unwrap();
        }

        // Search "hello" -> should find 2 via blind index
        let hits = search_by_tokens("hello", None, 10).unwrap();
        // Filter to our uniq ids only (global DB may have prior hits)
        let our_hits: Vec<_> = hits
            .into_iter()
            .filter(|h| h.0 == m1 || h.0 == m2 || h.0 == m3)
            .collect();
        assert_eq!(our_hits.len(), 2);
        let ids: std::collections::HashSet<String> = our_hits.into_iter().map(|h| h.0).collect();
        assert!(ids.contains(&m1));
        assert!(ids.contains(&m2));

        // AND semantics: "hello world" both terms -> also 2 (both have both)
        let hits2 = search_by_tokens("hello world", None, 10).unwrap();
        let our2: Vec<_> = hits2
            .into_iter()
            .filter(|h| h.0 == m1 || h.0 == m2)
            .collect();
        assert_eq!(our2.len(), 2);

        // "ghost hello" -> only m1
        let hits3 = search_by_tokens("ghost hello", None, 10).unwrap();
        let our3: Vec<_> = hits3.into_iter().filter(|h| h.0 == m1).collect();
        assert_eq!(our3.len(), 1);
        assert_eq!(our3[0].0, m1);

        let blind_search = search_messages("sovereign", None, 10).unwrap();
        assert!(blind_search.iter().any(|h| h.0 == m2));

        // Short words do not produce searchable blind-index tokens.
        let empty = search_by_tokens("an", None, 10).unwrap();
        // Ensure our messages not returned for short query
        assert!(empty.iter().all(|h| h.0 != m1 && h.0 != m2 && h.0 != m3));
    }

    #[test]
    fn blind_index_conversation_filter() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let dir = std::env::temp_dir().join(format!("ghost_blind_conv_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        test_init_db(dir.join("blind_conv.db").to_string_lossy().to_string());
        let conn = DB.get().unwrap().lock().unwrap();
        let ts = chrono::Utc::now().timestamp_millis();
        for conv in ["conv_alice", "conv_bob"] {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO conversations (conversation_id, peer_id, updated_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![conv, conv, ts],
            );
        }
        let uniq = &uuid::Uuid::new_v4().to_string()[..8];
        let mc1 = format!("msg-c1-{uniq}");
        let mc2 = format!("msg-c2-{uniq}");
        for (mid, conv) in [(&mc1, "conv_alice"), (&mc2, "conv_bob")] {
            let _ = conn.execute(
                "INSERT OR IGNORE INTO message_envelopes (message_id, sender_id, recipient_id, conversation_id, timestamp, sequence_number, encrypted_payload, nonce, signature, session_key_id, delivery_status)
                 VALUES (?1, 'me', 'peer', ?2, ?3, 0, x'00', x'00', x'00', 'sess1', 'delivered')",
                rusqlite::params![mid, conv, ts],
            );
        }
        drop(conn);
        index_message_tokens(&mc1, "secret keyword alpha").unwrap();
        index_message_tokens(&mc2, "secret keyword beta").unwrap();
        let all = search_by_tokens("secret", None, 10).unwrap();
        let our_all: Vec<_> = all
            .into_iter()
            .filter(|h| h.0 == mc1 || h.0 == mc2)
            .collect();
        assert_eq!(our_all.len(), 2);
        let filtered = search_by_tokens("secret", Some("conv_alice"), 10).unwrap();
        let our_f: Vec<_> = filtered.iter().filter(|h| h.0 == mc1).collect();
        assert_eq!(our_f.len(), 1);
    }

    #[test]
    fn search_metadata_has_no_plaintext_content_column() {
        let _guard = GLOBAL_DB_TEST_LOCK.blocking_lock();
        let dir = std::env::temp_dir().join(format!("ghost_fts_privacy_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        test_init_db(dir.join("fts_privacy.db").to_string_lossy().to_string());
        let conn = DB.get().unwrap().lock().unwrap();
        let ts = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "INSERT OR IGNORE INTO conversations (conversation_id, peer_id, updated_at) VALUES ('conv_fts', 'peer_fts', ?1)",
            rusqlite::params![ts],
        )
        .unwrap();
        let message_id = format!("fts-privacy-{}", uuid::Uuid::new_v4());
        conn.execute(
            "INSERT INTO message_envelopes (message_id, sender_id, recipient_id, conversation_id, timestamp, sequence_number, encrypted_payload, nonce, signature, session_key_id, delivery_status) VALUES (?1, 'sender', 'recipient', 'conv_fts', ?2, 0, x'00', x'00', x'00', 'session', 'delivered')",
            rusqlite::params![message_id, ts],
        )
        .unwrap();
        drop(conn);

        update_message_search_content(&message_id, "never persist this secret").unwrap();
        let conn = DB.get().unwrap().lock().unwrap();
        let search_table_exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'message_search_fts')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!search_table_exists);
        let tokens = {
            let mut statement = conn
                .prepare("SELECT token FROM message_search_tokens WHERE message_id = ?1")
                .unwrap();
            statement
                .query_map(rusqlite::params![message_id], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert!(!tokens.iter().any(|token| token.contains("secret")));
    }
}
