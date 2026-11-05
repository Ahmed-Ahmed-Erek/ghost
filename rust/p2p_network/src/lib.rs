pub mod behaviour;
pub mod config;
pub mod discovery;
pub mod events;
pub mod kt_anchors;
pub mod kt_gossip;
pub mod mailbox;
pub mod node;
pub mod protocol;

// Re-exports
pub use behaviour::GhostBehaviour;
pub use config::P2PConfig;
pub use discovery::DiscoveryManager;
pub use events::NetworkEvent;
pub use events::NetworkEvent::KtMirrorDiverged;
pub use kt_anchors::{is_anchored, lookup_anchor, Anchor, ANCHORS};
pub use kt_gossip::{handle_sth_event, KtGossipError, KtStore, KT_GOSSIP_TOPIC};
pub use mailbox::{
    derive_mailbox_slot, derive_mailbox_slot_default, derive_mailbox_slots_window,
    BlindDeletionReceipt, MailboxError, MailboxStore, SealedEnvelope, MAX_AGGREGATE_BYTES,
    MAX_ENVELOPE_BYTES, MAX_TTL_SECS,
};
pub use node::{P2PCommand, P2PNode};
pub use protocol::{
    decode_kt_envelope, encode_kt_envelope, KtSthEnvelope, MessageEnvelope, StoredSth,
    MAX_KT_STH_FRAME_BYTES, MAX_MIRROR_ID_BYTES,
};
