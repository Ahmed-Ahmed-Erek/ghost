// Phase 2: Message Management & Utilities
// File: rust/src/messaging.rs

use crate::db::{get_db, log_audit};
use crate::message::{MessageEnvelope, ReceiptType};
use anyhow::{anyhow, Result};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use std::sync::{Arc, Mutex};

/// Manager for offline message queue
pub struct OfflineMessageQueueManager {
    db: Arc<Mutex<rusqlite::Connection>>,
}

impl OfflineMessageQueueManager {
    pub fn new() -> Result<Self> {
        let db = get_db().ok_or(anyhow!("Database not initialized"))?;
        Ok(Self { db })
    }

    /// Create a queue manager backed by a dedicated in-memory or temp SQLite connection.
    pub fn from_connection(conn: rusqlite::Connection) -> Self {
        Self {
            db: Arc::new(Mutex::new(conn)),
        }
    }

    /// Enqueue a message for later delivery
    pub fn enqueue_message(
        &self,
        envelope: &MessageEnvelope,
        conversation_id: &str,
    ) -> Result<String> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let queue_id = uuid::Uuid::new_v4().to_string();
        let envelope_json = serde_json::to_vec(envelope)?;
        let now = Utc::now().timestamp_millis();
        let next_retry = now;

        conn.execute(
            "INSERT INTO offline_queue 
             (queue_id, conversation_id, envelope_json, created_at, retry_count, next_retry_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &queue_id,
                conversation_id,
                &envelope_json,
                now,
                0,
                next_retry,
                "pending"
            ],
        )
        .map_err(|e| anyhow!("Failed to enqueue message: {}", e))?;

        log_audit("message_queued", Some(&queue_id), "info").ok();
        Ok(queue_id)
    }

    /// Get all pending messages for a conversation
    pub fn get_pending_messages(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<(String, MessageEnvelope)>> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let mut stmt = conn
            .prepare(
                "SELECT queue_id, envelope_json FROM offline_queue 
                 WHERE conversation_id = ?1 AND status = 'pending'
                 ORDER BY created_at ASC",
            )
            .map_err(|e| anyhow!(e.to_string()))?;

        let messages = stmt
            .query_map(params![conversation_id], |row| {
                let queue_id: String = row.get(0)?;
                let envelope_bytes: Vec<u8> = row.get(1)?;
                Ok((queue_id, envelope_bytes))
            })
            .map_err(|e| anyhow!(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow!(e.to_string()))?;

        let mut result = Vec::new();
        for (queue_id, envelope_bytes) in messages {
            if let Ok(envelope) = serde_json::from_slice::<MessageEnvelope>(&envelope_bytes) {
                result.push((queue_id, envelope));
            } else {
                let _ = log_audit("message_deserialization_failed", Some(&queue_id), "error");
            }
        }

        Ok(result)
    }

    /// Mark a message as successfully sent
    pub fn mark_as_sent(&self, queue_id: &str, message_id: &str) -> Result<()> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        conn.execute(
            "UPDATE offline_queue 
             SET status = 'sent', error_message = NULL
             WHERE queue_id = ?1",
            params![queue_id],
        )
        .map_err(|e| anyhow!("Failed to mark message as sent: {}", e))?;

        log_audit("message_sent", Some(message_id), "info").ok();
        Ok(())
    }

    /// Mark a message as failed
    pub fn mark_as_failed(&self, queue_id: &str, message_id: &str, error: &str) -> Result<()> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        conn.execute(
            "UPDATE offline_queue 
             SET status = 'failed', error_message = ?1
             WHERE queue_id = ?2",
            params![error, queue_id],
        )
        .map_err(|e| anyhow!("Failed to mark message as failed: {}", e))?;

        log_audit("message_send_failed", Some(message_id), "warn").ok();
        Ok(())
    }

    /// Get messages ready for retry
    pub fn get_retry_messages(&self) -> Result<Vec<(String, MessageEnvelope, u32)>> {
        let mut conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;
        let tx = conn.transaction()?;

        let now = Utc::now().timestamp_millis();

        let candidates = {
            let mut stmt = tx.prepare(
                "SELECT queue_id, envelope_json, retry_count FROM offline_queue
                 WHERE status = 'pending' 
                 AND next_retry_at <= ?1
                 AND retry_count < 5
                 ORDER BY created_at ASC
                 LIMIT 50",
            )?;
            let rows = stmt.query_map(params![now], |row| {
                let queue_id: String = row.get(0)?;
                let envelope_bytes: Vec<u8> = row.get(1)?;
                let retry_count: u32 = row.get(2)?;
                Ok((queue_id, envelope_bytes, retry_count))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        let mut result = Vec::with_capacity(candidates.len());
        for (queue_id, envelope_bytes, retry_count) in candidates {
            let envelope = match serde_json::from_slice::<MessageEnvelope>(&envelope_bytes) {
                Ok(envelope) => envelope,
                Err(error) => {
                    log::error!("Queued message {queue_id} has a corrupt envelope: {error}");
                    tx.execute(
                        "UPDATE offline_queue SET status = 'failed', error_message = ?1
                         WHERE queue_id = ?2 AND status = 'pending'",
                        params![
                            format!("Queued message envelope is corrupt: {error}"),
                            queue_id
                        ],
                    )?;
                    continue;
                }
            };
            let attempt = retry_count.saturating_add(1);
            let delay_ms = 30_000i64
                .saturating_mul(1i64 << retry_count.min(7))
                .min(3_600_000);
            let updated = tx.execute(
                "UPDATE offline_queue
                 SET retry_count = ?1, last_retry_at = ?2, next_retry_at = ?3
                 WHERE queue_id = ?4 AND status = 'pending' AND retry_count = ?5",
                params![
                    attempt,
                    now,
                    now.saturating_add(delay_ms),
                    queue_id,
                    retry_count
                ],
            )?;
            if updated == 1 {
                result.push((queue_id, envelope, attempt));
            }
        }

        tx.commit()?;
        Ok(result)
    }

    /// Clear old sent messages
    pub fn cleanup_old_messages(&self, days: i64) -> Result<usize> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let cutoff = Utc::now().timestamp_millis() - (days * 24 * 3600 * 1000);

        let rows_deleted = conn
            .execute(
                "DELETE FROM offline_queue WHERE status = 'sent' AND created_at < ?1",
                params![cutoff],
            )
            .map_err(|e| anyhow!(e.to_string()))?;

        Ok(rows_deleted)
    }

    /// Get queue statistics
    pub fn get_queue_stats(&self) -> Result<QueueStats> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let pending: u32 = conn
            .query_row(
                "SELECT COUNT(*) FROM offline_queue WHERE status = 'pending'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let sent: u32 = conn
            .query_row(
                "SELECT COUNT(*) FROM offline_queue WHERE status = 'sent'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let failed: u32 = conn
            .query_row(
                "SELECT COUNT(*) FROM offline_queue WHERE status = 'failed'",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        Ok(QueueStats {
            pending,
            sent,
            failed,
            total: pending + sent + failed,
        })
    }
}

/// Queue statistics
#[derive(Debug, Clone)]
pub struct QueueStats {
    pub pending: u32,
    pub sent: u32,
    pub failed: u32,
    pub total: u32,
}

/// Manager for delivery receipts
pub struct DeliveryReceiptManager {
    db: Arc<Mutex<rusqlite::Connection>>,
}

impl DeliveryReceiptManager {
    pub fn new() -> Result<Self> {
        let db = get_db().ok_or(anyhow!("Database not initialized"))?;
        Ok(Self { db })
    }

    /// Save a delivery receipt
    pub fn save_receipt(
        &self,
        message_id: &str,
        recipient_id: &str,
        receipt_type: ReceiptType,
    ) -> Result<String> {
        let mut conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let receipt_id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now().timestamp_millis();
        let receipt_type_str = receipt_type.to_string();
        let status_str = match receipt_type {
            ReceiptType::Delivered => "delivered",
            ReceiptType::Read => "read",
            ReceiptType::Failed => "failed",
        };

        let transaction = conn.transaction()?;
        transaction
            .execute(
                "INSERT OR REPLACE INTO delivery_receipts 
             (receipt_id, message_id, recipient_id, receipt_type, timestamp)
             VALUES (?1, ?2, ?3, ?4, ?5)",
                params![receipt_id, message_id, recipient_id, receipt_type_str, now],
            )
            .map_err(|e| anyhow!("Failed to save receipt: {}", e))?;
        transaction
            .execute(
                "UPDATE message_envelopes SET delivery_status = ?1, delivery_timestamp = ?2 
             WHERE message_id = ?3",
                params![status_str, now, message_id],
            )
            .map_err(|e| anyhow!("Failed to update message delivery status: {}", e))?;
        transaction.commit()?;

        log_audit("receipt_received", Some(message_id), "info").ok();
        Ok(receipt_id)
    }

    /// Get message status
    pub fn get_message_status(&self, message_id: &str) -> Result<Option<String>> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let status: Option<String> = conn
            .query_row(
                "SELECT delivery_status FROM message_envelopes WHERE message_id = ?1",
                params![message_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| anyhow!(e.to_string()))?;

        Ok(status)
    }

    /// Get conversation unread count
    pub fn get_unread_count(&self, conversation_id: &str, user_id: &str) -> Result<u32> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let count: u32 = conn
            .query_row(
                "SELECT COUNT(*) FROM message_envelopes 
                 WHERE conversation_id = ?1 
                 AND recipient_id = ?2 
                 AND delivery_status = 'delivered'",
                params![conversation_id, user_id],
                |row| row.get(0),
            )
            .map_err(|e| anyhow!(e.to_string()))?;

        Ok(count)
    }

    /// Mark messages as read
    pub fn mark_as_read(&self, conversation_id: &str, user_id: &str) -> Result<u32> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let now = Utc::now().timestamp_millis();

        let rows_updated = conn
            .execute(
                "UPDATE message_envelopes 
                 SET delivery_status = 'read', read_timestamp = ?1
                 WHERE conversation_id = ?2 
                 AND recipient_id = ?3 
                 AND delivery_status != 'read'",
                params![now, conversation_id, user_id],
            )
            .map_err(|e| anyhow!(e.to_string()))?;

        log_audit("messages_marked_read", Some(conversation_id), "info").ok();
        Ok(rows_updated as u32)
    }

    /// Get delivery receipts for a message
    pub fn get_receipts(&self, message_id: &str) -> Result<Vec<DeliveryReceiptInfo>> {
        let conn = self.db.lock().map_err(|e| anyhow!(e.to_string()))?;

        let mut stmt = conn
            .prepare(
                "SELECT recipient_id, receipt_type, timestamp 
                 FROM delivery_receipts 
                 WHERE message_id = ?1
                 ORDER BY timestamp ASC",
            )
            .map_err(|e| anyhow!(e.to_string()))?;

        let receipts = stmt
            .query_map(params![message_id], |row| {
                Ok(DeliveryReceiptInfo {
                    recipient_id: row.get(0)?,
                    receipt_type: row.get(1)?,
                    timestamp: row.get(2)?,
                })
            })
            .map_err(|e| anyhow!(e.to_string()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| anyhow!(e.to_string()))?;

        Ok(receipts)
    }
}

/// Delivery receipt information
#[derive(Debug, Clone)]
pub struct DeliveryReceiptInfo {
    pub recipient_id: String,
    pub receipt_type: String,
    pub timestamp: i64,
}

/// Retry strategy for failed messages
pub struct RetryStrategy {
    pub max_retries: u32,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
    pub backoff_multiplier: f64,
}

impl Default for RetryStrategy {
    fn default() -> Self {
        Self {
            max_retries: 5,
            initial_delay_ms: 1000, // 1 second
            max_delay_ms: 300000,   // 5 minutes
            backoff_multiplier: 2.0,
        }
    }
}

impl RetryStrategy {
    pub fn calculate_next_retry(&self, retry_count: u32) -> u64 {
        let delay = self.initial_delay_ms as f64 * self.backoff_multiplier.powi(retry_count as i32);
        std::cmp::min(delay as u64, self.max_delay_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_retry_strategy() {
        let strategy = RetryStrategy::default();

        assert_eq!(strategy.calculate_next_retry(0), 1000); // 1 second
        assert_eq!(strategy.calculate_next_retry(1), 2000); // 2 seconds
        assert_eq!(strategy.calculate_next_retry(2), 4000); // 4 seconds
        assert_eq!(strategy.calculate_next_retry(3), 8000); // 8 seconds
    }

    #[test]
    fn test_queue_stats() {
        let stats = QueueStats {
            pending: 5,
            sent: 10,
            failed: 2,
            total: 17,
        };

        assert_eq!(stats.total, 17);
        assert_eq!(stats.pending, 5);
    }

    #[test]
    fn test_offline_queue_round_trip_and_retry() {
        use rusqlite::Connection;
        use tempfile::NamedTempFile;

        let temp = NamedTempFile::new().unwrap();
        let conn = Connection::open(temp.path()).unwrap();
        conn.execute(
            "CREATE TABLE offline_queue (
                queue_id TEXT PRIMARY KEY,
                conversation_id TEXT NOT NULL,
                envelope_json BLOB NOT NULL,
                created_at INTEGER NOT NULL,
                retry_count INTEGER DEFAULT 0,
                last_retry_at INTEGER,
                next_retry_at INTEGER,
                status TEXT DEFAULT 'pending',
                error_message TEXT
            )",
            [],
        )
        .unwrap();

        let manager = OfflineMessageQueueManager::from_connection(conn);
        let envelope = MessageEnvelope::new(
            "sender-1".to_string(),
            "recipient-1".to_string(),
            "conversation-1".to_string(),
            vec![9, 8, 7],
            vec![1; 24],
            vec![2; 64],
            "session-1".to_string(),
        );

        let queue_id = manager
            .enqueue_message(&envelope, "conversation-1")
            .unwrap();
        let pending = manager.get_pending_messages("conversation-1").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0, queue_id);

        let retry_candidates = manager.get_retry_messages().unwrap();
        assert!(!retry_candidates.is_empty());
        assert_eq!(retry_candidates[0].1.message_id, envelope.message_id);
        assert_eq!(retry_candidates[0].2, 1);
        let (retry_count, status): (u32, String) = manager
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT retry_count, status FROM offline_queue WHERE queue_id = ?1",
                params![queue_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(retry_count, 1);
        assert_eq!(status, "pending");
        let first_delay_ms: i64 = manager
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT next_retry_at - last_retry_at FROM offline_queue WHERE queue_id = ?1",
                params![queue_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(first_delay_ms, 30_000);
        manager
            .db
            .lock()
            .unwrap()
            .execute(
                "UPDATE offline_queue SET next_retry_at = 0 WHERE queue_id = ?1",
                params![queue_id],
            )
            .unwrap();
        let second_attempt = manager.get_retry_messages().unwrap();
        assert_eq!(second_attempt[0].2, 2);
        let second_delay_ms: i64 = manager
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT next_retry_at - last_retry_at FROM offline_queue WHERE queue_id = ?1",
                params![queue_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(second_delay_ms, 60_000);

        manager.mark_as_sent(&queue_id, "message-123").unwrap();
        let stats = manager.get_queue_stats().unwrap();
        assert_eq!(stats.pending + stats.sent + stats.failed, stats.total);
        assert!(stats.total >= 1);
    }

    #[test]
    fn test_enqueue_fails_when_outbox_schema_is_unavailable() {
        use rusqlite::Connection;

        let conn = Connection::open_in_memory().unwrap();
        conn.execute("CREATE TABLE offline_queue (queue_id TEXT PRIMARY KEY)", [])
            .unwrap();
        let manager = OfflineMessageQueueManager::from_connection(conn);
        let envelope = MessageEnvelope::new(
            "sender-1".to_string(),
            "recipient-1".to_string(),
            "conversation-1".to_string(),
            vec![9, 8, 7],
            vec![1; 24],
            vec![2; 64],
            "session-1".to_string(),
        );

        assert!(manager
            .enqueue_message(&envelope, "conversation-1")
            .is_err());
    }
}
