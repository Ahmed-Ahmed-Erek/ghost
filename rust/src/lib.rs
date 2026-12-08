#![allow(unexpected_cfgs)]

/// Returns the current Unix timestamp in milliseconds without a timezone dependency.
pub(crate) fn unix_timestamp_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

mod frb_generated; /* AUTO INJECTED BY flutter_rust_bridge. This line may not be accurate, and you can change it according to your needs. */

pub mod api;
pub mod backup;
#[cfg(test)]
mod backup_tests;
pub mod bot_api;
pub mod crypto;
pub mod db;
pub mod dedup;
pub mod ffi;
pub mod kt_store;
pub mod mailbox_relay;
pub mod message;
pub mod messaging;
pub mod mls_provider;
pub mod network;
pub mod payments;
pub mod phase3;
pub mod protocol;
pub mod sealed_sender;
pub mod session;
pub mod sync;
pub use ghost_telemetry as telemetry;

pub use crypto::IdentityKeypair;
pub use message::{DeliveryReceipt, MessageEnvelope, MessageStatus, SessionKey};
pub use network::GhostNode;
pub use phase3::{
    DisappearingMessage, Group, GroupKey, GroupMember, GroupMessage, GroupRole, MediaAttachment,
    MediaType, MessageTimer, Reaction, ReadReceipt, ReceiptType, Reply, TypingIndicator,
};
pub use protocol::{
    GroupCommitPacket, MessagePacket, PacketType, RotationAckPacket, RotationProposePacket,
    SessionAckPacket, SessionInitPacket,
};
pub use session::SessionState;
