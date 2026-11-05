// Phase 3: Rich Messaging Features
// File: rust/src/phase3.rs
//
// Implements:
// 1. Media Attachments (images, videos, files, audio)
// 2. Groups & Group Encryption
// 3. Read Receipts (extended)
// 4. Voice Notes
// 5. Reactions & Replies
// 6. Disappearing Messages

use serde::{Deserialize, Serialize};
use std::fmt;

// ============================================================================
// 1. MEDIA ATTACHMENTS
// ============================================================================

/// Media Attachment Types — surpasses WhatsApp+Telegram: adds sticker/gif
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum MediaType {
    #[serde(rename = "image")]
    Image,
    #[serde(rename = "video")]
    Video,
    #[serde(rename = "audio")]
    Audio,
    #[serde(rename = "file")]
    File,
    #[serde(rename = "voice_note")]
    VoiceNote,
    #[serde(rename = "sticker")]
    Sticker,
    #[serde(rename = "gif")]
    Gif,
}

impl fmt::Display for MediaType {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            MediaType::Image => write!(f, "image"),
            MediaType::Video => write!(f, "video"),
            MediaType::Audio => write!(f, "audio"),
            MediaType::File => write!(f, "file"),
            MediaType::VoiceNote => write!(f, "voice_note"),
            MediaType::Sticker => write!(f, "sticker"),
            MediaType::Gif => write!(f, "gif"),
        }
    }
}

pub struct NewMediaAttachment {
    pub message_id: String,
    pub conversation_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub media_type: MediaType,
    pub file_name: String,
    pub mime_type: String,
    pub file_size_bytes: u64,
}

/// Media Attachment - Encrypted file attachment
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MediaAttachment {
    pub media_id: String,   // UUID v4
    pub message_id: String, // Parent message
    pub conversation_id: String,
    pub sender_id: String,
    pub recipient_id: String,

    // Media Metadata
    pub media_type: MediaType,
    pub file_name: String,
    pub mime_type: String,        // "image/jpeg", "video/mp4", etc.
    pub file_size_bytes: u64,     // Unencrypted size
    pub duration_ms: Option<u32>, // For video/audio

    // Encrypted Content
    pub encrypted_data: Vec<u8>, // XChaCha20-Poly1305 encrypted
    pub nonce: Vec<u8>,          // 24 bytes
    pub signature: Vec<u8>,      // Ed25519 signature (64 bytes)

    // Delivery
    pub download_url: Option<String>, // P2P DHT or relay URL
    pub status: String,               // "pending", "uploaded", "delivered", "failed"
    pub created_at: i64,
    pub delivered_at: Option<i64>,

    // Optional
    pub thumbnail: Option<Vec<u8>>, // Encrypted thumbnail
    pub width: Option<u32>,         // For images/video
    pub height: Option<u32>,
}

impl MediaAttachment {
    pub fn new(input: NewMediaAttachment) -> Self {
        let NewMediaAttachment {
            message_id,
            conversation_id,
            sender_id,
            recipient_id,
            media_type,
            file_name,
            mime_type,
            file_size_bytes,
        } = input;
        Self {
            media_id: uuid::Uuid::new_v4().to_string(),
            message_id,
            conversation_id,
            sender_id,
            recipient_id,
            media_type,
            file_name,
            mime_type,
            file_size_bytes,
            duration_ms: None,
            encrypted_data: Vec::new(),
            nonce: Vec::new(),
            signature: Vec::new(),
            download_url: None,
            status: "pending".to_string(),
            created_at: chrono::Utc::now().timestamp_millis(),
            delivered_at: None,
            thumbnail: None,
            width: None,
            height: None,
        }
    }

    /// Validate media attachment
    pub fn validate(&self) -> Result<(), String> {
        if self.file_name.is_empty() {
            return Err("File name cannot be empty".to_string());
        }
        if self.file_size_bytes == 0 || self.file_size_bytes > 500 * 1024 * 1024 {
            // 500MB limit
            return Err("File size must be between 1 byte and 500MB".to_string());
        }
        if self.nonce.len() != 24 {
            return Err("Nonce must be 24 bytes".to_string());
        }
        if self.signature.len() != 64 {
            return Err("Signature must be 64 bytes".to_string());
        }
        Ok(())
    }
}

/// Media Progress Tracker
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MediaProgress {
    pub media_id: String,
    pub bytes_sent: u64,
    pub total_bytes: u64,
    pub percentage: u8, // 0-100
    pub status: String, // "uploading", "downloaded", "paused", "failed"
    pub updated_at: i64,
}

impl MediaProgress {
    pub fn new(media_id: String, total_bytes: u64) -> Self {
        Self {
            media_id,
            bytes_sent: 0,
            total_bytes,
            percentage: 0,
            status: "uploading".to_string(),
            updated_at: chrono::Utc::now().timestamp_millis(),
        }
    }

    pub fn update(&mut self, bytes_sent: u64) {
        self.bytes_sent = bytes_sent;
        self.percentage = ((bytes_sent as f64 / self.total_bytes as f64) * 100.0) as u8;
        self.updated_at = chrono::Utc::now().timestamp_millis();
    }
}

// ============================================================================
// 2. GROUPS & GROUP ENCRYPTION
// ============================================================================

/// Group - Multi-peer conversation
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Group {
    pub group_id: String, // UUID v4
    pub group_name: String,
    pub description: Option<String>,
    pub owner_id: String,        // Creator's user_id
    pub avatar: Option<Vec<u8>>, // Encrypted image

    // Group State
    pub member_count: u32,
    pub created_at: i64,
    pub updated_at: i64,
    pub is_active: bool,

    // Encryption
    pub group_key_id: String,    // Current group key version
    pub group_key_rotation: i64, // Next rotation time
}

impl Group {
    pub fn new(group_name: String, owner_id: String) -> Self {
        Self {
            group_id: uuid::Uuid::new_v4().to_string(),
            group_name,
            description: None,
            owner_id,
            avatar: None,
            member_count: 1,
            created_at: chrono::Utc::now().timestamp_millis(),
            updated_at: chrono::Utc::now().timestamp_millis(),
            is_active: true,
            group_key_id: uuid::Uuid::new_v4().to_string(),
            group_key_rotation: chrono::Utc::now().timestamp_millis() + (7 * 24 * 3600 * 1000), // 7 days
        }
    }
}

/// Group Member
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GroupMember {
    pub member_id: String, // UUID v4
    pub group_id: String,
    pub user_id: String, // ed25519 public key
    pub display_name: String,
    pub role: GroupRole, // owner, admin, member
    pub joined_at: i64,
    pub last_seen: i64,
    pub is_active: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum GroupRole {
    #[serde(rename = "owner")]
    Owner,
    #[serde(rename = "admin")]
    Admin,
    #[serde(rename = "member")]
    Member,
}

impl fmt::Display for GroupRole {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            GroupRole::Owner => write!(f, "owner"),
            GroupRole::Admin => write!(f, "admin"),
            GroupRole::Member => write!(f, "member"),
        }
    }
}

/// Group Key - Symmetric key for group message encryption
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GroupKey {
    pub group_key_id: String,
    pub group_id: String,
    pub key_material: Vec<u8>, // 32 bytes, encrypted in DB
    pub version: u32,          // Incremented on rotation
    pub created_at: i64,
    pub expires_at: i64,
    pub creator_id: String,
}

impl GroupKey {
    pub fn new(group_id: String, creator_id: String) -> Self {
        Self {
            group_key_id: uuid::Uuid::new_v4().to_string(),
            group_id,
            key_material: Vec::new(),
            version: 1,
            created_at: chrono::Utc::now().timestamp_millis(),
            expires_at: chrono::Utc::now().timestamp_millis() + (30 * 24 * 3600 * 1000), // 30 days
            creator_id,
        }
    }

    pub fn is_expired(&self) -> bool {
        chrono::Utc::now().timestamp_millis() > self.expires_at
    }
}

/// Group Message - Message sent to group
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GroupMessage {
    pub message_id: String,
    pub group_id: String,
    pub sender_id: String,
    pub content: String,
    pub timestamp: i64,
    pub sequence_number: u64,

    // Encryption
    pub group_key_id: String,
    pub encrypted_payload: Vec<u8>,
    pub nonce: Vec<u8>,
    pub signature: Vec<u8>,

    // Delivery
    pub delivery_count: u32, // How many members received
    pub status: String,
}

// ============================================================================
// 3. READ RECEIPTS (Extended)
// ============================================================================

/// Read Receipt - Extended from Phase 2
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ReadReceipt {
    pub receipt_id: String,
    pub message_id: String,
    pub recipient_id: String,
    pub receipt_type: ReceiptType,
    pub timestamp: i64,
    pub device_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ReceiptType {
    #[serde(rename = "sent")]
    Sent,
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
            ReceiptType::Sent => write!(f, "sent"),
            ReceiptType::Delivered => write!(f, "delivered"),
            ReceiptType::Read => write!(f, "read"),
            ReceiptType::Failed => write!(f, "failed"),
        }
    }
}

// ============================================================================
// 4. VOICE NOTES & REACTIONS
// ============================================================================

/// Reaction - Emoji reaction to a message
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Reaction {
    pub reaction_id: String,
    pub message_id: String,
    pub user_id: String,
    pub emoji: String, // Single emoji or emoji code
    pub timestamp: i64,
}

impl Reaction {
    pub fn new(message_id: String, user_id: String, emoji: String) -> Self {
        Self {
            reaction_id: uuid::Uuid::new_v4().to_string(),
            message_id,
            user_id,
            emoji,
            timestamp: chrono::Utc::now().timestamp_millis(),
        }
    }
}

/// Reply - Quote/reply to another message
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Reply {
    pub reply_id: String,
    pub message_id: String,            // The new message
    pub replied_to_message_id: String, // The quoted message
    pub replied_to_sender: String,
    pub replied_to_content_preview: String, // First 100 chars
    pub timestamp: i64,
}

impl Reply {
    pub fn new(
        message_id: String,
        replied_to_message_id: String,
        replied_to_sender: String,
        replied_to_content_preview: String,
    ) -> Self {
        Self {
            reply_id: uuid::Uuid::new_v4().to_string(),
            message_id,
            replied_to_message_id,
            replied_to_sender,
            replied_to_content_preview,
            timestamp: chrono::Utc::now().timestamp_millis(),
        }
    }
}

// ============================================================================
// 5. DISAPPEARING MESSAGES
// ============================================================================

/// Message Timer - Self-destructing message configuration
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum MessageTimer {
    #[serde(rename = "off")]
    Off, // No expiration
    #[serde(rename = "15s")]
    FifteenSeconds,
    #[serde(rename = "1m")]
    OneMinute,
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "1h")]
    OneHour,
    #[serde(rename = "1d")]
    OneDay,
}

impl MessageTimer {
    pub fn to_milliseconds(&self) -> u64 {
        match self {
            MessageTimer::Off => u64::MAX,
            MessageTimer::FifteenSeconds => 15 * 1000,
            MessageTimer::OneMinute => 60 * 1000,
            MessageTimer::FiveMinutes => 5 * 60 * 1000,
            MessageTimer::OneHour => 60 * 60 * 1000,
            MessageTimer::OneDay => 24 * 60 * 60 * 1000,
        }
    }

    pub fn is_expired(&self, created_at: i64) -> bool {
        let now = chrono::Utc::now().timestamp_millis();
        let ttl = self.to_milliseconds();
        (now - created_at) as u64 > ttl
    }
}

/// Disappearing Message - Message that deletes itself
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DisappearingMessage {
    pub message_id: String,
    pub conversation_id: String,
    pub timer: MessageTimer,
    pub created_at: i64,
    pub expires_at: i64,
    pub is_viewed: bool,
    pub viewed_at: Option<i64>,
    pub deleted_at: Option<i64>,
}

impl DisappearingMessage {
    pub fn new(message_id: String, conversation_id: String, timer: MessageTimer) -> Self {
        let now = chrono::Utc::now().timestamp_millis();
        let ttl = timer.to_milliseconds() as i64;
        Self {
            message_id,
            conversation_id,
            timer: timer.clone(),
            created_at: now,
            expires_at: now + ttl,
            is_viewed: false,
            viewed_at: None,
            deleted_at: None,
        }
    }

    pub fn should_delete(&self) -> bool {
        chrono::Utc::now().timestamp_millis() > self.expires_at
    }

    pub fn mark_viewed(&mut self) {
        self.is_viewed = true;
        self.viewed_at = Some(chrono::Utc::now().timestamp_millis());
    }
}

// ============================================================================
// 6. TYPING INDICATORS
// ============================================================================

/// Typing Indicator - User is typing
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TypingIndicator {
    pub indicator_id: String,
    pub conversation_id: String,
    pub user_id: String,
    pub started_at: i64,
    pub expires_at: i64,
}

impl TypingIndicator {
    pub fn new(conversation_id: String, user_id: String) -> Self {
        let now = chrono::Utc::now().timestamp_millis();
        Self {
            indicator_id: uuid::Uuid::new_v4().to_string(),
            conversation_id,
            user_id,
            started_at: now,
            expires_at: now + 3000, // 3 seconds
        }
    }

    pub fn is_expired(&self) -> bool {
        chrono::Utc::now().timestamp_millis() > self.expires_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_media_attachment_creation() {
        let media = MediaAttachment::new(NewMediaAttachment {
            message_id: "msg-123".to_string(),
            conversation_id: "conv-456".to_string(),
            sender_id: "sender".to_string(),
            recipient_id: "recipient".to_string(),
            media_type: MediaType::Image,
            file_name: "photo.jpg".to_string(),
            mime_type: "image/jpeg".to_string(),
            file_size_bytes: 1024 * 1024,
        });

        assert_eq!(media.file_name, "photo.jpg");
        assert_eq!(media.media_type, MediaType::Image);
        assert_eq!(media.status, "pending");
    }

    #[test]
    fn test_media_attachment_validation() {
        let mut media = MediaAttachment::new(NewMediaAttachment {
            message_id: "msg-123".to_string(),
            conversation_id: "conv-456".to_string(),
            sender_id: "sender".to_string(),
            recipient_id: "recipient".to_string(),
            media_type: MediaType::Video,
            file_name: "video.mp4".to_string(),
            mime_type: "video/mp4".to_string(),
            file_size_bytes: 10 * 1024 * 1024,
        });

        media.nonce = vec![0; 24];
        media.signature = vec![0; 64];

        assert!(media.validate().is_ok());
    }

    #[test]
    fn test_group_creation() {
        let group = Group::new("My Group".to_string(), "owner-123".to_string());

        assert_eq!(group.group_name, "My Group");
        assert_eq!(group.owner_id, "owner-123");
        assert!(group.is_active);
        assert_eq!(group.member_count, 1);
    }

    #[test]
    fn test_message_timer_milliseconds() {
        assert_eq!(MessageTimer::FifteenSeconds.to_milliseconds(), 15 * 1000);
        assert_eq!(MessageTimer::OneMinute.to_milliseconds(), 60 * 1000);
        assert_eq!(MessageTimer::FiveMinutes.to_milliseconds(), 5 * 60 * 1000);
        assert_eq!(MessageTimer::OneHour.to_milliseconds(), 60 * 60 * 1000);
        assert_eq!(MessageTimer::OneDay.to_milliseconds(), 24 * 60 * 60 * 1000);
    }

    #[test]
    fn test_disappearing_message_creation() {
        let msg = DisappearingMessage::new(
            "msg-123".to_string(),
            "conv-456".to_string(),
            MessageTimer::FiveMinutes,
        );

        assert!(!msg.is_viewed);
        assert!(!msg.should_delete());
    }

    #[test]
    fn test_reaction_creation() {
        let reaction = Reaction::new(
            "msg-123".to_string(),
            "user-456".to_string(),
            "👍".to_string(),
        );

        assert_eq!(reaction.emoji, "👍");
        assert_eq!(reaction.message_id, "msg-123");
    }

    #[test]
    fn test_group_member_creation() {
        let member = GroupMember {
            member_id: uuid::Uuid::new_v4().to_string(),
            group_id: "group-123".to_string(),
            user_id: "user-456".to_string(),
            display_name: "John".to_string(),
            role: GroupRole::Member,
            joined_at: chrono::Utc::now().timestamp_millis(),
            last_seen: chrono::Utc::now().timestamp_millis(),
            is_active: true,
        };

        assert_eq!(member.role, GroupRole::Member);
        assert!(member.is_active);
    }

    #[test]
    fn test_typing_indicator_expiry() {
        let indicator = TypingIndicator::new("conv-123".to_string(), "user-456".to_string());

        assert!(!indicator.is_expired()); // Just created, not expired yet
    }
}
