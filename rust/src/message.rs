// Phase 2: Message Envelope & Structures
// File: rust/src/message.rs

use serde::{Deserialize, Serialize};
use std::fmt;

/// Message Envelope - The atomic unit of messaging
/// Contains encrypted payload, signatures, and metadata
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MessageEnvelope {
    // Core Identification
    pub message_id: String,      // UUID v4
    pub sender_id: String,       // Sender's ed25519 public key (base64)
    pub recipient_id: String,    // Recipient's ed25519 public key (base64)
    pub conversation_id: String, // Conversation/group ID
    pub timestamp: i64,          // milliseconds since epoch
    pub sequence_number: u64,    // Per-conversation counter

    // Encrypted Content
    pub encrypted_payload: Vec<u8>, // XChaCha20-Poly1305 ciphertext
    pub nonce: Vec<u8>,             // 24-byte XChaCha20 nonce

    // Session Management
    pub session_key_id: String,       // Reference to session key version
    pub dh_ephemeral_public: Vec<u8>, // X25519 ephemeral for PFS (optional)

    // Integrity & Authenticity
    pub signature: Vec<u8>, // Ed25519 signature (64 bytes)

    // Delivery Tracking
    pub delivery_status: String, // "pending", "sent", "delivered", "read", "failed"
    pub delivery_timestamp: Option<i64>, // When recipient received
    pub read_timestamp: Option<i64>, // When recipient read

    // Optional Metadata
    pub mime_type: Option<String>, // "text/plain", "application/json", etc.
    pub size_bytes: u32,           // Unencrypted content size

    // Conversation Context
    pub reply_to_message_id: Option<String>, // For threading
}

impl MessageEnvelope {
    /// Create a new message envelope
    pub fn new(
        sender_id: String,
        recipient_id: String,
        conversation_id: String,
        encrypted_payload: Vec<u8>,
        nonce: Vec<u8>,
        signature: Vec<u8>,
        session_key_id: String,
    ) -> Self {
        Self {
            message_id: uuid::Uuid::new_v4().to_string(),
            sender_id,
            recipient_id,
            conversation_id,
            timestamp: chrono::Utc::now().timestamp_millis(),
            sequence_number: 0,
            encrypted_payload,
            nonce,
            session_key_id,
            dh_ephemeral_public: Vec::new(),
            signature,
            delivery_status: "pending".to_string(),
            delivery_timestamp: None,
            read_timestamp: None,
            mime_type: Some("text/plain".to_string()),
            size_bytes: 0,
            reply_to_message_id: None,
        }
    }

    /// Check only the signature byte length; cryptographic verification is protocol-specific.
    pub fn has_valid_signature_length(&self) -> bool {
        // Ed25519 signatures are exactly 64 bytes
        self.signature.len() == 64
    }

    /// Check if message is recent (not replayed)
    pub fn is_recent(&self, max_age_seconds: i64) -> bool {
        let now = chrono::Utc::now().timestamp_millis();
        let age_ms = now - self.timestamp;
        age_ms >= 0 && age_ms <= (max_age_seconds * 1000)
    }

    /// Serialize for storage
    pub fn to_bytes(&self) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        Ok(serde_json::to_vec(self)?)
    }

    /// Deserialize from storage
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(serde_json::from_slice(bytes)?)
    }
}

/// Session Key - Manages encryption keys for a peer-to-peer conversation
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionKey {
    pub session_id: String, // Unique per sender-recipient pair
    pub sender_id: String,
    pub recipient_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub rotated_at: Option<i64>,

    // Encrypted keys (stored encrypted in DB)
    pub root_key: Vec<u8>,  // 32 bytes
    pub chain_key: Vec<u8>, // 32 bytes

    // Metadata
    pub status: String,     // "active", "rotated", "expired"
    pub message_count: u64, // Messages sent with this key
}

impl SessionKey {
    pub fn new(sender_id: String, recipient_id: String) -> Self {
        Self {
            session_id: uuid::Uuid::new_v4().to_string(),
            sender_id,
            recipient_id,
            created_at: chrono::Utc::now().timestamp_millis(),
            expires_at: chrono::Utc::now().timestamp_millis() + (24 * 3600 * 1000), // 24 hours
            rotated_at: None,
            root_key: Vec::new(),
            chain_key: Vec::new(),
            status: "active".to_string(),
            message_count: 0,
        }
    }

    pub fn is_expired(&self) -> bool {
        chrono::Utc::now().timestamp_millis() > self.expires_at
    }

    pub fn is_active(&self) -> bool {
        self.status == "active" && !self.is_expired()
    }
}

/// Message Key History - For forward secrecy recovery
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MessageKeyEntry {
    pub key_id: String,
    pub session_id: String,
    pub sequence: u64,
    pub key: Vec<u8>, // 32 bytes, encrypted in DB
    pub created_at: i64,
    pub used_count: u32,
}

/// Delivery Receipt - Acknowledgment of message delivery
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DeliveryReceipt {
    pub receipt_id: String,
    pub message_id: String,
    pub recipient_id: String,
    pub receipt_type: ReceiptType,
    pub timestamp: i64,
    pub device_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ReceiptType {
    #[serde(rename = "delivered")]
    Delivered,
    #[serde(rename = "read")]
    Read,
    #[serde(rename = "failed")]
    Failed,
}

impl fmt::Display for ReceiptType {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ReceiptType::Delivered => write!(f, "delivered"),
            ReceiptType::Read => write!(f, "read"),
            ReceiptType::Failed => write!(f, "failed"),
        }
    }
}

/// Message Status
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum MessageStatus {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "sent")]
    Sent,
    #[serde(rename = "delivered")]
    Delivered,
    #[serde(rename = "read")]
    Read,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "retracted")]
    Retracted,
}

impl fmt::Display for MessageStatus {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            MessageStatus::Pending => write!(f, "pending"),
            MessageStatus::Sent => write!(f, "sent"),
            MessageStatus::Delivered => write!(f, "delivered"),
            MessageStatus::Read => write!(f, "read"),
            MessageStatus::Failed => write!(f, "failed"),
            MessageStatus::Retracted => write!(f, "retracted"),
        }
    }
}

/// Plain message payload (before encryption)
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MessagePayload {
    pub message_type: String, // "text", "file", "image", "voice", "status"
    pub content: String,      // Text or serialized data
    pub sender_display_name: Option<String>,
    pub metadata: serde_json::Value,
}

impl MessagePayload {
    pub fn text(content: String) -> Self {
        Self {
            message_type: "text".to_string(),
            content,
            sender_display_name: None,
            metadata: serde_json::json!({}),
        }
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        Ok(serde_json::to_vec(self)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Box<dyn std::error::Error>> {
        Ok(serde_json::from_slice(bytes)?)
    }
}

/// Offline Queue Entry - For messages queued when offline
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct OfflineQueueEntry {
    pub queue_id: String,
    pub message_id: String,
    pub conversation_id: String,
    pub envelope: MessageEnvelope,
    pub created_at: i64,
    pub retry_count: u32,
    pub last_retry_at: Option<i64>,
    pub next_retry_at: i64,
    pub status: String, // "pending", "sent", "failed"
    pub error_message: Option<String>,
}

impl OfflineQueueEntry {
    pub fn new(message_id: String, conversation_id: String, envelope: MessageEnvelope) -> Self {
        let now = chrono::Utc::now().timestamp_millis();
        Self {
            queue_id: uuid::Uuid::new_v4().to_string(),
            message_id,
            conversation_id,
            envelope,
            created_at: now,
            retry_count: 0,
            last_retry_at: None,
            next_retry_at: now,
            status: "pending".to_string(),
            error_message: None,
        }
    }

    pub fn should_retry(&self, max_retries: u32) -> bool {
        self.retry_count < max_retries
            && self.status == "pending"
            && chrono::Utc::now().timestamp_millis() >= self.next_retry_at
    }
}

/// Conversation metadata
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Conversation {
    pub conversation_id: String,
    pub conversation_type: String, // "1v1", "group", "channel"
    pub name: Option<String>,
    pub description: Option<String>,
    pub participants: Vec<String>, // User IDs
    pub creator_id: String,
    pub current_session_id: Option<String>,
    pub last_message_id: Option<String>,
    pub last_message_at: Option<i64>,
    pub unread_count: u32,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub notification_level: String, // "all", "mentions", "none"
    pub encryption_level: String,   // "e2e"
    pub created_at: i64,
    pub updated_at: Option<i64>,
}

impl Conversation {
    pub fn new(conversation_type: String, creator_id: String) -> Self {
        Self {
            conversation_id: uuid::Uuid::new_v4().to_string(),
            conversation_type,
            name: None,
            description: None,
            participants: vec![creator_id.clone()],
            creator_id,
            current_session_id: None,
            last_message_id: None,
            last_message_at: None,
            unread_count: 0,
            is_pinned: false,
            is_muted: false,
            notification_level: "all".to_string(),
            encryption_level: "e2e".to_string(),
            created_at: chrono::Utc::now().timestamp_millis(),
            updated_at: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_message_envelope_creation() {
        let envelope = MessageEnvelope::new(
            "sender123".to_string(),
            "recipient456".to_string(),
            "conv789".to_string(),
            vec![1, 2, 3, 4],
            vec![0; 24],
            vec![0; 64],
            "key_v1".to_string(),
        );

        assert_eq!(envelope.sender_id, "sender123");
        assert_eq!(envelope.recipient_id, "recipient456");
        assert_eq!(envelope.delivery_status, "pending");
        assert!(envelope.has_valid_signature_length());
    }

    #[test]
    fn test_session_key_expiry() {
        let mut key = SessionKey::new("sender".to_string(), "recipient".to_string());
        key.expires_at = chrono::Utc::now().timestamp_millis() - 1000; // Expired

        assert!(key.is_expired());
        assert!(!key.is_active());
    }

    #[test]
    fn test_message_payload_serialization() {
        let payload = MessagePayload::text("Hello World".to_string());
        let bytes = payload.to_bytes().unwrap();
        let restored = MessagePayload::from_bytes(&bytes).unwrap();

        assert_eq!(restored.content, "Hello World");
        assert_eq!(restored.message_type, "text");
    }

    #[test]
    fn test_offline_queue_retry() {
        let envelope = MessageEnvelope::new(
            "sender".to_string(),
            "recipient".to_string(),
            "conv".to_string(),
            vec![],
            vec![],
            vec![],
            "key".to_string(),
        );

        let entry = OfflineQueueEntry::new("msg1".to_string(), "conv".to_string(), envelope);

        assert_eq!(entry.status, "pending");
        assert_eq!(entry.retry_count, 0);
        assert!(entry.should_retry(5));
    }
}
