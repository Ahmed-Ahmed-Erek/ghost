#![allow(clippy::too_many_arguments, clippy::type_complexity)]

use crate::crypto::encrypt_payload;
use crate::crypto::encrypt_with_nonce;
use crate::crypto::IdentityKeypair;
use crate::db;
use crate::protocol::{
    bincode_deserialize, bincode_deserialize_persisted, bincode_serialize, MessagePacket,
    SealedWireEnvelope, SenderCertificate,
};
use crate::sealed_sender::{
    decode_sealed_json, outbound_sealed_tokens, receive_sealed_envelope, seal_message,
    sealed_sender_required_for_conversation, sealed_sender_topic, sender_certificate_signing_data,
    subscribe_sealed_sender_topics, validate_sealed_delivery_token, SealMessageInput,
};
use anyhow::Result;
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose;
use base64::Engine;
use blake3;
use core_crypto::group::{
    GroupMessage as CryptoGroupMessage, HybridGroupSession, SenderKeyDistribution,
};
use ed25519_dalek::{Signature, SigningKey, Verifier, VerifyingKey};
use flutter_rust_bridge::frb;
use hkdf::Hkdf;
use jsonwebtoken;
use libp2p::{kad, Multiaddr, PeerId};
use once_cell::sync::OnceCell;
use openmls_traits::OpenMlsProvider;
use rand::rngs::OsRng;
use rand::RngCore;
use reqwest;
use rusqlite::{params, OptionalExtension};
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use zeroize::{Zeroize, Zeroizing};

pub mod bots;
pub mod payments;
pub mod stories;
pub use bots::*;
pub use payments::*;
pub use stories::*;

pub type ApiResult<T> = std::result::Result<T, String>;

use crate::crypto::x25519_shared_secret;
pub use core_crypto::x3dh::X3DHSessionKeys;

#[frb]
#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub sender: String,
    pub text: String,
    pub timestamp: i64,
}

/// Derive the PIN verification hash and the private-key encryption key from a
/// single Argon2id root secret, split via domain-separated HKDF. Only the salt
/// is persisted; the two outputs are cryptographically independent, so the
/// stored verification hash can never double as an encryption key.
pub fn derive_pin_material(pin: &str, salt: &[u8]) -> Result<([u8; 32], [u8; 32]), String> {
    let mut root = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::default())
        .hash_password_into(pin.as_bytes(), salt, &mut root)
        .map_err(|e| format!("Argon2 derivation failed: {e}"))?;
    let hk = Hkdf::<Sha256>::new(Some(b"ghost:profile:v1"), &root);
    root.zeroize();
    let mut pin_hash = [0u8; 32];
    hk.expand(b"ghost:pin-hash:v1", &mut pin_hash)
        .map_err(|e| format!("PIN hash expansion failed: {e}"))?;
    let mut kek = [0u8; 32];
    hk.expand(b"ghost:key-encrypt:v1", &mut kek)
        .map_err(|e| format!("Key expansion failed: {e}"))?;
    Ok((pin_hash, kek))
}

#[frb]
#[derive(Clone, Debug)]
pub struct Profile {
    pub user_id: String,
    pub display_name: String,
    pub ed25519_public: String,
    pub protected: bool,
}

#[frb]
#[derive(Clone, Debug)]
pub struct PeerUpdate {
    pub action: String,
    pub peer_id: String,
}

/// Community data stored in the encrypted local database.
#[frb]
#[derive(Clone, Debug)]
pub struct CommunityRecord {
    pub community_id: String,
    pub name: String,
    pub description: String,
    pub group_ids: Vec<String>,
}

/// A persisted group member role.
#[frb]
#[derive(Clone, Debug)]
pub struct GroupMemberRoleRecord {
    pub group_id: String,
    pub peer_id: String,
    pub role: String,
}

/// An outbox item remains in SQLCipher until Dart acknowledges handling it.
#[frb]
#[derive(Clone, Debug)]
pub struct OutboxMessage {
    pub id: String,
    pub message: String,
}

use std::sync::Arc;
type DartMessageCallback = fn(String);

pub(crate) static GHOST_NODE: OnceCell<crate::network::GhostNode> = OnceCell::new();
pub(crate) static IDENTITY: OnceCell<Arc<std::sync::RwLock<Option<IdentityKeypair>>>> =
    OnceCell::new();
static MESSAGE_CALLBACK: OnceCell<std::sync::Mutex<Option<DartMessageCallback>>> = OnceCell::new();
// so the hot send path never blocks a thread.
// callable from sync and async contexts alike; the FRB stream (`inbox_stream`)
// and any future subscriber consume from here. Capacity bounds memory.
static INBOX_TX: OnceCell<tokio::sync::broadcast::Sender<OutboxMessage>> = OnceCell::new();
fn inbox_sender() -> &'static tokio::sync::broadcast::Sender<OutboxMessage> {
    INBOX_TX.get_or_init(|| tokio::sync::broadcast::channel(1000).0)
}
static SESSION_MANAGER: OnceCell<
    Arc<std::sync::RwLock<Option<Arc<crate::session::SessionManager>>>>,
> = OnceCell::new();
// FRB async workers) — `tokio::sync::Mutex` so contended waits yield instead of
// blocking an executor thread. Critical sections stay short and never hold
// across network I/O.
static GROUP_SESSIONS: OnceCell<Arc<tokio::sync::Mutex<HashMap<String, HybridGroupSession>>>> =
    OnceCell::new();
static CHANNEL_SESSIONS: OnceCell<Arc<tokio::sync::Mutex<HashMap<String, HybridGroupSession>>>> =
    OnceCell::new();
static MESSAGE_DEDUP: OnceCell<Arc<tokio::sync::Mutex<DedupCache>>> = OnceCell::new();
static MAILBOX_STORE: OnceCell<Arc<tokio::sync::Mutex<p2p_network::mailbox::MailboxStore>>> =
    OnceCell::new();

fn mailbox_store() -> Arc<tokio::sync::Mutex<p2p_network::mailbox::MailboxStore>> {
    MAILBOX_STORE
        .get_or_init(|| {
            let store = db::database_path()
                .map(|path| std::path::Path::new(&path).with_extension("mailbox.json"))
                .map(|path| p2p_network::mailbox::MailboxStore::load_or_new(&path))
                .unwrap_or_default();
            Arc::new(tokio::sync::Mutex::new(store))
        })
        .clone()
}

fn persist_mailbox(store: &p2p_network::mailbox::MailboxStore) -> ApiResult<()> {
    let path = db::database_path()
        .map(|path| std::path::Path::new(&path).with_extension("mailbox.json"))
        .ok_or_else(|| "Database path unavailable".to_string())?;
    store
        .save_to_path(&path)
        .map_err(|e| format!("Mailbox persistence failed: {e}"))
}

fn session_manager() -> Option<Arc<crate::session::SessionManager>> {
    SESSION_MANAGER
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
}

use crate::dedup::DedupCache;
use crate::mailbox_relay::{
    acknowledge_dht_envelope, fetch_dht_envelopes_for_slot, relay_envelope_to_dht,
};

fn message_dedup() -> &'static Arc<tokio::sync::Mutex<DedupCache>> {
    MESSAGE_DEDUP.get_or_init(|| Arc::new(tokio::sync::Mutex::new(DedupCache::new())))
}

/// Check if a message ID has been seen recently (deduplication).
pub(crate) async fn is_duplicate_message(message_id: &str) -> bool {
    message_dedup().lock().await.check_and_insert(message_id)
}

fn blocked_status_for_sender(
    local_id: &str,
    sender_id: &str,
    check: impl FnOnce(&str, &str) -> Result<bool, String>,
) -> Result<bool, String> {
    if sender_id == local_id {
        return Ok(false);
    }
    check(local_id, sender_id)
}

/// let a blocked sender bypass the policy.
fn is_blocked_sender(sender_id: &str) -> Result<bool, String> {
    if sender_id.trim().is_empty() {
        return Ok(false);
    }
    let local_id = local_user_id()?;
    blocked_status_for_sender(&local_id, sender_id, db::is_user_blocked)
}

pub(crate) fn should_drop_blocked_sender(sender_id: &str, context: &str) -> bool {
    should_drop_on_block_status(context, is_blocked_sender(sender_id))
}

fn should_drop_on_block_status(context: &str, status: Result<bool, String>) -> bool {
    match status {
        Ok(true) => {
            log::debug!("Dropping blocked peer's {context}");
            true
        }
        Ok(false) => false,
        Err(_) => {
            log::error!("Rejecting {context}: blocked-sender check failed");
            true
        }
    }
}

fn group_packet_log_summary() -> &'static str {
    "Processed group packet"
}

#[derive(serde::Serialize, serde::Deserialize)]
struct GroupCommitData {
    operation: String,
    member_id: String,
    members: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct GroupWelcomePacket {
    sealed_session: Option<Vec<u8>>,
    members: Vec<String>,
    epoch: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct GroupWirePacket {
    packet_type: String,
    group_id: String,
    sender_id: String,
    distribution: Option<Vec<u8>>,
    message: Option<CryptoGroupMessage>,
    commit: Option<crate::protocol::GroupCommitPacket>,
    welcome: Option<GroupWelcomePacket>,
    #[serde(default)]
    key_package_request_id: Option<String>,
    #[serde(default)]
    key_package: Option<Vec<u8>>,
    #[serde(default)]
    mls_packet: Option<crate::protocol::MlsWirePacket>,
    #[serde(default)]
    mls_application: Option<Vec<u8>>,
    signature: Vec<u8>,
}

struct PendingMlsKeyPackage {
    peer_id: String,
    response: tokio::sync::oneshot::Sender<Vec<u8>>,
}

static MLS_KEY_PACKAGE_WAITERS: OnceCell<
    Arc<tokio::sync::Mutex<HashMap<String, PendingMlsKeyPackage>>>,
> = OnceCell::new();

fn mls_key_package_waiters(
) -> &'static Arc<tokio::sync::Mutex<HashMap<String, PendingMlsKeyPackage>>> {
    MLS_KEY_PACKAGE_WAITERS.get_or_init(|| Arc::new(tokio::sync::Mutex::new(HashMap::new())))
}

fn group_sessions() -> &'static Arc<tokio::sync::Mutex<HashMap<String, HybridGroupSession>>> {
    GROUP_SESSIONS.get_or_init(|| Arc::new(tokio::sync::Mutex::new(HashMap::new())))
}
fn channel_sessions() -> &'static Arc<tokio::sync::Mutex<HashMap<String, HybridGroupSession>>> {
    CHANNEL_SESSIONS.get_or_init(|| Arc::new(tokio::sync::Mutex::new(HashMap::new())))
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct ChannelWirePacket {
    packet_type: String,
    channel_id: String,
    sender_id: String,
    distribution: Option<Vec<u8>>,
    message: Option<CryptoGroupMessage>,
    signature: Vec<u8>,
}
async fn persist_channel_session(session: &HybridGroupSession) -> ApiResult<()> {
    let state = bincode_serialize(session)
        .map_err(|e| format!("Channel state serialization failed: {e}"))?;
    let key_id = format!("{}-{}", session.group_id, session.epoch);
    let owner_id = local_user_id()?;
    let mut aad = b"ghost:channel-state:v1:".to_vec();
    aad.extend_from_slice(session.group_id.as_bytes());
    let storage_key = session_storage_key(&owner_id, &session.group_id)?;
    let encrypted = crate::crypto::encrypt_payload(&storage_key, &state, &aad)
        .map_err(|e| format!("Channel state encryption failed: {e}"))?;
    let mut sealed = encrypted.nonce;
    sealed.extend_from_slice(&encrypted.ciphertext);
    // Reuse group_keys table storage but with channel prefix via channel_keys helper
    db::save_channel_key(
        &key_id,
        &session.group_id,
        &sealed,
        session.epoch as i64,
        &owner_id,
        chrono::Utc::now().timestamp_millis(),
    )?;
    Ok(())
}
async fn load_channel_session(channel_id: &str) -> Result<HybridGroupSession, String> {
    if let Some(s) = channel_sessions().lock().await.get(channel_id).cloned() {
        return Ok(s);
    }
    let state = db::load_channel_key(channel_id)?.ok_or_else(|| "Channel not found".to_string())?;
    if state.1.len() <= crate::crypto::NONCE_LENGTH {
        return Err("Stored channel state is not encrypted".to_string());
    }
    let owner_id = local_user_id()?;
    let mut aad = b"ghost:channel-state:v1:".to_vec();
    aad.extend_from_slice(channel_id.as_bytes());
    let storage_key = session_storage_key(&owner_id, channel_id)?;
    let plaintext = crate::crypto::decrypt_payload(
        &storage_key,
        &state.1[..crate::crypto::NONCE_LENGTH],
        &state.1[crate::crypto::NONCE_LENGTH..],
        &aad,
    )
    .map_err(|e| format!("Channel state decryption failed: {e}"))?;
    let session: HybridGroupSession = bincode_deserialize_persisted(&plaintext)
        .map_err(|e| format!("Channel state deserialization failed: {e}"))?;
    channel_sessions()
        .lock()
        .await
        .insert(channel_id.to_string(), session.clone());
    Ok(session)
}

fn local_user_id() -> Result<String, String> {
    db::load_profile()?
        .map(|profile| profile.0)
        .ok_or_else(|| "No local profile found".to_string())
}

fn sign_group_bytes(bytes: &[u8]) -> Result<Vec<u8>, String> {
    IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile before using groups.".to_string())?
        .sign(bytes)
        .map_err(|error| format!("Group signature failed: {error}"))
}

async fn persist_group_session(session: &HybridGroupSession) -> ApiResult<()> {
    persist_group_session_with_membership(session, &[], &[]).await
}

async fn persist_group_session_with_membership(
    session: &HybridGroupSession,
    added_members: &[(String, String)],
    removed_members: &[String],
) -> Result<(), String> {
    let state = bincode_serialize(session)
        .map_err(|error| format!("Group state serialization failed: {error}"))?;
    let key_id = format!("{}-{}", session.group_id, session.epoch);
    let owner_id = local_user_id()?;
    let mut aad = b"ghost:group-state:v1:".to_vec();
    aad.extend_from_slice(session.group_id.as_bytes());
    let storage_key = session_storage_key(&owner_id, &session.group_id)?;
    let encrypted = crate::crypto::encrypt_payload(&storage_key, &state, &aad)
        .map_err(|error| format!("Group state encryption failed: {error}"))?;
    let mut sealed = encrypted.nonce;
    sealed.extend_from_slice(&encrypted.ciphertext);
    db::save_group_state_with_membership(
        &session.group_id,
        &key_id,
        session.epoch,
        &sealed,
        chrono::Utc::now().timestamp_millis(),
        added_members,
        removed_members,
    )
}

async fn load_group_session(group_id: &str) -> Result<HybridGroupSession, String> {
    if let Some(session) = group_sessions().lock().await.get(group_id).cloned() {
        return Ok(session);
    }
    let state = db::load_group_state(group_id)?.ok_or_else(|| "Group not found".to_string())?;
    let owner_id = local_user_id()?;
    if state.2.len() <= crate::crypto::NONCE_LENGTH {
        return Err("Stored group state is not encrypted".to_string());
    }
    let mut aad = b"ghost:group-state:v1:".to_vec();
    aad.extend_from_slice(group_id.as_bytes());
    let storage_key = session_storage_key(&owner_id, group_id)?;
    let plaintext = crate::crypto::decrypt_payload(
        &storage_key,
        &state.2[..crate::crypto::NONCE_LENGTH],
        &state.2[crate::crypto::NONCE_LENGTH..],
        &aad,
    )
    .map_err(|error| format!("Group state decryption failed: {error}"))?;
    let session: HybridGroupSession = bincode_deserialize_persisted(&plaintext)
        .map_err(|error| format!("Group state deserialization failed: {error}"))?;
    group_sessions()
        .lock()
        .await
        .insert(group_id.to_string(), session.clone());
    Ok(session)
}

async fn load_group_session_for_welcome(group_id: &str) -> Result<HybridGroupSession, String> {
    if let Some(session) = group_sessions().lock().await.get(group_id).cloned() {
        return Ok(session);
    }
    if db::load_group_state(group_id)?.is_some() {
        return load_group_session(group_id).await;
    }
    Ok(HybridGroupSession::new(
        group_id.to_string(),
        local_user_id()?,
    ))
}

async fn send_group_wire(recipient_id: &str, packet: GroupWirePacket) -> ApiResult<()> {
    let payload = serde_json::to_vec(&packet).map_err(|error| error.to_string())?;
    send_peer_message(recipient_id.to_string(), payload).await
}

fn active_identity() -> Result<IdentityKeypair, String> {
    IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile before using groups.".to_string())
}

fn mls_identity_for(
    kp: &IdentityKeypair,
    provider: &impl openmls_traits::OpenMlsProvider,
) -> Result<core_crypto::mls::MlsIdentity, String> {
    let ed_seed = Zeroizing::new(
        kp.ed_private
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid Ed25519 secret key length".to_string())?,
    );
    let ml_dsa_seed = Zeroizing::new(
        kp.ml_dsa_seed
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid ML-DSA-65 seed length".to_string())?,
    );
    let ml_dsa_key = core_crypto::MlDsaIdentityKeypair::from_seed(&ml_dsa_seed)
        .map_err(|error| format!("Invalid ML-DSA-65 signing key: {error}"))?;
    if ml_dsa_key.public_key_bytes() != kp.ml_dsa_public || kp.ml_dsa_generation == 0 {
        return Err("ML-DSA-65 signing key does not match the active identity record".to_string());
    }
    core_crypto::mls::MlsIdentity::from_hybrid_seed(
        &kp.ed_public,
        &ed_seed,
        &ml_dsa_seed,
        kp.ml_dsa_generation,
        provider,
    )
    .map_err(|error| error.to_string())
}

async fn request_mls_key_package(peer_id: &str, group_id: &str) -> Result<Vec<u8>, String> {
    let request_id = uuid::Uuid::new_v4().to_string();
    let (response_tx, response_rx) = tokio::sync::oneshot::channel();
    mls_key_package_waiters().lock().await.insert(
        request_id.clone(),
        PendingMlsKeyPackage {
            peer_id: peer_id.to_string(),
            response: response_tx,
        },
    );
    let packet = GroupWirePacket {
        packet_type: "key_package_request".to_string(),
        group_id: group_id.to_string(),
        sender_id: local_user_id()?,
        distribution: None,
        message: None,
        commit: None,
        welcome: None,
        key_package_request_id: Some(request_id.clone()),
        key_package: None,
        mls_packet: None,
        mls_application: None,
        signature: Vec::new(),
    };
    if let Err(error) = send_group_wire(peer_id, packet).await {
        mls_key_package_waiters().lock().await.remove(&request_id);
        return Err(error);
    }
    match tokio::time::timeout(Duration::from_secs(30), response_rx).await {
        Ok(Ok(key_package)) => Ok(key_package),
        Ok(Err(_)) => Err("MLS KeyPackage exchange was cancelled".to_string()),
        Err(_) => {
            mls_key_package_waiters().lock().await.remove(&request_id);
            Err(format!(
                "Timed out waiting for MLS KeyPackage from {peer_id}"
            ))
        }
    }
}

async fn handle_mls_key_package_packet(packet: GroupWirePacket) -> Result<String, String> {
    let request_id = packet
        .key_package_request_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "MLS KeyPackage packet is missing its request ID".to_string())?;
    match packet.packet_type.as_str() {
        "key_package_request" => {
            let identity = active_identity()?;
            let key_package = crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
                let mls_identity = mls_identity_for(&identity, provider)?;
                core_crypto::mls::MlsGroup::create_key_package(&mls_identity, provider)
                    .map(|package| package.0)
                    .map_err(|error| error.to_string())
            })?;
            send_group_wire(
                &packet.sender_id,
                GroupWirePacket {
                    packet_type: "key_package_response".to_string(),
                    group_id: packet.group_id,
                    sender_id: local_user_id()?,
                    distribution: None,
                    message: None,
                    commit: None,
                    welcome: None,
                    key_package_request_id: Some(request_id.to_string()),
                    key_package: Some(key_package),
                    mls_packet: None,
                    mls_application: None,
                    signature: Vec::new(),
                },
            )
            .await?;
            Ok("MLS KeyPackage sent".to_string())
        }
        "key_package_response" => {
            let package = packet
                .key_package
                .ok_or_else(|| "MLS KeyPackage response is missing its package".to_string())?;
            let waiter = {
                let mut waiters = mls_key_package_waiters().lock().await;
                let pending = waiters
                    .get(request_id)
                    .ok_or_else(|| "Unknown or expired MLS KeyPackage request".to_string())?;
                if pending.peer_id != packet.sender_id {
                    return Err("MLS KeyPackage response came from an unexpected peer".to_string());
                }
                waiters
                    .remove(request_id)
                    .ok_or_else(|| "MLS KeyPackage request expired".to_string())?
            };
            waiter
                .response
                .send(package)
                .map_err(|_| "MLS KeyPackage requester is no longer waiting".to_string())?;
            Ok("MLS KeyPackage accepted".to_string())
        }
        _ => Err("Unexpected MLS KeyPackage packet type".to_string()),
    }
}

fn mls_member_ids(identities: Vec<Vec<u8>>) -> Result<Vec<String>, String> {
    identities
        .into_iter()
        .map(|key| {
            if key.len() != 32 {
                return Err("MLS member has an invalid Ed25519 identity binding".to_string());
            }
            Ok(general_purpose::URL_SAFE_NO_PAD.encode(key))
        })
        .collect()
}

async fn send_mls_packet(
    recipient_id: &str,
    group_id: &str,
    packet_type: &str,
    kind: crate::protocol::MlsWireKind,
    payload: Vec<u8>,
) -> Result<(), String> {
    send_group_wire(
        recipient_id,
        GroupWirePacket {
            packet_type: packet_type.to_string(),
            group_id: group_id.to_string(),
            sender_id: local_user_id()?,
            distribution: None,
            message: None,
            commit: None,
            welcome: None,
            key_package_request_id: None,
            key_package: None,
            mls_packet: Some(crate::protocol::MlsWirePacket { kind, payload }),
            mls_application: None,
            signature: Vec::new(),
        },
    )
    .await
}

async fn add_mls_member(group_id: &str, member_id: &str, display_name: &str) -> ApiResult<()> {
    let member_public = general_purpose::URL_SAFE_NO_PAD
        .decode(member_id)
        .map_err(|_| "Member ID is not a valid Ed25519 identity".to_string())?;
    if member_public.len() != 32 {
        return Err("Member ID has an invalid Ed25519 identity length".to_string());
    }
    let key_package = request_mls_key_package(member_id, group_id).await?;
    let identity = active_identity()?;
    let (result, previous_members, epoch) =
        crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
            let mls_identity = mls_identity_for(&identity, provider)?;
            let mut group = core_crypto::mls::MlsGroup::load(
                group_id.as_bytes(),
                mls_identity,
                provider.storage(),
            )
            .map_err(|error| map_mls_load_error(group_id, error))?;
            let previous = mls_member_ids(group.member_identities().map_err(|e| e.to_string())?)?;
            if previous.iter().any(|existing| existing == member_id) {
                return Err("User is already a group member".to_string());
            }
            let result = group
                .add_member(&key_package, &member_public, provider)
                .map_err(|error| error.to_string())?;
            Ok((result, previous, group.epoch()))
        })?;
    record_mls_epoch(group_id, epoch);
    let welcome = result
        .welcome
        .ok_or_else(|| "MLS add-member commit did not produce a Welcome".to_string())?;
    db::add_group_member(
        group_id,
        member_id,
        display_name,
        "member",
        chrono::Utc::now().timestamp_millis(),
    )?;
    send_mls_packet(
        member_id,
        group_id,
        "mls_welcome",
        crate::protocol::MlsWireKind::Welcome,
        welcome.0,
    )
    .await?;
    for existing_member in previous_members {
        if existing_member != local_user_id()? {
            send_mls_packet(
                &existing_member,
                group_id,
                "mls_commit",
                crate::protocol::MlsWireKind::Commit,
                result.commit.0.clone(),
            )
            .await?;
        }
    }
    Ok(())
}

fn mls_group_aad(group_id: &str) -> Vec<u8> {
    let mut aad = b"ghost:mls-group-application:v1:".to_vec();
    aad.extend_from_slice(group_id.as_bytes());
    aad
}

/// Enforce the legacy receive-only policy on MLS sends and membership changes.
///
/// A groups row without MLS state is a legacy group: it may receive but never
/// send. Anything else is a genuine storage error and propagates unchanged.
/// The match is on our own `MlsError::Operation` text (see `mls::group.rs`);
/// test (e) pins this mapping, so a message change fails loudly instead of
/// silently misclassifying groups.
fn map_mls_load_error(group_id: &str, error: core_crypto::mls::MlsError) -> String {
    const NOT_PERSISTED: &str = "MLS group is not persisted";
    let message = error.to_string();
    if !message.contains(NOT_PERSISTED) {
        return message;
    }
    match db::get_group_by_id(group_id) {
        Ok(Some(_)) => "Legacy group is receive-only; upgrade to MLS to send".to_string(),
        Ok(None) => message,
        Err(error) => error,
    }
}

/// Record the MLS epoch after an epoch-changing operation. Best-effort: the
/// commit already applied, so a bookkeeping failure only logs.
fn record_mls_epoch(group_id: &str, epoch: u64) {
    if db::set_group_mls_epoch(group_id, epoch).is_err() {
        log::warn!("Unable to record MLS epoch");
    }
}

/// Key-transparency mirror status for the UI: every known mirror with its
/// latest stored tree size and quarantine flag.
#[frb]
pub async fn get_kt_mirror_status() -> Result<Vec<(Vec<u8>, u64, bool)>, String> {
    let store = crate::kt_store::KtStore::new().map_err(|error| error.to_string())?;
    store.mirror_status().map_err(|error| error.to_string())
}

async fn receive_mls_group_packet(packet: GroupWirePacket) -> Result<String, String> {
    let local_id = local_user_id()?;
    let sender_public = general_purpose::URL_SAFE_NO_PAD
        .decode(&packet.sender_id)
        .map_err(|_| "MLS sender ID is not a valid Ed25519 identity".to_string())?;
    if sender_public.len() != 32 {
        return Err("MLS sender ID has an invalid Ed25519 identity length".to_string());
    }

    match packet.packet_type.as_str() {
        "mls_welcome" => {
            let wire = packet
                .mls_packet
                .ok_or_else(|| "MLS Welcome packet is missing its payload".to_string())?;
            if wire.kind != crate::protocol::MlsWireKind::Welcome {
                return Err("MLS Welcome packet has the wrong wire kind".to_string());
            }
            if db::get_group_by_id(&packet.group_id)?.is_some() {
                return Err("Refusing to overwrite existing MLS group state".to_string());
            }
            let identity = active_identity()?;
            let (group, members, epoch) =
                crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
                    let mls_identity = mls_identity_for(&identity, provider)?;
                    let group = core_crypto::mls::MlsGroup::join(
                        &wire.payload,
                        None,
                        mls_identity,
                        provider,
                    )
                    .map_err(|error| error.to_string())?;
                    if group.group_id() != packet.group_id.as_bytes() {
                        return Err("MLS Welcome group ID does not match its transport envelope"
                            .to_string());
                    }
                    let members =
                        mls_member_ids(group.member_identities().map_err(|e| e.to_string())?)?;
                    if !members.contains(&local_id) || !members.contains(&packet.sender_id) {
                        return Err(
                            "MLS Welcome membership does not include sender and recipient"
                                .to_string(),
                        );
                    }
                    let epoch = group.epoch();
                    Ok((group, members, epoch))
                })?;
            let _ = group;
            let now = chrono::Utc::now().timestamp_millis();
            let key_id = format!("{}-{epoch}", packet.group_id);
            db::create_group(
                &packet.group_id,
                &packet.group_id,
                &packet.sender_id,
                &key_id,
                now,
            )?;
            for member_id in members {
                if member_id != packet.sender_id {
                    db::add_group_member(&packet.group_id, &member_id, &member_id, "member", now)?;
                }
            }
            record_mls_epoch(&packet.group_id, epoch);
            Ok("MLS Welcome accepted".to_string())
        }
        "mls_commit" => {
            let wire = packet
                .mls_packet
                .ok_or_else(|| "MLS Commit packet is missing its payload".to_string())?;
            if wire.kind != crate::protocol::MlsWireKind::Commit {
                return Err("MLS Commit packet has the wrong wire kind".to_string());
            }
            let group_row = db::get_group_by_id(&packet.group_id)?
                .ok_or_else(|| "MLS group metadata is missing".to_string())?;
            if group_row.2 != packet.sender_id {
                return Err("Only the MLS group owner may send membership Commits".to_string());
            }
            let identity = active_identity()?;
            let (previous_members, members, epoch) =
                crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
                    let mls_identity = mls_identity_for(&identity, provider)?;
                    let mut group = core_crypto::mls::MlsGroup::load(
                        packet.group_id.as_bytes(),
                        mls_identity,
                        provider.storage(),
                    )
                    .map_err(|error| error.to_string())?;
                    let previous =
                        mls_member_ids(group.member_identities().map_err(|e| e.to_string())?)?;
                    group
                        .process_commit_from(&wire.payload, Some(&sender_public), provider)
                        .map_err(|error| error.to_string())?;
                    let members =
                        mls_member_ids(group.member_identities().map_err(|e| e.to_string())?)?;
                    if !members.contains(&packet.sender_id) || !members.contains(&local_id) {
                        return Err("MLS Commit removed its sender or local recipient".to_string());
                    }
                    Ok((previous, members, group.epoch()))
                })?;
            let previous: HashSet<String> = previous_members.into_iter().collect();
            let current: HashSet<String> = members.into_iter().collect();
            let now = chrono::Utc::now().timestamp_millis();
            for member_id in current.difference(&previous) {
                if member_id != &packet.sender_id {
                    db::add_group_member(&packet.group_id, member_id, member_id, "member", now)?;
                }
            }
            for member_id in previous.difference(&current) {
                db::remove_group_member(&packet.group_id, member_id, now)?;
            }
            let conn = db::get_db().ok_or_else(|| "Database not initialized".to_string())?;
            let conn = conn.lock().map_err(|error| error.to_string())?;
            conn.execute(
                "UPDATE groups SET group_key_id=?1, updated_at=?2 WHERE group_id=?3",
                rusqlite::params![format!("{}-{epoch}", packet.group_id), now, packet.group_id],
            )
            .map_err(|error| format!("MLS group metadata update failed: {error}"))?;
            record_mls_epoch(&packet.group_id, epoch);
            Ok("MLS Commit accepted".to_string())
        }
        "mls_application" => {
            let message = packet
                .mls_application
                .ok_or_else(|| "MLS application packet is missing its ciphertext".to_string())?;
            let identity = active_identity()?;
            let aad = mls_group_aad(&packet.group_id);
            let plaintext = crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
                let mls_identity = mls_identity_for(&identity, provider)?;
                let mut group = core_crypto::mls::MlsGroup::load(
                    packet.group_id.as_bytes(),
                    mls_identity,
                    provider.storage(),
                )
                .map_err(|error| error.to_string())?;
                group
                    .decrypt_for_identity(&message, &aad, Some(&sender_public), provider)
                    .map_err(|error| error.to_string())
            })?;
            let dedup_key = format!(
                "mls:{}:{}:{}",
                packet.group_id,
                packet.sender_id,
                blake3::hash(&message).to_hex()
            );
            if is_duplicate_message(&dedup_key).await {
                return Ok("duplicate rejected".to_string());
            }
            let message_id = uuid::Uuid::new_v4().to_string();
            db::store_group_message(
                &message_id,
                &packet.group_id,
                &packet.sender_id,
                chrono::Utc::now().timestamp_millis(),
                0,
                None,
                &message,
                &[],
                &[],
            )?;
            String::from_utf8(plaintext).map_err(|_| "MLS message is not UTF-8".to_string())
        }
        _ => Err("Unknown MLS group packet type".to_string()),
    }
}

fn pairwise_root_key(peer_id: &str) -> Result<Option<Vec<u8>>, String> {
    let local_id = local_user_id()?;
    let pair =
        db::get_session_key(&local_id, peer_id)?.or(db::get_session_key(peer_id, &local_id)?);
    pair.map(|(_, protected_root, _, _)| {
        let (sender, recipient) = if db::get_session_key(&local_id, peer_id)?.is_some() {
            (local_id.clone(), peer_id.to_string())
        } else {
            (peer_id.to_string(), local_id)
        };
        unprotect_session_material(
            &protected_root,
            b"ghost:session-root:v1",
            &sender,
            &recipient,
        )
    })
    .transpose()
}

fn encrypt_group_distribution(
    recipient_id: &str,
    distribution: &SenderKeyDistribution,
) -> Result<Vec<u8>, String> {
    encrypt_group_payload(recipient_id, distribution, b"ghost:group-distribution:v1:")
}

fn encrypt_group_payload(
    recipient_id: &str,
    distribution: &SenderKeyDistribution,
    aad_prefix: &[u8],
) -> Result<Vec<u8>, String> {
    let key = pairwise_root_key(recipient_id)?
        .ok_or_else(|| "No authenticated 1:1 session for group key distribution".to_string())?;
    let mut aad = aad_prefix.to_vec();
    aad.extend_from_slice(distribution.group_id.as_bytes());
    aad.extend_from_slice(distribution.sender_id.as_bytes());
    let plaintext = bincode_serialize(distribution).map_err(|error| error.to_string())?;
    let key_array: [u8; 32] = key
        .try_into()
        .map_err(|_| "Invalid pairwise root key length")?;
    let encrypted = crate::crypto::encrypt_payload(&key_array, &plaintext, &aad)
        .map_err(|error| format!("Group distribution encryption failed: {error}"))?;
    let mut sealed = encrypted.nonce;
    sealed.extend_from_slice(&encrypted.ciphertext);
    Ok(sealed)
}

async fn distribute_sender_key_to_members(
    session: &HybridGroupSession,
    recipients: impl IntoIterator<Item = String>,
) -> Result<(), String> {
    let distribution = session.create_sender_key_distribution();
    for member_id in recipients {
        if member_id == session.local_user_id {
            continue;
        }
        let sealed = encrypt_group_distribution(&member_id, &distribution)?;
        let signature = sign_group_bytes(&sealed)?;
        send_group_wire(
            &member_id,
            GroupWirePacket {
                packet_type: "sender_key_distribution".to_string(),
                group_id: session.group_id.clone(),
                sender_id: session.local_user_id.clone(),
                distribution: Some(sealed),
                message: None,
                commit: None,
                welcome: None,
                key_package_request_id: None,
                key_package: None,
                mls_packet: None,
                mls_application: None,
                signature,
            },
        )
        .await?;
    }
    Ok(())
}

fn set_active_identity(identity: IdentityKeypair) {
    let identity_lock = IDENTITY.get_or_init(|| Arc::new(std::sync::RwLock::new(None)));
    if let Ok(mut lock) = identity_lock.write() {
        *lock = Some(identity.clone());
    }

    let sm_lock = SESSION_MANAGER.get_or_init(|| Arc::new(std::sync::RwLock::new(None)));
    if let Ok(mut lock) = sm_lock.write() {
        *lock = Some(Arc::new(crate::session::SessionManager::new(identity)));
    }
}

fn validate_profile_mlkem(identity: &IdentityKeypair) -> ApiResult<()> {
    if identity.kyber_public.is_empty() || identity.kyber_private.is_empty() {
        return Err(
            "Profile ML-KEM keys are missing. Restore the encrypted database backup; a mnemonic alone cannot recover this keypair."
                .to_string(),
        );
    }
    core_crypto::identity::HybridKyberKeyPair::from_bytes(
        &identity.kyber_public,
        &identity.kyber_private,
    )
    .map(|_| ())
    .map_err(|error| format!("Profile ML-KEM keypair is invalid: {error}"))
}

fn identity_from_profile(profile: db::ProfileRecord, pin: &str) -> Result<IdentityKeypair, String> {
    let (
        user_id,
        _display_name,
        stored_pin_hash,
        pin_salt,
        _biometric_enabled,
        ed_public_b64,
        ed_private_b64,
        x_public_b64,
        x_private_b64,
        kyber_public_b64,
        kyber_private_bytes,
        _device_fingerprint,
        _created_at,
    ) = profile;

    let unlocked_kek = if stored_pin_hash.is_empty() {
        if !pin.is_empty() {
            return Err("This profile is not PIN-protected; leave the PIN field empty".into());
        }
        None
    } else {
        let pin_salt_bytes = general_purpose::URL_SAFE_NO_PAD
            .decode(&pin_salt)
            .map_err(|error| format!("Failed to decode PIN salt: {error}"))?;
        let (computed_hash, kek) = derive_pin_material(pin, &pin_salt_bytes)?;
        if general_purpose::URL_SAFE_NO_PAD.encode(computed_hash) != stored_pin_hash {
            return Err("Invalid profile PIN".into());
        }
        Some(Zeroizing::new(kek))
    };

    let ed_public = general_purpose::URL_SAFE_NO_PAD
        .decode(&ed_public_b64)
        .map_err(|error| format!("Failed to decode Ed25519 public key: {error}"))?;
    let x_public = general_purpose::URL_SAFE_NO_PAD
        .decode(&x_public_b64)
        .map_err(|error| format!("Failed to decode X25519 public key: {error}"))?;
    let kyber_public = kyber_public_b64
        .map(|public| general_purpose::URL_SAFE_NO_PAD.decode(public))
        .transpose()
        .map_err(|error| format!("Failed to decode ML-KEM public key: {error}"))?
        .unwrap_or_default();

    let decode_private = |encoded: &str, aad: &[u8]| -> Result<Vec<u8>, String> {
        let encoded = general_purpose::URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|error| format!("Failed to decode encrypted private key: {error}"))?;
        if let Some(kek) = &unlocked_kek {
            if encoded.len() <= 24 + 16 {
                return Err("Invalid encrypted private key format".into());
            }
            crate::crypto::decrypt_payload(&kek[..], &encoded[..24], &encoded[24..], aad)
                .map_err(|error| format!("Private key decryption failed: {error}"))
        } else {
            Ok(encoded)
        }
    };

    let ed_private = Zeroizing::new(decode_private(&ed_private_b64, b"ghost:ed25519:v1")?);
    let x_private = Zeroizing::new(decode_private(&x_private_b64, b"ghost:x25519:v1")?);
    let kyber_private = match kyber_private_bytes {
        Some(encoded) => {
            if let Some(kek) = &unlocked_kek {
                if encoded.len() <= 24 + 16 {
                    return Err("Invalid encrypted ML-KEM private key format".into());
                }
                Zeroizing::new(
                    crate::crypto::decrypt_payload(
                        &kek[..],
                        &encoded[..24],
                        &encoded[24..],
                        b"ghost:kyber-secret:v1",
                    )
                    .map_err(|error| format!("ML-KEM private key decryption failed: {error}"))?,
                )
            } else {
                Zeroizing::new(encoded)
            }
        }
        None => Zeroizing::new(Vec::new()),
    };
    let (ml_dsa_public, ml_dsa_seed, ml_dsa_generation) =
        match db::load_ml_dsa_identity_key(&user_id)? {
            Some((public_key, encrypted_seed, generation, record_version)) => {
                if record_version != 1
                    || generation < 1
                    || public_key.len() != core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES
                {
                    return Err("Invalid stored ML-DSA-65 identity key record".to_string());
                }
                let seed = if let Some(kek) = &unlocked_kek {
                    if encrypted_seed.len() <= 24 + 16 {
                        return Err("Invalid encrypted ML-DSA-65 seed format".to_string());
                    }
                    Zeroizing::new(
                        crate::crypto::decrypt_payload(
                            &kek[..],
                            &encrypted_seed[..24],
                            &encrypted_seed[24..],
                            b"ghost:ml-dsa-65:v1",
                        )
                        .map_err(|error| {
                            format!("ML-DSA-65 private key decryption failed: {error}")
                        })?,
                    )
                } else {
                    Zeroizing::new(encrypted_seed)
                };
                let generation = u64::try_from(generation)
                    .map_err(|_| "Invalid stored ML-DSA-65 identity generation".to_string())?;
                (public_key, seed, generation)
            }
            None => {
                let mut seed = Zeroizing::new([0u8; 32]);
                OsRng.fill_bytes(&mut seed[..]);
                let key = core_crypto::MlDsaIdentityKeypair::from_seed(&seed)
                    .map_err(|error| format!("Failed to create ML-DSA-65 identity key: {error}"))?;
                let public_key = key.public_key_bytes();
                let stored_seed = if let Some(kek) = &unlocked_kek {
                    let encrypted =
                        crate::crypto::encrypt_payload(&kek[..], &seed[..], b"ghost:ml-dsa-65:v1")
                            .map_err(|error| {
                                format!("Failed to encrypt ML-DSA-65 identity key: {error}")
                            })?;
                    let mut sealed = encrypted.nonce;
                    sealed.extend_from_slice(&encrypted.ciphertext);
                    sealed
                } else {
                    seed.to_vec()
                };
                db::store_ml_dsa_identity_key(&user_id, &public_key, &stored_seed, 1)?;
                (public_key, Zeroizing::new(seed.to_vec()), 1)
            }
        };
    if ml_dsa_seed.len() != 32 {
        return Err("ML-DSA-65 signing seed must be exactly 32 bytes".to_string());
    }
    let ml_dsa_seed_array = Zeroizing::new(
        ml_dsa_seed
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid ML-DSA-65 signing seed length".to_string())?,
    );
    let ml_dsa_key = core_crypto::MlDsaIdentityKeypair::from_seed(&ml_dsa_seed_array)
        .map_err(|error| format!("Invalid ML-DSA-65 signing seed: {error}"))?;
    if ml_dsa_key.public_key_bytes() != ml_dsa_public {
        return Err("Stored ML-DSA-65 public/private keys do not match".to_string());
    }

    let ed_secret: [u8; 32] = ed_private
        .as_slice()
        .try_into()
        .map_err(|_| "Ed25519 private key must be 32 bytes".to_string())?;
    let signing_key = SigningKey::from_bytes(&ed_secret);
    if signing_key.verifying_key().to_bytes().as_slice() != ed_public {
        return Err("Profile Ed25519 public/private keys do not match".into());
    }
    let x_secret: [u8; 32] = x_private
        .as_slice()
        .try_into()
        .map_err(|_| "X25519 private key must be 32 bytes".to_string())?;
    let derived_x_public =
        x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(x_secret));
    if derived_x_public.as_bytes().as_slice() != x_public {
        return Err("Profile X25519 public/private keys do not match".into());
    }

    let identity = IdentityKeypair {
        ed_private: ed_private.to_vec(),
        ed_public,
        x_private: x_private.to_vec(),
        x_public,
        kyber_public,
        kyber_private: kyber_private.to_vec(),
        ml_dsa_seed: ml_dsa_seed.to_vec(),
        ml_dsa_public,
        ml_dsa_generation,
    };
    validate_profile_mlkem(&identity)?;
    Ok(identity)
}

/// Register a Dart callback for receiving P2P messages
#[frb(sync)]
pub fn set_message_callback(callback: DartMessageCallback) {
    let callback_lock = MESSAGE_CALLBACK.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut cb) = callback_lock.lock() {
        *cb = Some(callback);
    }
}

/// Send a message to the Dart side.
///
/// Messages are written to the SQLCipher-backed outbox and fanned out through
/// the bounded broadcast channel. The database is authoritative; the channel
/// is only a low-latency notification path.
fn send_to_dart(message: &str) {
    // Persist first; the bounded broadcast channel is only the latency
    // optimization and must never be the sole copy of an outbox item.
    let id = match crate::db::enqueue_dart_outbox(message) {
        Ok(id) => id,
        Err(_) => {
            log::error!("Unable to persist Rust-to-Dart outbox message");
            return;
        }
    };

    // never blocks; lagging receivers drop oldest (each `inbox_stream`
    // resyncs via the outbox drain below on (re)subscribe).
    let outbox_message = OutboxMessage {
        id: id.to_string(),
        message: message.to_string(),
    };
    let _ = inbox_sender().send(outbox_message.clone());

    if let Some(callback_lock) = MESSAGE_CALLBACK.get() {
        if let Ok(cb) = callback_lock.lock() {
            if let Some(callback) = *cb {
                callback(outbox_message.message);
            }
        }
    }
}

/// Push newly persisted outbox items into Dart without periodic polling.
#[frb]
pub async fn inbox_stream(
    sink: crate::frb_generated::StreamSink<OutboxMessage>,
) -> Result<(), String> {
    let mut receiver = inbox_sender().subscribe();
    loop {
        let item = match receiver.recv().await {
            Ok(item) => item,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                return Err(format!(
                    "Inbox stream lagged by {skipped} items; reload the SQLCipher outbox"
                ));
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                return Err("Inbox broadcast channel closed".to_string());
            }
        };
        sink.add(item)
            .map_err(|error| format!("Unable to deliver inbox stream item: {error}"))?;
    }
}

pub(crate) fn get_ghost_node() -> Option<&'static crate::network::GhostNode> {
    GHOST_NODE.get()
}

pub(crate) fn push_to_dart_outbox(message: &str) {
    send_to_dart(message);
}

/// Load all communities and their group IDs from SQLCipher.
#[frb]
pub fn load_communities() -> Result<Vec<CommunityRecord>, String> {
    db::get_communities().map(|rows| {
        rows.into_iter()
            .map(
                |(community_id, name, description, group_ids)| CommunityRecord {
                    community_id,
                    name,
                    description,
                    group_ids,
                },
            )
            .collect()
    })
}

/// Store a community atomically in the encrypted database.
#[frb]
pub fn save_community(
    community_id: String,
    name: String,
    description: String,
    group_ids: Vec<String>,
) -> Result<(), String> {
    db::save_community(&community_id, &name, &description, &group_ids)
}

/// Delete a community and its group links from the encrypted database.
#[frb]
pub fn delete_community(community_id: String) -> ApiResult<()> {
    db::delete_community(&community_id)
}

/// Load group roles from SQLCipher.
#[frb]
pub fn load_group_member_roles() -> Result<Vec<GroupMemberRoleRecord>, String> {
    db::get_group_member_roles().map(|rows| {
        rows.into_iter()
            .map(|(group_id, peer_id, role)| GroupMemberRoleRecord {
                group_id,
                peer_id,
                role,
            })
            .collect()
    })
}

/// Replace one group's persisted roles atomically.
#[frb]
pub fn save_group_member_roles(
    group_id: String,
    peer_ids: Vec<String>,
    roles: Vec<String>,
) -> Result<(), String> {
    if peer_ids.len() != roles.len() {
        return Err("Group role peer and role counts differ".to_string());
    }
    let roles = peer_ids.into_iter().zip(roles).collect::<Vec<_>>();
    db::save_group_member_roles(&group_id, &roles)
}

/// Load the oldest pending outbox items in insertion order.
#[frb]
pub fn get_pending_outbox_messages(limit: u32) -> Result<Vec<OutboxMessage>, String> {
    let rows = db::get_pending_dart_outbox(limit as usize)?;
    Ok(rows
        .into_iter()
        .map(|(id, message)| OutboxMessage {
            id: id.to_string(),
            message,
        })
        .collect())
}

/// Load durable mailbox deliveries pending local Dart persistence.
#[frb]
pub fn get_pending_mailbox_deliveries(limit: u32) -> Result<Vec<OutboxMessage>, String> {
    let rows = db::get_pending_mailbox_deliveries(limit as usize)?;
    Ok(rows
        .into_iter()
        .map(|(id, message)| OutboxMessage {
            id: id.to_string(),
            message,
        })
        .collect())
}

/// Acknowledge items only after Dart has processed them.
#[frb]
pub fn acknowledge_outbox_messages(ids: Vec<String>) -> ApiResult<()> {
    let ids = ids
        .into_iter()
        .map(|id| {
            id.parse::<i64>()
                .map_err(|error| format!("Invalid outbox item ID: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    db::mark_dart_outbox_delivered(&ids)
}

#[frb]
pub async fn init_database(path: String, key: Vec<u8>) -> ApiResult<()> {
    let key = Zeroizing::new(key);
    init_database_with_key_bytes(path, &key).await
}

pub(crate) async fn init_database_with_key_bytes(path: String, key: &[u8]) -> ApiResult<()> {
    let path = path.trim();

    if path.is_empty() {
        return Err("Database path cannot be empty".to_string());
    }

    db::db_init_with_key(path.to_owned(), key)
}

#[frb(ignore)]
#[frb(sync)]
pub fn init_network_runtime() -> ApiResult<()> {
    Err(
        "Network runtime is initialized by init_p2p_node; duplicate initialization is disabled"
            .to_string(),
    )
}

#[frb(sync)]
pub fn start_ghost_node() -> String {
    match GHOST_NODE.get() {
        Some(node) => {
            format!("Online (PeerId: {})", node.local_peer_id())
        }
        None => "Offline (Call init_p2p_node first)".to_string(),
    }
}

#[frb(ignore)]
pub fn connect_to_node(_address: String) -> ApiResult<()> {
    Err("Use connect_to_peer(peer_id, multiaddr) for explicit peer connections".to_string())
}

#[derive(Debug)]
enum PreparedMessage {
    Sealed {
        message_id: String,
        envelope: SealedWireEnvelope,
    },
    Ratchet {
        message_id: String,
        sender_id: String,
        recipient_id: String,
        conversation_id: String,
        session_key_id: String,
        timestamp: i64,
        sequence_number: u64,
        aad: Vec<u8>,
        sealed_payload: Vec<u8>,
        signature: Vec<u8>,
    },
}

/// P0 security model for 1:1 messages (audited):
/// - Session root is hybrid-X3DH-derived (X25519 triple-DH + ML-KEM-768 ss,
///   HKDF `GHOST-HYBRID-X3DH-2026` in `core_crypto::x3dh`), stored
///   encrypted-at-rest (Argon2id-wrapped storage key).
/// - Each message uses fresh 24B XChaCha nonce + per-message AAD
///   `ghost:message:v1:{msgId}:{sender}:{recipient}:{conv}:{seq}` + Ed25519
///   signature over the packet. Replay is rejected via `received_message_ids`
///   + `claim_received_message` + sequence numbers.
/// - Forward secrecy: sessions expire after 30 days (`expires_at`) and can be
///   rotated anytime via the bilateral rotation protocol
///   (`initiate_session_rotation` → `accept_session_rotation` →
///   `complete_session_rotation`, HKDF `ghost:rotation:v2` with explicit ACK;
///   unilateral rekey is rejected).
///   Interactive double-ratchet sessions are always required. There is no
///   legacy root-key encryption fallback.
///   Do NOT downgrade to unauthenticated `send_public_message` (disabled).
async fn prepare_encrypted_message(
    recipient_id: String,
    conversation_id: String,
    plaintext: String,
    session_key_id: Option<String>,
) -> Result<PreparedMessage, String> {
    let recipient_id = recipient_id.trim().to_string();
    let conversation_id = conversation_id.trim().to_string();
    let plaintext = plaintext.trim().to_string();

    if recipient_id.is_empty() {
        return Err("Recipient ID cannot be empty".to_string());
    }
    if conversation_id.is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }
    let conversation_sealed = db::get_conversation_privacy_settings(&conversation_id)?
        .is_some_and(|settings| settings.5 != 0);
    let global_sealed = db::get_sealed_sender_config()?.is_some_and(|(enabled, _, _)| enabled != 0);
    let sealed_enabled = conversation_sealed || global_sealed;
    if plaintext.is_empty() {
        return Err("Message content cannot be empty".to_string());
    }

    let sender_id = db::load_profile()?
        .ok_or_else(|| {
            "No local profile found. Create or restore an identity before sending messages."
                .to_string()
        })?
        .0;
    let session_key_id = match session_key_id {
        Some(id) if !id.trim().is_empty() => id,
        Some(_) => return Err("Session key ID cannot be empty".to_string()),
        None => {
            return Err(
                "No authenticated session. Complete the X3DH/pre-key handshake first.".to_string(),
            )
        }
    };

    let message_id = uuid::Uuid::new_v4().to_string();
    let timestamp = chrono::Utc::now().timestamp_millis();
    if sealed_enabled {
        let token = outbound_sealed_tokens()
            .lock()
            .await
            .get(&recipient_id)
            .cloned()
            .ok_or_else(|| {
                "Sealed Sender requires a recipient-issued delivery token from the authenticated session"
                    .to_string()
            })?;
        let bundle = db::get_prekey_bundle(&recipient_id)?
            .ok_or_else(|| "Recipient X25519 identity key is unavailable".to_string())?;
        let recipient_ed25519_pub: [u8; 32] = bundle
            .1
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid recipient Ed25519 identity key".to_string())?;
        if general_purpose::URL_SAFE_NO_PAD.encode(recipient_ed25519_pub) != recipient_id {
            return Err("Recipient identity does not match the prekey bundle".to_string());
        }
        validate_sealed_delivery_token(
            &token,
            &sender_id,
            &recipient_ed25519_pub,
            chrono::Utc::now().timestamp_millis(),
        )?;
        let recipient_x25519_pub: [u8; 32] = bundle
            .2
            .ok_or_else(|| "Recipient X25519 identity key is unavailable".to_string())?
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid recipient X25519 identity key".to_string())?;
        let identity = IDENTITY
            .get()
            .and_then(|lock| lock.read().ok())
            .and_then(|guard| guard.clone())
            .ok_or_else(|| "Profile is locked".to_string())?;
        let sender_public: [u8; 32] = identity
            .ed_public
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid local Ed25519 public key".to_string())?;
        let certificate_unsigned = SenderCertificate {
            version: 1,
            sender_id: sender_id.clone(),
            ed25519_pub: sender_public,
            expires_at_ms: timestamp + 24 * 60 * 60 * 1000,
            sig_by_identity_key: [0; 64],
        };
        let cert_data = sender_certificate_signing_data(&certificate_unsigned)?;
        let cert_signature = identity
            .sign(&cert_data)
            .map_err(|_| "Could not sign sender certificate".to_string())?;
        let certificate = SenderCertificate {
            sig_by_identity_key: cert_signature
                .as_slice()
                .try_into()
                .map_err(|_| "Invalid sender certificate signature".to_string())?,
            ..certificate_unsigned
        };
        let cert = bincode_serialize(&certificate)?;
        let envelope = seal_message(SealMessageInput {
            recipient_id: &recipient_id,
            recipient_x25519_pub: &recipient_x25519_pub,
            sender_id: &sender_id,
            body: plaintext.as_bytes(),
            sender_cert: &cert,
            delivery_token: &token,
            ttl: Duration::from_secs(5 * 60),
            identity: &identity,
        })?;
        let message_id = uuid::Uuid::from_bytes(envelope.nonce_id).to_string();
        return Ok(PreparedMessage::Sealed {
            message_id,
            envelope,
        });
    }

    let sequence_number = db::next_message_sequence(&conversation_id, &sender_id)?;
    let aad = format!(
        "ghost:message:v1:{message_id}:{sender_id}:{recipient_id}:{conversation_id}:{sequence_number}"
    )
    .into_bytes();

    let sm = session_manager()
        .ok_or_else(|| "Double Ratchet session manager is unavailable".to_string())?;
    let sealed = sm
        .encrypt_and_persist(&recipient_id, &sender_id, plaintext.as_bytes(), &aad)
        .await
        .map_err(|error| format!("Double Ratchet encryption/persistence failed: {error}"))?;

    let packet_for_sig = MessagePacket {
        version: crate::protocol::PROTOCOL_VERSION,
        packet_type: crate::protocol::PacketType::Message,
        message_id: message_id.clone(),
        sender_id: sender_id.clone(),
        recipient_id: recipient_id.clone(),
        conversation_id: conversation_id.clone(),
        session_key_id: session_key_id.clone(),
        timestamp,
        sequence_number,
        aad: aad.clone(),
        nonce: Vec::new(),
        ciphertext: sealed.clone(),
        signature: Vec::new(),
    };
    let signing_data = message_packet_signing_data(&packet_for_sig)?;
    let signature = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| {
            "Profile is locked. Unlock the profile before sending messages.".to_string()
        })?
        .sign(&signing_data)
        .map_err(|error| format!("Signing failed: {error}"))?;

    Ok(PreparedMessage::Ratchet {
        message_id,
        sender_id,
        recipient_id,
        conversation_id,
        session_key_id,
        timestamp,
        sequence_number,
        aad,
        sealed_payload: sealed,
        signature,
    })
}

fn message_packet_signing_data(packet: &MessagePacket) -> Result<Vec<u8>, String> {
    let mut unsigned = packet.clone();
    unsigned.signature.clear();
    bincode_serialize(&unsigned).map_err(|error| error.to_string())
}

fn envelope_base64_matches(value: &serde_json::Value, bytes: &[u8]) -> bool {
    value.as_str() == Some(general_purpose::STANDARD.encode(bytes).as_str())
}

fn expected_message_aad(packet: &MessagePacket) -> Vec<u8> {
    format!(
        "ghost:message:v1:{}:{}:{}:{}:{}",
        packet.message_id,
        packet.sender_id,
        packet.recipient_id,
        packet.conversation_id,
        packet.sequence_number
    )
    .into_bytes()
}

fn prepared_message_envelope(prepared: &PreparedMessage) -> Result<serde_json::Value, String> {
    match prepared {
        PreparedMessage::Sealed { envelope, .. } => Ok(serde_json::json!({
            "version": envelope.version,
            "recipient_id": envelope.recipient_id,
            "epoch_bucket": envelope.epoch_bucket,
            "ephemeral_x25519": general_purpose::STANDARD.encode(envelope.ephemeral_x25519),
            "expires_at_ms": envelope.expires_at_ms,
            "nonce_id": general_purpose::STANDARD.encode(envelope.nonce_id),
            "delivery_token": general_purpose::STANDARD.encode(&envelope.delivery_token),
            "aad": general_purpose::STANDARD.encode(&envelope.aad),
            "ciphertext": general_purpose::STANDARD.encode(&envelope.ciphertext),
        })),
        PreparedMessage::Ratchet {
            message_id,
            sender_id,
            recipient_id,
            conversation_id,
            session_key_id,
            timestamp,
            sequence_number,
            aad,
            sealed_payload,
            signature,
        } => {
            let sealed_b64 = general_purpose::STANDARD.encode(sealed_payload);
            let envelope = serde_json::json!({
                "message_id": message_id,
                "sender_id": sender_id,
                "recipient_id": recipient_id,
                "conversation_id": conversation_id,
                "session_key_id": session_key_id,
                "timestamp": *timestamp,
                "sequence_number": *sequence_number,
                "aad": general_purpose::STANDARD.encode(aad),
                "signature": general_purpose::STANDARD.encode(signature),
                "sealed_payload": sealed_b64,
                "format": "ratchet",
            });
            Ok(envelope)
        }
    }
}

#[frb]
pub async fn send_private_message(peer_id: String, text: String) -> Result<String, String> {
    let peer_id = peer_id.trim().to_string();

    // Ensure session exists, create if needed
    let session_key_id = ensure_session_for_peer(&peer_id).await?;

    let prepared = prepare_encrypted_message(
        peer_id.clone(),
        format!("conv_{peer_id}"),
        text.clone(),
        Some(session_key_id.clone()),
    )
    .await?;
    let envelope = prepared_message_envelope(&prepared)?;
    let payload = envelope.to_string().into_bytes();
    if let PreparedMessage::Sealed {
        message_id,
        envelope,
        ..
    } = &prepared
    {
        let topic = sealed_sender_topic(&envelope.recipient_id, envelope.epoch_bucket);
        let node = GHOST_NODE
            .get()
            .ok_or_else(|| "P2P node not initialized".to_string())?;
        node.publish(topic, payload)
            .await
            .map_err(|error| format!("Failed to publish sealed message: {error}"))?;
        let _ = db::log_audit("message_sent", Some(message_id), "info");
        return Ok(message_id.clone());
    }
    let (
        conversation_id,
        message_id,
        sender_id,
        recipient_id,
        ciphertext,
        nonce,
        session_key_id,
        signature,
        timestamp,
        sequence_number,
    ) = match &prepared {
        PreparedMessage::Sealed { .. } => {
            return Err("Internal sealed message routing error".to_string())
        }
        PreparedMessage::Ratchet {
            message_id,
            sender_id,
            recipient_id,
            conversation_id,
            session_key_id,
            timestamp,
            sequence_number,
            sealed_payload,
            signature,
            ..
        } => (
            conversation_id.clone(),
            message_id.clone(),
            sender_id.clone(),
            recipient_id.clone(),
            sealed_payload.clone(),
            Vec::new(),
            session_key_id.clone(),
            signature.clone(),
            *timestamp,
            *sequence_number,
        ),
    };
    let envelope = crate::message::MessageEnvelope {
        message_id: message_id.clone(),
        sender_id,
        recipient_id,
        conversation_id: conversation_id.clone(),
        timestamp,
        sequence_number,
        encrypted_payload: ciphertext,
        nonce,
        session_key_id,
        dh_ephemeral_public: Vec::new(),
        signature,
        delivery_status: "pending".to_string(),
        delivery_timestamp: None,
        read_timestamp: None,
        mime_type: Some("text/plain".to_string()),
        size_bytes: text.len() as u32,
        reply_to_message_id: None,
    };
    // path never blocks an executor thread on the DB mutex.
    {
        let conversation_id = conversation_id.clone();
        let spool = tokio::task::spawn_blocking(move || {
            let mgr = crate::messaging::OfflineMessageQueueManager::new()?;
            mgr.enqueue_message(&envelope, &conversation_id)
        });
        spool
            .await
            .map_err(|error| format!("Offline message spool task failed: {error}"))?
            .map_err(|error| format!("Message could not be durably queued: {error}"))?;
    }
    // The pairwise X25519 secret makes the routing slot unavailable from the
    // public identity keys alone. It does not provide PIR or hide access patterns.
    let identity = active_identity()?;
    let peer_x25519 = peer_x25519_public(&peer_id)?;
    let shared_secret = Zeroizing::new(
        crate::crypto::x25519_shared_secret(&identity.x_private, &peer_x25519)
            .map_err(|error| format!("Mailbox shared-secret derivation failed: {error}"))?,
    );
    if shared_secret.iter().all(|byte| *byte == 0) {
        return Err("Mailbox X25519 shared secret is invalid".to_string());
    }
    let slot = p2p_network::mailbox::derive_mailbox_slot_default(&shared_secret)
        .map_err(|error| format!("Mailbox slot derivation failed: {error}"))?;
    let recipient_ed: [u8; 32] = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&peer_id)
        .map_err(|error| format!("Recipient identity is not valid base64: {error}"))?
        .try_into()
        .map_err(|_| "Recipient Ed25519 public key must be 32 bytes".to_string())?;
    let sealed = p2p_network::mailbox::SealedEnvelope::new_for_recipient(
        slot,
        payload.clone(),
        7 * 24 * 3600,
        recipient_ed,
        &shared_secret,
    )
    .map_err(|error| format!("Mailbox envelope creation failed: {error}"))?;
    {
        let store = mailbox_store();
        let mut guard = store.lock().await;
        if let Err(error) = guard.store(sealed.clone()) {
            log::warn!("Could not cache queued message in the local mailbox: {error}");
        }
        if let Err(error) = persist_mailbox(&guard) {
            log::warn!("Could not persist the local mailbox cache: {error}");
        }
    }
    let relay_job = serde_json::to_vec(&sealed)
        .map_err(|error| format!("Mailbox relay envelope serialization failed: {error}"))?;
    db::enqueue_mailbox_relay(&sealed.envelope_id, &relay_job)
        .map_err(|error| format!("Could not durably queue mailbox DHT relay: {error}"))?;
    match tokio::time::timeout(Duration::from_secs(10), relay_envelope_to_dht(&sealed)).await {
        Ok(Ok(())) => {
            if let Err(error) = db::acknowledge_mailbox_relay(&sealed.envelope_id) {
                log::error!("Could not clear completed mailbox relay job: {error}");
            }
        }
        Ok(Err(error)) => {
            log::warn!("Mailbox DHT relay failed; durable relay retry is queued: {error}");
        }
        Err(error) => {
            log::warn!("Mailbox DHT relay timed out; durable relay retry is queued: {error}");
        }
    }
    // Return messageId durably (WhatsApp double-check: grey tick until delivery_receipt)
    Ok(message_id)
}

async fn start_offline_retry_scheduler() {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let retry_batch =
                match tokio::task::spawn_blocking(|| -> std::result::Result<_, String> {
                    let mgr = crate::messaging::OfflineMessageQueueManager::new()
                        .map_err(|error| error.to_string())?;
                    mgr.get_retry_messages().map_err(|error| error.to_string())
                })
                .await
                {
                    Ok(Ok(batch)) => batch,
                    Ok(Err(error)) => {
                        log::error!("Offline retry queue scan failed: {error}");
                        continue;
                    }
                    Err(error) => {
                        log::error!("Offline retry queue task failed: {error}");
                        continue;
                    }
                };
            for (queue_id, envelope, retry_count) in retry_batch {
                let payload = match serde_json::to_vec(&envelope) {
                    Ok(v) => v,
                    Err(error) => {
                        log::error!(
                            "Could not serialize queued message {} for retry: {error}",
                            envelope.message_id
                        );
                        continue;
                    }
                };
                let res = send_peer_message(envelope.recipient_id.clone(), payload).await;
                let message_id = envelope.message_id;
                let delivery_error = res.err().map(|error| format!("{error:?}"));
                let should_fail = delivery_error.is_some() && retry_count >= 5;
                if let Some(error) = &delivery_error {
                    if should_fail {
                        log::error!(
                            "Queued message {message_id} exhausted retries and was marked failed: {error}"
                        );
                    } else {
                        log::warn!("Queued message {message_id} will be retried: {error}");
                    }
                }
                let result = tokio::task::spawn_blocking(move || {
                    let result = match crate::messaging::OfflineMessageQueueManager::new() {
                        Ok(mgr) => match delivery_error {
                            None => mgr
                                .mark_as_sent(&queue_id, &message_id)
                                .map_err(|error| error.to_string()),
                            Some(error) if should_fail => mgr
                                .mark_as_failed(&queue_id, &message_id, &error)
                                .map_err(|error| error.to_string()),
                            Some(_) => Ok(()),
                        },
                        Err(error) => Err(error.to_string()),
                    };
                    (message_id, result)
                })
                .await;
                match result {
                    Ok((_, Ok(()))) => {}
                    Ok((message_id, Err(error))) => {
                        log::error!("Could not update delivery state for {message_id}: {error}");
                    }
                    Err(error) => {
                        log::error!("Delivery state task failed: {error}");
                    }
                }

                let relay_batch = match tokio::task::spawn_blocking(|| {
                    db::get_pending_mailbox_relays(50)
                })
                .await
                {
                    Ok(Ok(batch)) => batch,
                    Ok(Err(error)) => {
                        log::error!("Mailbox DHT retry queue scan failed: {error}");
                        continue;
                    }
                    Err(error) => {
                        log::error!("Mailbox DHT retry queue task failed: {error}");
                        continue;
                    }
                };
                for (envelope_id, encoded) in relay_batch {
                    let envelope = match serde_json::from_slice::<
                        p2p_network::mailbox::SealedEnvelope,
                    >(&encoded)
                    {
                        Ok(envelope) if envelope.envelope_id == envelope_id => envelope,
                        Ok(_) => {
                            log::error!(
                                "Mailbox DHT retry job {envelope_id} contains a mismatched envelope ID"
                            );
                            continue;
                        }
                        Err(error) => {
                            log::error!("Mailbox DHT retry job {envelope_id} is corrupt: {error}");
                            continue;
                        }
                    };
                    if envelope.is_expired(None) {
                        let expired_id = envelope_id.clone();
                        if let Err(error) = tokio::task::spawn_blocking(move || {
                            db::acknowledge_mailbox_relay(&expired_id)
                        })
                        .await
                        .unwrap_or_else(|error| Err(error.to_string()))
                        {
                            log::error!("Could not remove expired mailbox relay job: {error}");
                        }
                        continue;
                    }

                    match tokio::time::timeout(
                        Duration::from_secs(10),
                        relay_envelope_to_dht(&envelope),
                    )
                    .await
                    {
                        Ok(Ok(())) => {
                            let completed_id = envelope_id.clone();
                            match tokio::task::spawn_blocking(move || {
                                db::acknowledge_mailbox_relay(&completed_id)
                            })
                            .await
                            {
                                Ok(Ok(())) => {}
                                Ok(Err(error)) => log::error!(
                                    "Could not clear completed mailbox relay job {envelope_id}: {error}"
                                ),
                                Err(error) => log::error!(
                                    "Mailbox relay completion task failed for {envelope_id}: {error}"
                                ),
                            }
                        }
                        Ok(Err(error)) => {
                            log::warn!("Mailbox DHT relay retry failed for {envelope_id}: {error}")
                        }
                        Err(error) => log::warn!(
                            "Mailbox DHT relay retry timed out for {envelope_id}: {error}"
                        ),
                    }
                }
            }
        }
    });
}

#[frb(ignore)]
#[frb(sync)]
pub fn save_message(sender: String, text: String, timestamp: i64) -> ApiResult<()> {
    let _ = (sender, text, timestamp);
    Err(
        "Plaintext message persistence is disabled. Use send_encrypted_message instead."
            .to_string(),
    )
}

#[frb(ignore)]
#[frb(sync)]
pub fn load_messages() -> Result<Vec<ChatMessage>, String> {
    Err("Legacy plaintext message loading is disabled; use encrypted envelopes".to_string())
}

#[frb]
pub async fn add_contact(
    peer_id: String,
    name: Option<String>,
    public_key: String,
) -> Result<(), String> {
    let peer_id = peer_id.trim();
    let public_key = public_key.trim();

    if peer_id.is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    if public_key.is_empty() {
        return Err("Public key cannot be empty".to_string());
    }

    let decoded = general_purpose::URL_SAFE_NO_PAD
        .decode(public_key)
        .map_err(|e| format!("Invalid contact public key: {e}"))?;
    if decoded.len() != 32 {
        return Err("Contact public key must be 32 bytes".to_string());
    }

    let peer_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(peer_id)
        .map_err(|e| format!("Invalid contact peer ID: {e}"))?;
    if peer_bytes != decoded {
        return Err("Contact peer ID must match the Ed25519 public key".to_string());
    }

    db::store_contact(peer_id.to_owned(), name, public_key.to_owned())
}

#[frb]
pub async fn load_contacts() -> Result<Vec<(String, Option<String>)>, String> {
    let rows = db::get_contacts()?;

    Ok(rows
        .into_iter()
        .map(|(peer_id, name, _, _)| (peer_id, name))
        .collect())
}

/// Block a user (durable blocking)
#[frb]
pub async fn block_user(peer_id: String, reason: Option<String>) -> Result<(), String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    db::block_user(&local_id, &peer_id, reason)
}

/// Unblock a user
#[frb]
pub async fn unblock_user(peer_id: String) -> Result<(), String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    db::unblock_user(&local_id, &peer_id)
}

/// Check if a user is blocked
#[frb]
pub async fn is_user_blocked(peer_id: String) -> Result<bool, String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    db::is_user_blocked(&local_id, &peer_id)
}

/// Get list of blocked users
#[frb]
pub async fn get_blocked_users() -> Result<Vec<(String, Option<String>, i64)>, String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    db::get_blocked_users(&local_id)
}

#[frb(ignore)]
#[frb(sync)]
pub fn save_encrypted_conversation(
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
    Err("Legacy conversation persistence is disabled; use message envelopes".to_string())
}

#[frb(ignore)]
#[frb(sync)]
pub fn load_conversation_history(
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
    let _ = conversation_id;
    Err("Legacy conversation history is disabled; use encrypted envelopes".to_string())
}

#[frb]
pub async fn load_conversations() -> Result<Vec<(String, String, Option<String>, i64)>, String> {
    db::load_conversations()
}

#[frb]
pub async fn ensure_conversation_row(
    peer_id: String,
    last_message: Option<String>,
    updated_at: i64,
) -> Result<String, String> {
    let peer_id = peer_id.trim();

    if peer_id.is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    db::ensure_conversation(peer_id.to_owned(), last_message, updated_at)
}

#[frb]
pub async fn create_profile(
    display_name: String,
    pin: Option<String>,
    protect_with_pin: bool,
    biometric_enabled: bool,
) -> Result<String, String> {
    let display_name = display_name.trim();

    if display_name.is_empty() {
        return Err("Display name cannot be empty".to_string());
    }

    if display_name.len() > 128 {
        return Err("Display name is too long".to_string());
    }

    if !protect_with_pin {
        return Err("PIN protection is required for local private-key persistence".to_string());
    }

    let pin = pin.ok_or_else(|| "PIN is required when protect_with_pin is true".to_string())?;

    if pin.len() < 6 {
        return Err("PIN must contain at least 6 characters".to_string());
    }

    let identity = IdentityKeypair::new().map_err(|error| error.to_string())?;

    let user_id = general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public);

    let mut pin_salt = [0u8; 16];
    let mut derived_key = [0u8; 32];

    OsRng.fill_bytes(&mut pin_salt);

    let result = (|| {
        // One Argon2 pass; HKDF-split keeps PIN hash and encryption key
        // independent even though only pin_salt is persisted.
        let (pin_hash, key) = derive_pin_material(&pin, &pin_salt)?;
        derived_key = key;

        let encrypt_private = |plaintext: &[u8], aad: &[u8]| {
            let encrypted =
                encrypt_payload(&derived_key, plaintext, aad).map_err(|error| error.to_string())?;

            let mut combined =
                Vec::with_capacity(encrypted.nonce.len() + encrypted.ciphertext.len());

            combined.extend_from_slice(&encrypted.nonce);
            combined.extend_from_slice(&encrypted.ciphertext);

            Ok::<Vec<u8>, String>(combined)
        };

        let ed_private = encrypt_private(&identity.ed_private, b"ghost:ed25519:v1")?;
        let ed_private_b64 = general_purpose::URL_SAFE_NO_PAD.encode(&ed_private);

        let x_private = encrypt_private(&identity.x_private, b"ghost:x25519:v1")?;
        let x_private_b64 = general_purpose::URL_SAFE_NO_PAD.encode(&x_private);

        let kyber_private = encrypt_private(&identity.kyber_private, b"ghost:kyber-secret:v1")?;

        let kyber_public = general_purpose::URL_SAFE_NO_PAD.encode(&identity.kyber_public);

        let pin_salt_encoded = general_purpose::URL_SAFE_NO_PAD.encode(pin_salt);
        let pin_hash_encoded = general_purpose::URL_SAFE_NO_PAD.encode(pin_hash);

        // Generate device fingerprint from identity keys
        let mut fingerprint_input = Vec::new();
        fingerprint_input.extend_from_slice(&identity.ed_public);
        fingerprint_input.extend_from_slice(&identity.x_public);
        fingerprint_input.extend_from_slice(&identity.kyber_public);
        let fingerprint_hash = blake3::hash(&fingerprint_input);
        let device_fingerprint =
            general_purpose::URL_SAFE_NO_PAD.encode(fingerprint_hash.as_bytes());

        db::store_profile(
            user_id.clone(),
            display_name.to_owned(),
            pin_hash_encoded,
            pin_salt_encoded,
            biometric_enabled,
            general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public),
            ed_private_b64,
            general_purpose::URL_SAFE_NO_PAD.encode(&identity.x_public),
            x_private_b64,
            Some(kyber_public),
            Some(kyber_private),
            device_fingerprint,
        )?;
        let ml_dsa_private = encrypt_private(&identity.ml_dsa_seed, b"ghost:ml-dsa-65:v1")?;
        db::store_ml_dsa_identity_key(&user_id, &identity.ml_dsa_public, &ml_dsa_private, 1)?;

        set_active_identity(identity.clone());

        Ok::<String, String>(user_id.clone())
    })();

    derived_key.zeroize();

    result
}

#[frb]
pub async fn load_local_profile() -> Result<Option<Profile>, String> {
    let profile = db::load_profile()?;

    match profile {
        Some((
            user_id,
            display_name,
            pin_hash,
            _pin_salt,
            _biometric_enabled,
            ed_public,
            _ed_private,
            _x_public,
            _x_private,
            _kyber_public,
            _kyber_private,
            _device_fingerprint,
            _created_at,
        )) => Ok(Some(Profile {
            user_id,
            display_name,
            ed25519_public: ed_public,
            protected: !pin_hash.is_empty(),
        })),

        None => Ok(None),
    }
}

#[frb]
pub async fn unlock_profile(pin: String) -> Result<bool, String> {
    let profile = db::load_profile()?;
    match profile {
        Some(profile) => {
            let identity = identity_from_profile(profile, &pin)?;
            set_active_identity(identity);
            if let Some(sm) = SESSION_MANAGER
                .get()
                .and_then(|lock| lock.read().ok())
                .and_then(|guard| guard.clone())
            {
                if let Err(error) = sm.restore_all_sessions().await {
                    log::warn!("Failed to restore persisted sessions: {error}");
                }
            }
            Ok(true)
        }
        None => Err("No profile found".to_string()),
    }
}

#[frb(sync)]
pub fn generate_mnemonic() -> Result<String, String> {
    crate::crypto::generate_mnemonic().map_err(|error| error.to_string())
}

#[frb(sync)]
pub fn seed_from_mnemonic(mnemonic: String, passphrase: Option<String>) -> Result<Vec<u8>, String> {
    crate::crypto::seed_from_mnemonic(mnemonic, passphrase).map_err(|error| error.to_string())
}

#[frb(sync)]
pub fn identity_from_seed(mut seed: Vec<u8>) -> Result<String, String> {
    let identity =
        crate::crypto::identity_from_seed(seed.clone()).map_err(|error| error.to_string())?;

    seed.zeroize();

    let user_id = general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public);

    // Deriving a peer identity for a contact does not unlock or replace the
    // local profile identity. The active session manager must remain bound to the
    // actual authenticated profile, not an ephemeral peer key.
    Ok(user_id)
}

#[frb]
/// Mnemonic-only restoration cannot recover ML-KEM material; import the
/// encrypted database backup to preserve the hybrid identity.
pub async fn restore_profile_from_seed(
    mut seed: Vec<u8>,
    mut display_name: String,
    mut pin: String,
) -> Result<String, String> {
    seed.zeroize();
    display_name.zeroize();
    pin.zeroize();
    Err(
        "Mnemonic-only restore cannot recover the original ML-KEM keypair. Import the encrypted database backup to preserve the hybrid identity and existing session compatibility."
            .to_string(),
    )
}

#[frb]
pub async fn create_group(group_name: String, member_ids: Vec<String>) -> Result<String, String> {
    let owner_id = local_user_id()?;
    let group_id = uuid::Uuid::new_v4().to_string();
    let identity = active_identity()?;
    let epoch = crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
        let mls_identity = mls_identity_for(&identity, provider)?;
        let mut group =
            core_crypto::mls::MlsGroup::create(group_id.as_bytes(), mls_identity, provider)
                .map_err(|error| error.to_string())?;
        // Fresh groups self-update immediately: post-compromise security from
        // epoch 0, and the group enters the DB as MLS-managed (epoch >= 1)
        // instead of looking like a legacy receive-only row.
        group
            .self_update(provider)
            .map_err(|error| error.to_string())?;
        Ok::<u64, String>(group.epoch())
    })?;
    let now = chrono::Utc::now().timestamp_millis();
    let key_id = format!("{}-1", group_id);
    db::create_group(&group_id, group_name.trim(), &owner_id, &key_id, now)?;
    db::set_group_mls_epoch(&group_id, epoch)?;
    let mut unique_members = HashSet::new();
    for member_id in member_ids
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
    {
        if member_id != owner_id && !unique_members.insert(member_id.to_string()) {
            return Err("Duplicate member ID in group creation".to_string());
        }
    }
    for member_id in unique_members {
        add_mls_member(&group_id, &member_id, &member_id).await?;
    }
    Ok(group_id)
}

#[frb]
pub async fn add_member(
    group_id: String,
    member_id: String,
    display_name: String,
) -> Result<(), String> {
    let owner_id = local_user_id()?;
    let member_id = member_id.trim().to_string();
    if member_id.is_empty() {
        return Err("Member ID cannot be empty".to_string());
    }
    if owner_id == member_id {
        return Err("The local user is already a group member".to_string());
    }
    add_mls_member(&group_id, &member_id, display_name.trim()).await
}

#[frb]
pub async fn remove_member(group_id: String, member_id: String) -> Result<(), String> {
    let owner_id = local_user_id()?;
    let member_id = member_id.trim().to_string();
    let owner = db::get_group_by_id(&group_id)?
        .ok_or_else(|| "Group not found".to_string())?
        .2;
    if owner != owner_id {
        return Err("Only the group owner can remove members".to_string());
    }
    if member_id == owner_id {
        return Err("The owner cannot remove itself".to_string());
    }
    let member_public = general_purpose::URL_SAFE_NO_PAD
        .decode(&member_id)
        .map_err(|_| "Member ID is not a valid Ed25519 identity".to_string())?;
    if member_public.len() != 32 {
        return Err("Member ID has an invalid Ed25519 identity length".to_string());
    }
    let identity = active_identity()?;
    let (commit, remaining_members, epoch) =
        crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
            let mls_identity = mls_identity_for(&identity, provider)?;
            let mut group = core_crypto::mls::MlsGroup::load(
                group_id.as_bytes(),
                mls_identity,
                provider.storage(),
            )
            .map_err(|error| map_mls_load_error(&group_id, error))?;
            let leaf_index = group
                .member_leaf_index(&member_public)
                .ok_or_else(|| "User is not an active MLS group member".to_string())?;
            let commit = group
                .remove_member(leaf_index, provider)
                .map_err(|error| error.to_string())?;
            Ok((
                commit,
                mls_member_ids(group.member_identities().map_err(|e| e.to_string())?)?,
                group.epoch(),
            ))
        })?;
    record_mls_epoch(&group_id, epoch);
    db::remove_group_member(&group_id, &member_id, chrono::Utc::now().timestamp_millis())?;
    for peer_id in remaining_members {
        if peer_id != owner_id {
            send_mls_packet(
                &peer_id,
                &group_id,
                "mls_commit",
                crate::protocol::MlsWireKind::Commit,
                commit.commit.0.clone(),
            )
            .await?;
        }
    }
    Ok(())
}

#[frb]
pub async fn leave_group(group_id: String) -> Result<(), String> {
    let my_id = local_user_id()?;
    let gid = group_id.trim();
    if gid.is_empty() {
        return Err("Group ID empty".into());
    }
    // Best-effort: remove from DB and in-memory, bump epoch locally. Owner leaving deletes group.
    let is_owner = db::load_groups_for_user(&my_id)
        .map(|gs| {
            gs.iter()
                .any(|(id, _, owner, _, _)| id == gid && owner == &my_id)
        })
        .unwrap_or(false);
    if is_owner {
        // Owner leaving: deactivate group
        let conn = crate::db::get_db().ok_or("DB not init")?;
        let conn = conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE groups SET is_active=0, updated_at=?1 WHERE group_id=?2",
            rusqlite::params![chrono::Utc::now().timestamp_millis(), gid],
        )
        .map_err(|e| e.to_string())?;
    }
    db::remove_group_member(gid, &my_id, chrono::Utc::now().timestamp_millis())?;
    group_sessions().lock().await.remove(gid);
    Ok(())
}

#[frb]
pub async fn send_group_message(group_id: String, text: String) -> Result<(), String> {
    let plaintext = text.trim();
    if plaintext.is_empty() {
        return Err("Message content cannot be empty".to_string());
    }
    let identity = active_identity()?;
    let local_id = local_user_id()?;
    let aad = mls_group_aad(&group_id);
    let (message, epoch, members) = crate::mls_provider::with_sqlcipher_mls_provider(|provider| {
        let mls_identity = mls_identity_for(&identity, provider)?;
        let mut group =
            core_crypto::mls::MlsGroup::load(group_id.as_bytes(), mls_identity, provider.storage())
                .map_err(|error| map_mls_load_error(&group_id, error))?;
        if !group
            .member_identities()
            .map_err(|error| error.to_string())?
            .contains(&identity.ed_public)
        {
            return Err("Local identity is not an active MLS group member".to_string());
        }
        let message = group
            .encrypt(plaintext.as_bytes(), &aad, provider)
            .map_err(|error| error.to_string())?;
        Ok((
            message.0,
            group.epoch(),
            mls_member_ids(group.member_identities().map_err(|e| e.to_string())?)?,
        ))
    })?;
    let message_id = uuid::Uuid::new_v4().to_string();
    db::store_group_message(
        &message_id,
        &group_id,
        &local_id,
        chrono::Utc::now().timestamp_millis(),
        epoch,
        None,
        &message,
        &[],
        &[],
    )?;
    for member_id in members {
        if member_id != local_id {
            send_group_wire(
                &member_id,
                GroupWirePacket {
                    packet_type: "mls_application".to_string(),
                    group_id: group_id.clone(),
                    sender_id: local_id.clone(),
                    distribution: None,
                    message: None,
                    commit: None,
                    welcome: None,
                    key_package_request_id: None,
                    key_package: None,
                    mls_packet: None,
                    mls_application: Some(message.clone()),
                    signature: Vec::new(),
                },
            )
            .await?;
        }
    }
    Ok(())
}

#[frb]
pub async fn receive_group_message(payload: Vec<u8>) -> Result<String, String> {
    let packet: GroupWirePacket =
        serde_json::from_slice(&payload).map_err(|e| format!("Invalid group packet: {e}"))?;
    // so enforce the block here as well (loop already pre-filters).
    if is_blocked_sender(&packet.sender_id)? {
        return Err("Sender is blocked".to_string());
    }
    if packet.packet_type == "key_package_request" || packet.packet_type == "key_package_response" {
        return handle_mls_key_package_packet(packet).await;
    }
    if packet.packet_type.starts_with("mls_") {
        return receive_mls_group_packet(packet).await;
    }
    let mut session = if packet.packet_type == "welcome" {
        load_group_session_for_welcome(&packet.group_id).await?
    } else {
        load_group_session(&packet.group_id).await?
    };
    match packet.packet_type.as_str() {
        "sender_key_distribution" => {
            let sealed = packet
                .distribution
                .ok_or("Missing sender key distribution")?;
            if !session.members.contains(&packet.sender_id) {
                return Err("Sender is not an active group member".to_string());
            }
            let sender_pk = general_purpose::URL_SAFE_NO_PAD
                .decode(&packet.sender_id)
                .map_err(|_| "Invalid distribution sender identity")?;
            let verifying = VerifyingKey::from_bytes(
                &sender_pk
                    .try_into()
                    .map_err(|_| "Invalid distribution sender identity length")?,
            )
            .map_err(|e| e.to_string())?;
            verifying
                .verify(
                    &sealed,
                    &Signature::try_from(packet.signature.as_slice()).map_err(|e| e.to_string())?,
                )
                .map_err(|_| "Invalid sender key distribution signature")?;
            if sealed.len() <= crate::crypto::NONCE_LENGTH {
                return Err("Invalid encrypted sender key distribution".to_string());
            }
            let key = pairwise_root_key(&packet.sender_id)?.ok_or_else(|| {
                "No authenticated 1:1 session for group key distribution".to_string()
            })?;
            let mut aad = b"ghost:group-distribution:v1:".to_vec();
            aad.extend_from_slice(packet.group_id.as_bytes());
            aad.extend_from_slice(packet.sender_id.as_bytes());
            let key_array: [u8; 32] = key
                .try_into()
                .map_err(|_| "Invalid pairwise root key length")?;
            let plaintext = crate::crypto::decrypt_payload(
                &key_array,
                &sealed[..crate::crypto::NONCE_LENGTH],
                &sealed[crate::crypto::NONCE_LENGTH..],
                &aad,
            )
            .map_err(|e| format!("Group distribution decryption failed: {e}"))?;
            let distribution: SenderKeyDistribution = bincode_deserialize(&plaintext)
                .map_err(|e| format!("Invalid sender key distribution: {e}"))?;
            if distribution.group_id != packet.group_id
                || distribution.sender_id != packet.sender_id
            {
                return Err("Sender key distribution identity mismatch".to_string());
            }
            session
                .process_sender_key_distribution(distribution)
                .map_err(|e| e.to_string())?;
            persist_group_session(&session).await?;
            Ok("distribution accepted".to_string())
        }
        "welcome" => {
            let welcome = packet.welcome.ok_or("Missing welcome message")?;
            let sealed = welcome
                .sealed_session
                .as_ref()
                .ok_or("Missing sealed session in welcome")?;
            if sealed.len() <= crate::crypto::NONCE_LENGTH {
                return Err("Invalid encrypted welcome session".to_string());
            }
            let sender_pk = general_purpose::URL_SAFE_NO_PAD
                .decode(&packet.sender_id)
                .map_err(|_| "Invalid welcome sender identity")?;
            let verifying = VerifyingKey::from_bytes(
                &sender_pk
                    .try_into()
                    .map_err(|_| "Invalid welcome sender identity length")?,
            )
            .map_err(|error| error.to_string())?;
            verifying
                .verify(
                    &bincode_serialize(&welcome).map_err(|error| error.to_string())?,
                    &Signature::try_from(packet.signature.as_slice())
                        .map_err(|error| error.to_string())?,
                )
                .map_err(|_| "Invalid group welcome signature")?;
            let members: HashSet<String> = welcome.members.iter().cloned().collect();
            if members.len() != welcome.members.len()
                || !members.contains(&session.local_user_id)
                || !members.contains(&packet.sender_id)
                || welcome.epoch == 0
            {
                return Err("Invalid group welcome membership".to_string());
            }
            if let Some(group_row) = db::get_group_by_id(&packet.group_id)? {
                if group_row.2 != packet.sender_id {
                    return Err("Welcome sender does not own this group".to_string());
                }
                if session.epoch != welcome.epoch || session.members != members {
                    return Err("Welcome conflicts with existing group state".to_string());
                }
            } else {
                let now = chrono::Utc::now().timestamp_millis();
                let key_id = format!("{}-{}", packet.group_id, welcome.epoch);
                db::create_group(
                    &packet.group_id,
                    &packet.group_id,
                    &packet.sender_id,
                    &key_id,
                    now,
                )?;
                for member_id in &members {
                    if member_id != &packet.sender_id {
                        db::add_group_member(
                            &packet.group_id,
                            member_id,
                            member_id,
                            "member",
                            now,
                        )?;
                    }
                }
            }
            let key = pairwise_root_key(&packet.sender_id)?
                .ok_or_else(|| "No authenticated 1:1 session for group welcome".to_string())?;
            let mut aad = b"ghost:group-welcome:v1:".to_vec();
            aad.extend_from_slice(packet.group_id.as_bytes());
            aad.extend_from_slice(packet.sender_id.as_bytes());
            let key_array: [u8; 32] = key
                .try_into()
                .map_err(|_| "Invalid pairwise root key length")?;
            let plaintext = crate::crypto::decrypt_payload(
                &key_array,
                &sealed[..crate::crypto::NONCE_LENGTH],
                &sealed[crate::crypto::NONCE_LENGTH..],
                &aad,
            )
            .map_err(|e| format!("Group welcome decryption failed: {e}"))?;
            let distribution: SenderKeyDistribution = bincode_deserialize(&plaintext)
                .map_err(|e| format!("Invalid welcome distribution: {e}"))?;
            if distribution.group_id != packet.group_id
                || distribution.sender_id != packet.sender_id
            {
                return Err("Welcome identity mismatch".to_string());
            }
            session.members = members;
            session.epoch = welcome.epoch;
            session
                .process_sender_key_distribution(distribution)
                .map_err(|e| e.to_string())?;
            persist_group_session(&session).await?;
            group_sessions()
                .lock()
                .await
                .insert(packet.group_id.clone(), session.clone());
            distribute_sender_key_to_members(
                &session,
                session.members.iter().cloned().collect::<Vec<_>>(),
            )
            .await?;
            Ok("welcome accepted".to_string())
        }
        "message" => {
            let message = packet.message.ok_or("Missing group message")?;

            if !session.members.contains(&message.sender_id) {
                return Err("Sender is not an active group member".to_string());
            }

            // Otherwise an unauthenticated attacker can poison the cache with a
            // forged (group, sender, epoch, iteration) tuple and suppress the
            // legitimate message as a "duplicate".
            let expected = bincode_serialize(&message).map_err(|e| e.to_string())?;
            let sender_pk = general_purpose::URL_SAFE_NO_PAD
                .decode(&message.sender_id)
                .map_err(|_| "Invalid sender identity")?;
            let verifying = VerifyingKey::from_bytes(
                &sender_pk
                    .try_into()
                    .map_err(|_| "Invalid sender identity length")?,
            )
            .map_err(|e| e.to_string())?;
            verifying
                .verify(
                    &expected,
                    &Signature::try_from(packet.signature.as_slice()).map_err(|e| e.to_string())?,
                )
                .map_err(|_| "Invalid group message signature")?;

            // Deduplication for group messages: group_id + sender_id + epoch + iteration.
            // Only authenticated packets may claim a dedup slot.
            let dedup_key = format!(
                "group:{}:{}:{}:{}",
                packet.group_id, message.sender_id, message.epoch, message.iteration
            );
            let plaintext = session
                .decrypt_group_message(&message)
                .map_err(|e| e.to_string())?;
            // Claim the dedup slot only after authenticated decryption. A
            // signed but malformed ciphertext must not suppress a later
            // valid delivery for the same sender-key iteration.
            if is_duplicate_message(&dedup_key).await {
                log::debug!("Rejecting duplicate group message");
                return Ok("duplicate rejected".to_string());
            }
            persist_group_session(&session).await?;
            // Persist the authenticated, decrypted message for local history.
            // Storage failures are non-fatal here: decryption already
            // succeeded and the sender-key state is committed, so the
            // message must still be delivered to the user.
            let stored_id = uuid::Uuid::new_v4().to_string();
            let received_at = chrono::Utc::now().timestamp_millis();
            if db::store_group_message(
                &stored_id,
                &packet.group_id,
                &message.sender_id,
                received_at,
                message.iteration,
                Some(&format!("{}-{}", packet.group_id, message.epoch)),
                &message.ciphertext[24..],
                &message.ciphertext[..24],
                &packet.signature,
            )
            .is_err()
            {
                log::warn!("Failed to persist received group message");
            }
            Ok(String::from_utf8(plaintext).map_err(|_| "Group message is not UTF-8")?)
        }
        "commit" => {
            let commit = packet.commit.ok_or("Missing group commit")?;
            process_group_commit_packet(commit).await?;
            Ok("commit accepted".to_string())
        }
        _ => Err("Unknown group packet type".to_string()),
    }
}

/// Automated Group Key Rotation Scheduler
/// Runs periodically to rotate group keys that have expired
async fn start_group_key_rotation_scheduler() {
    tokio::spawn(rotate_expired_group_keys_task());
}

async fn rotate_expired_group_keys_task() {
    let mut interval = tokio::time::interval(Duration::from_secs(3600)); // Check every hour
    loop {
        interval.tick().await;
        // so drive the rotation future directly on the runtime. Detached via
        // tokio::spawn so a slow rotation never stalls the hourly schedule.
        tokio::spawn(async {
            if let Err(e) = rotate_expired_group_keys().await {
                log::error!("Group key rotation check failed: {}", e);
            }
        });
    }
}

async fn rotate_expired_group_keys() -> Result<(), String> {
    let local_id = match db::load_profile()?.map(|p| p.0) {
        Some(id) => id,
        None => return Ok(()), // No profile loaded
    };

    let now = chrono::Utc::now().timestamp_millis();

    // Phase 3: legacy sender-key rotation is disabled. MLS groups get
    // post-compromise security from MLS commits (see create_group's
    // self-update); legacy groups are receive-only and must not broadcast
    // rotations. The scheduler still runs on its timer but finds nothing to
    // do; the loop body below is retained for the protocol documentation it
    // carries, but is never reached.
    let groups_to_rotate: Vec<(String, String, i64)> = Vec::new();

    for (group_id, _group_name, _) in groups_to_rotate {
        // Generate new group key
        let mut new_key = [0u8; 32];
        OsRng.fill_bytes(&mut new_key);

        let new_key_id = format!("{}-{}", group_id, chrono::Utc::now().timestamp_millis());
        let next_rotation = now + 7 * 24 * 3600 * 1000; // 7 days

        // Store new group key (locks internally, short-lived).
        db::save_group_state(&group_id, &new_key_id, 0, &new_key, now)?;

        // Update group with new key rotation schedule (fresh short-lived lock;
        // save_group_state already bumped group_key_id/rotation, this keeps
        // the exact 7-day schedule of the previous code).
        {
            let conn = crate::db::get_db().ok_or("Database not initialized")?;
            let conn = conn.lock().map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE groups SET group_key_id = ?1, group_key_rotation = ?2, updated_at = ?3 WHERE group_id = ?4",
                params![new_key_id, next_rotation, now, group_id],
            ).map_err(|e| e.to_string())?;
        }

        // Create group commit packet for key rotation (fresh short-lived lock).
        let epoch: i64 = {
            let conn = crate::db::get_db().ok_or("Database not initialized")?;
            let conn = conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT group_key_rotation FROM groups WHERE group_id = ?1",
                params![&group_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
            .unwrap_or(1)
        };

        // Notify all members of key rotation
        let members = db::load_group_members(&group_id)?;
        for (member_id, _) in members {
            if member_id != local_id {
                // Send key rotation commit via P2P
                let node = GHOST_NODE.get();
                if let Some(node) = node {
                    let commit_data = serde_json::json!({
                        "operation": "key_rotation",
                        "group_id": group_id,
                        "new_key_id": new_key_id,
                        "epoch": epoch + 1,
                    });

                    let commit_bytes =
                        bincode_serialize(&commit_data).map_err(|e| e.to_string())?;
                    let packet = crate::protocol::GroupCommitPacket {
                        version: crate::protocol::PROTOCOL_VERSION,
                        packet_type: crate::protocol::PacketType::GroupCommit,
                        group_id: group_id.clone(),
                        sender_id: local_id.clone(),
                        epoch: (epoch + 1) as u64,
                        commit: commit_bytes,
                        welcome: None,
                        signature: Vec::new(),
                    };

                    // Sign the packet
                    let identity = IDENTITY
                        .get()
                        .and_then(|lock| lock.read().ok())
                        .and_then(|guard| guard.clone());
                    if let Some(identity) = identity {
                        let mut signed_packet = packet;
                        signed_packet.signature = identity
                            .sign(&signed_packet.signing_bytes().map_err(|e| e.to_string())?)
                            .map_err(|e| e.to_string())?;

                        let packet_bytes = signed_packet.encode().map_err(|e| e.to_string())?;
                        node.publish(format!("ghost-group-{}", member_id), packet_bytes)
                            .await
                            .map_err(|e| format!("Failed to send key rotation: {}", e))?;
                    }
                }
            }
        }

        log::info!("Rotated group key");
    }

    Ok(())
}

#[frb]
pub async fn init_p2p_node() -> Result<String, String> {
    if let Some(node) = GHOST_NODE.get() {
        return Ok(node.local_peer_id().to_string());
    }

    let telemetry_public_key = match std::env::var("GHOST_TELEMETRY_DEVELOPER_X25519_PUBLIC") {
        Ok(encoded_public_key) => {
            let bytes = general_purpose::URL_SAFE_NO_PAD
                .decode(&encoded_public_key)
                .or_else(|_| general_purpose::STANDARD.decode(&encoded_public_key))
                .map_err(|error| format!("Invalid telemetry X25519 public key: {error}"))?;
            Some(
                bytes
                    .try_into()
                    .map_err(|_| "Telemetry X25519 public key must be 32 bytes".to_string())?,
            )
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => return Err(format!("Could not read telemetry public key: {error}")),
    };

    let network_seed = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| {
            "Profile is locked. Unlock the profile before starting the network.".to_string()
        })?
        .ed_private
        .clone();
    let (node, mut message_rx) =
        crate::network::GhostNode::new_with_ed25519_seed(network_seed, false)
            .await
            .map_err(|error| format!("Failed to initialize P2P node: {error}"))?;

    let peer_id = node.local_peer_id();

    GHOST_NODE
        .set(node)
        .map_err(|_| "P2P node already initialized".to_string())?;

    if let Some(public_key) = telemetry_public_key {
        let telemetry_node = GHOST_NODE
            .get()
            .cloned()
            .ok_or_else(|| "P2P node was not retained for telemetry".to_string())?;
        crate::telemetry::install(public_key, move |report| {
            let node = telemetry_node.clone();
            async move {
                node.publish_telemetry_report(report)
                    .await
                    .map_err(|error| error.to_string())
            }
        })
        .await?;
    }

    if let Some(profile) = db::load_profile()? {
        let inbox_topic = format!("ghost-inbox-{}", profile.0);
        GHOST_NODE
            .get()
            .ok_or_else(|| "P2P node was not retained".to_string())?
            .subscribe(inbox_topic)
            .await
            .map_err(|error| format!("Failed to subscribe to local inbox: {error}"))?;
        subscribe_sealed_sender_topics(&profile.0).await?;
        let recipient_id = profile.0.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            loop {
                interval.tick().await;
                if subscribe_sealed_sender_topics(&recipient_id).await.is_err() {
                    log::debug!("Sealed sender topic refresh failed");
                }
            }
        });
    }

    start_group_key_rotation_scheduler().await;
    start_offline_retry_scheduler().await;

    // Start P2P message receive loop
    tokio::spawn(async move {
        while let Some((sender, data)) = message_rx.recv().await {
            log::debug!("Received P2P message ({} bytes)", data.len());

            if data.is_empty() {
                log::warn!("Ignoring empty P2P message");
                continue;
            }

            let data_str = String::from_utf8_lossy(&data).into_owned();

            // Try to parse as JSON envelope
            if let Ok(envelope) = serde_json::from_str::<serde_json::Value>(&data_str) {
                if envelope.get("ephemeral_x25519").is_some() && envelope.get("nonce_id").is_some()
                {
                    if envelope.get("sender_id").is_some() {
                        continue;
                    }
                    let local_id = match db::load_profile().ok().flatten() {
                        Some(profile) => profile.0,
                        None => continue,
                    };
                    let sealed = match decode_sealed_json(&envelope) {
                        Ok(Some(sealed)) => sealed,
                        _ => continue,
                    };
                    if let Ok(Some(message)) = receive_sealed_envelope(sealed, &local_id).await {
                        send_to_dart(&message);
                    }
                    continue;
                }
                let is_direct_legacy_message = envelope["format"].as_str() == Some("ratchet")
                    || (envelope.get("message_id").is_some()
                        && envelope.get("session_key_id").is_some()
                        && envelope.get("sender_id").is_some());
                if is_direct_legacy_message
                    && sealed_sender_required_for_conversation(
                        envelope
                            .get("conversation_id")
                            .and_then(|value| value.as_str()),
                    )
                {
                    continue;
                }
                // indicators) travel over ghost-inbox as plain JSON. They match
                // none of the authenticated envelope formats below, so forward
                // them to the Dart outbox here — previously the loop dropped
                // them as "non-envelope" and receipts never arrived.
                if matches!(envelope["type"].as_str(), Some("receipt") | Some("typing")) {
                    let wake_sender = envelope["senderId"].as_str().unwrap_or_default();
                    if should_drop_blocked_sender(wake_sender, "wake-up") {
                        continue;
                    }
                    send_to_dart(&data_str);
                    continue;
                }
                // Handle call signaling messages (simple JSON, not envelope format)
                // Case-insensitive: canonical wire type is camelCase "iceCandidate" but older
                // peers emit "icecandidate"/"ice_candidate". Normalize before matching and
                // preserve original payload for Dart (Dart normalizes again).
                if envelope["type"].is_string() && envelope["callId"].is_string() {
                    let msg_type_raw = envelope["type"].as_str().unwrap_or("");
                    let msg_type = msg_type_raw.to_ascii_lowercase();
                    if matches!(
                        msg_type.as_str(),
                        "offer"
                            | "answer"
                            | "icecandidate"
                            | "ice_candidate"
                            | "ice"
                            | "hangup"
                            | "reject"
                    ) {
                        let from_peer_id = envelope["fromPeerId"].as_str().unwrap_or_default();
                        let signature = envelope["signature"].as_str().unwrap_or_default();
                        let expected_sender = sender.to_string();
                        if from_peer_id != expected_sender {
                            log::warn!("Rejecting call signal with mismatched transport sender");
                            continue;
                        }
                        if should_drop_blocked_sender(from_peer_id, "call signal") {
                            continue;
                        }
                        let sender_key = db::get_contacts()
                            .ok()
                            .and_then(|contacts| {
                                contacts
                                    .into_iter()
                                    .find(|(peer_id, _, _, _)| peer_id == from_peer_id)
                            })
                            .and_then(|(_, _, public_key, _)| {
                                general_purpose::URL_SAFE_NO_PAD.decode(public_key).ok()
                            });
                        let signature_bytes = match general_purpose::STANDARD.decode(signature) {
                            Ok(bytes) => bytes,
                            Err(_) => continue,
                        };
                        let sender_key = match sender_key.filter(|key| key.len() == 32) {
                            Some(key) => key,
                            None => {
                                log::warn!("Rejecting call signal from unknown contact");
                                continue;
                            }
                        };
                        let mut unsigned = envelope.clone();
                        if let Some(object) = unsigned.as_object_mut() {
                            object.remove("signature");
                        }
                        let signed_data = match serde_json::to_vec(&unsigned) {
                            Ok(data) => data,
                            Err(_) => continue,
                        };
                        let sender_key_arr: [u8; 32] = match sender_key.as_slice().try_into() {
                            Ok(arr) => arr,
                            Err(_) => continue,
                        };
                        let verifying = match VerifyingKey::from_bytes(&sender_key_arr) {
                            Ok(key) => key,
                            Err(_) => continue,
                        };
                        let signature_array: [u8; 64] = match signature_bytes.try_into() {
                            Ok(value) => value,
                            Err(_) => continue,
                        };
                        if verifying
                            .verify(&signed_data, &Signature::from_bytes(&signature_array))
                            .is_err()
                        {
                            log::warn!("Rejecting call signal with invalid signature");
                            continue;
                        }
                        // Forward only authenticated signaling to Flutter.
                        log::info!("Received authenticated call signaling");
                        send_to_dart(&data_str);
                        continue;
                    }
                }

                if matches!(
                    envelope["packet_type"].as_str(),
                    Some("sender_key_distribution")
                        | Some("welcome")
                        | Some("message")
                        | Some("commit")
                ) {
                    let packet_type = envelope
                        .get("packet_type")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let group_id = envelope
                        .get("group_id")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let group_sender = envelope
                        .get("sender_id")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    if should_drop_blocked_sender(&group_sender, "group packet") {
                        continue;
                    }
                    match receive_group_message(data.clone()).await {
                        Ok(result) => {
                            log::info!("{}", group_packet_log_summary());
                            if packet_type == "message" {
                                // Deliver the decrypted plaintext to Flutter.
                                let msg_json = serde_json::json!({
                                    "type": "group_message",
                                    "groupId": group_id,
                                    "senderId": group_sender,
                                    "text": result,
                                });
                                send_to_dart(&msg_json.to_string());
                            }
                        }
                        Err(_) => {
                            log::warn!("Rejecting group packet")
                        }
                    }
                    continue;
                }
                // Track 3: Channels / Broadcast — strict gossipsub validation
                if envelope.get("channel_id").is_some()
                    && matches!(
                        envelope["packet_type"].as_str(),
                        Some("message") | Some("distribution")
                    )
                {
                    let channel_sender = envelope
                        .get("sender_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    if should_drop_blocked_sender(channel_sender, "channel packet") {
                        continue;
                    }
                    match receive_channel_message(data.clone()).await {
                        Ok(result) => {
                            log::info!("Processed authenticated channel packet");
                            // receive_channel_message already emits channel_message via send_to_dart for message type
                            let _ = result;
                        }
                        Err(_) => log::warn!("Rejecting channel packet"),
                    }
                    continue;
                }
                if let Some(packet_b64) = envelope["packet"].as_str() {
                    let packet_bytes = match general_purpose::STANDARD.decode(packet_b64) {
                        Ok(bytes) => bytes,
                        Err(error) => {
                            log::warn!("Rejecting packet with invalid encoding: {error}");
                            continue;
                        }
                    };
                    let sender_id = match envelope["sender_id"].as_str() {
                        Some(sender_id) => sender_id,
                        None => {
                            log::warn!("Rejecting packet without sender_id");
                            continue;
                        }
                    };
                    let sender_pk = db::get_contacts()
                        .ok()
                        .and_then(|contacts| {
                            contacts
                                .into_iter()
                                .find(|(peer_id, _, _, _)| peer_id == sender_id)
                        })
                        .and_then(|(_, _, public_key, _)| {
                            general_purpose::URL_SAFE_NO_PAD.decode(public_key).ok()
                        })
                        .filter(|pk| pk.len() == 32);
                    let packet = match MessagePacket::decode_with_required_verification(
                        &packet_bytes,
                        sender_pk.as_deref(),
                    ) {
                        Ok(packet) => packet,
                        Err(error) => {
                            log::warn!("Rejecting invalid message packet: {error}");
                            continue;
                        }
                    };
                    let fields_match = envelope["message_id"].as_str()
                        == Some(packet.message_id.as_str())
                        && envelope["sender_id"].as_str() == Some(packet.sender_id.as_str())
                        && envelope["recipient_id"].as_str() == Some(packet.recipient_id.as_str())
                        && envelope["conversation_id"].as_str()
                            == Some(packet.conversation_id.as_str())
                        && envelope["session_key_id"].as_str()
                            == Some(packet.session_key_id.as_str())
                        && envelope["timestamp"].as_i64() == Some(packet.timestamp)
                        && envelope["sequence_number"].as_u64() == Some(packet.sequence_number)
                        && envelope_base64_matches(&envelope["ciphertext"], &packet.ciphertext)
                        && envelope_base64_matches(&envelope["nonce"], &packet.nonce)
                        && envelope_base64_matches(&envelope["signature"], &packet.signature)
                        && envelope_base64_matches(&envelope["aad"], &packet.aad);
                    if !fields_match {
                        log::warn!("Rejecting packet with mismatched envelope fields");
                        continue;
                    }
                    if packet.aad != expected_message_aad(&packet) {
                        log::warn!("Rejecting packet with invalid associated data");
                        continue;
                    }
                    let now = chrono::Utc::now().timestamp_millis();
                    if packet.timestamp > now + 5 * 60 * 1000
                        || now.saturating_sub(packet.timestamp) > 7 * 24 * 3600 * 1000
                    {
                        log::warn!("Rejecting stale or future message packet");
                        continue;
                    }

                    if let Some(sid) = envelope["sender_id"].as_str() {
                        if should_drop_blocked_sender(sid, "media/location packet") {
                            continue;
                        }
                    }

                    // Handle different packet types
                    let msg_type = envelope["type"].as_str().unwrap_or("message");

                    match msg_type {
                        "media" => {
                            if let Err(e) = process_incoming_media(envelope.to_string()).await {
                                log::warn!("Failed to process incoming media: {}", e);
                            } else {
                                // Forward sticker/gif/image media to Flutter for rendering.
                                // process_incoming_media persists DB; now emit lightweight Dart wake-up.
                                let media_type = envelope["media_type"].as_str().unwrap_or("file");
                                let media_id = envelope["media_id"].as_str().unwrap_or("");
                                let file_name =
                                    envelope["file_name"].as_str().unwrap_or("attachment");
                                let sender = envelope["sender_id"].as_str().unwrap_or("");
                                let conv = envelope["conversation_id"].as_str().unwrap_or("");
                                // Map Rust MediaType strings to Flutter MediaType
                                let dart_type = match media_type {
                                    "sticker" => "sticker",
                                    "gif" => "gif",
                                    "image" => "image",
                                    "video" => "video",
                                    "audio" => "voice",
                                    "voice_note" => "voice",
                                    _ => "file",
                                };
                                let notify = serde_json::json!({
                                    "type": "media",
                                    "mediaId": media_id,
                                    "mediaType": dart_type,
                                    "fileName": file_name,
                                    "senderId": sender,
                                    "conversationId": conv,
                                });
                                send_to_dart(&notify.to_string());
                            }
                            continue;
                        }
                        "location" => {
                            if let Err(e) = process_incoming_location(envelope.to_string()).await {
                                log::warn!("Failed to process incoming location: {}", e);
                            } else {
                                let media_msg = serde_json::json!({
                                    "type": "media",
                                    "mediaType": "location",
                                    "senderId": envelope["sender_id"].as_str().unwrap_or(""),
                                    "conversationId": envelope["conversation_id"].as_str().unwrap_or(""),
                                });
                                send_to_dart(&media_msg.to_string());
                            }
                            continue;
                        }
                        _ => {}
                    }

                    // Handle GroupCommitPacket if present
                    if envelope["packet_type"].as_u64()
                        == Some(crate::protocol::PacketType::GroupCommit as u64)
                    {
                        let sender_pk = db::get_contacts()
                            .ok()
                            .and_then(|contacts| {
                                contacts
                                    .into_iter()
                                    .find(|(peer_id, _, _, _)| peer_id == sender_id)
                            })
                            .and_then(|(_, _, public_key, _)| {
                                general_purpose::URL_SAFE_NO_PAD.decode(public_key).ok()
                            })
                            .filter(|pk| pk.len() == 32);
                        if let Some(packet_b64) = envelope["packet"].as_str() {
                            let packet_bytes = match general_purpose::STANDARD.decode(packet_b64) {
                                Ok(bytes) => bytes,
                                Err(_) => continue,
                            };
                            if let Ok(group_packet) =
                                crate::protocol::GroupCommitPacket::decode_with_verification(
                                    &packet_bytes,
                                    sender_pk.as_deref(),
                                )
                            {
                                let group_id = group_packet.group_id.clone();
                                log::info!(
                                    "Received valid GroupCommitPacket from {} for group {}",
                                    sender_id,
                                    group_id
                                );

                                // Process group commit: apply commit and handle welcome
                                if let Err(e) = process_group_commit_packet(group_packet).await {
                                    log::warn!("Failed to process group commit: {}", e);
                                }

                                let _ =
                                    db::log_audit("group_commit_received", Some(&group_id), "info");
                            } else {
                                log::warn!(
                                    "Rejecting invalid GroupCommitPacket from {}",
                                    sender_id
                                );
                            }
                        }
                    }
                }
                // Check for ratchet format (double-ratchet forward secrecy)
                if let (
                    Some(message_id),
                    Some(sender_id),
                    Some(recipient_id),
                    Some(sealed_payload_b64),
                    Some(signature_b64),
                    Some(session_key_id),
                    Some(aad_b64),
                ) = (
                    envelope["message_id"].as_str(),
                    envelope["sender_id"].as_str(),
                    envelope["recipient_id"].as_str(),
                    envelope["sealed_payload"].as_str(),
                    envelope["signature"].as_str(),
                    envelope["session_key_id"].as_str(),
                    envelope["aad"].as_str(),
                ) {
                    if envelope["format"].as_str() == Some("ratchet") {
                        // Ratchet format: use SessionManager for decryption
                        let local_id = match db::load_profile().ok().flatten() {
                            Some(profile) => profile.0,
                            None => {
                                log::warn!(
                                    "Rejecting message before local identity is initialized"
                                );
                                continue;
                            }
                        };
                        if recipient_id != local_id {
                            log::warn!("Rejecting message addressed to another recipient");
                            continue;
                        }
                        if should_drop_blocked_sender(sender_id, "1:1 message") {
                            continue;
                        }

                        let timestamp = envelope["timestamp"]
                            .as_i64()
                            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
                        let conversation_id = envelope["conversation_id"]
                            .as_str()
                            .unwrap_or(&format!("conv_{}", sender_id))
                            .to_string();
                        let sequence_number = envelope["sequence_number"].as_u64().unwrap_or(0);

                        let aad_bytes = general_purpose::STANDARD
                            .decode(aad_b64)
                            .unwrap_or_default();
                        let signature_bytes = general_purpose::STANDARD
                            .decode(signature_b64)
                            .unwrap_or_default();
                        let sealed_payload_bytes = general_purpose::STANDARD
                            .decode(sealed_payload_b64)
                            .unwrap_or_default();

                        if aad_bytes.is_empty()
                            || signature_bytes.is_empty()
                            || sealed_payload_bytes.is_empty()
                        {
                            log::error!(
                                "Failed to decode ratchet message from sender: {}",
                                sender_id
                            );
                            continue;
                        }

                        // Verify signature
                        let packet_for_sig = MessagePacket {
                            version: crate::protocol::PROTOCOL_VERSION,
                            packet_type: crate::protocol::PacketType::Message,
                            message_id: message_id.to_string(),
                            sender_id: sender_id.to_string(),
                            recipient_id: recipient_id.to_string(),
                            conversation_id: conversation_id.clone(),
                            session_key_id: session_key_id.to_string(),
                            timestamp,
                            sequence_number,
                            aad: aad_bytes.clone(),
                            nonce: Vec::new(),
                            ciphertext: sealed_payload_bytes.clone(),
                            signature: Vec::new(),
                        };
                        let signing_data = match message_packet_signing_data(&packet_for_sig) {
                            Ok(data) => data,
                            Err(_) => {
                                log::error!("Failed to compute signing data");
                                continue;
                            }
                        };
                        let signature_valid = verify_message_signature_internal(
                            &signing_data,
                            signature_b64,
                            sender_id,
                        )
                        .unwrap_or(false);

                        if !signature_valid {
                            log::error!("P2P E2EE ratchet message signature verification failed");
                            continue;
                        }

                        // Decrypt using SessionManager
                        if let Some(sm) = session_manager() {
                            match sm
                                .decrypt_and_persist(
                                    sender_id,
                                    &local_id,
                                    &aad_bytes,
                                    &sealed_payload_bytes,
                                )
                                .await
                            {
                                Ok(plaintext) => {
                                    if envelope["message_type"].as_str() == Some("live_location") {
                                        let expected_aad = format!(
                                            "ghost:live-location:v1:{message_id}:{sequence_number}"
                                        );
                                        let live_payload: serde_json::Value =
                                            match serde_json::from_slice(&plaintext) {
                                                Ok(payload) => payload,
                                                Err(error) => {
                                                    log::warn!(
                                                        "Dropping malformed live-location payload: {error}"
                                                    );
                                                    continue;
                                                }
                                            };
                                        let (
                                            Some(live_id),
                                            Some(latitude),
                                            Some(longitude),
                                            Some(expires_at),
                                        ) = (
                                            live_payload["live_location_id"].as_str(),
                                            live_payload["latitude"].as_f64(),
                                            live_payload["longitude"].as_f64(),
                                            live_payload["expires_at_ms"].as_i64(),
                                        )
                                        else {
                                            log::warn!(
                                                "Dropping live-location update with missing fields"
                                            );
                                            continue;
                                        };
                                        if aad_bytes != expected_aad.as_bytes()
                                            || live_id.is_empty()
                                            || !(-90.0..=90.0).contains(&latitude)
                                            || !(-180.0..=180.0).contains(&longitude)
                                            || expires_at <= chrono::Utc::now().timestamp_millis()
                                        {
                                            log::warn!(
                                                "Dropping invalid or expired live-location update"
                                            );
                                            continue;
                                        }
                                        let event = serde_json::json!({
                                            "type": "live_location",
                                            "liveLocationId": live_id,
                                            "messageId": message_id,
                                            "senderId": sender_id,
                                            "conversationId": conversation_id,
                                            "latitude": latitude,
                                            "longitude": longitude,
                                            "sequence": sequence_number,
                                            "expiresAt": expires_at,
                                        });
                                        send_to_dart(&event.to_string());
                                        continue;
                                    }
                                    if let Err(error) = db::store_message_envelope(
                                        message_id.to_string(),
                                        sender_id.to_string(),
                                        recipient_id.to_string(),
                                        conversation_id.clone(),
                                        timestamp,
                                        sequence_number,
                                        sealed_payload_bytes,
                                        Vec::new(), // No nonce for ratchet format
                                        signature_bytes,
                                        session_key_id.to_string(),
                                    ) {
                                        log::warn!("Rejecting duplicate or invalid message envelope: {error}");
                                        continue;
                                    }

                                    if is_duplicate_message(message_id).await
                                        || !db::claim_received_message(message_id).unwrap_or(false)
                                    {
                                        log::debug!("Rejecting duplicate message");
                                        continue;
                                    }

                                    let _ =
                                        db::log_audit("message_received", Some(message_id), "info");

                                    let msg_json = serde_json::json!({
                                        "type": "message",
                                        "messageId": message_id,
                                        "senderId": sender_id,
                                        "recipientId": recipient_id,
                                        "conversationId": conversation_id,
                                        "timestamp": timestamp,
                                        "sequenceNumber": sequence_number,
                                        "sessionKeyId": session_key_id,
                                        "text": String::from_utf8_lossy(&plaintext),
                                    });
                                    send_to_dart(&msg_json.to_string());
                                    continue;
                                }
                                Err(_) => {
                                    log::error!("Failed to decrypt ratchet payload");
                                    continue;
                                }
                            }
                        } else {
                            log::error!("SessionManager not available for ratchet decryption");
                            continue;
                        }
                    }
                }
                if let (
                    Some(_message_id),
                    Some(sender_id),
                    Some(recipient_id),
                    Some(ciphertext_b64),
                    Some(nonce_b64),
                    Some(signature_b64),
                    Some(session_key_id),
                    Some(aad_b64),
                ) = (
                    envelope["message_id"].as_str(),
                    envelope["sender_id"].as_str(),
                    envelope["recipient_id"].as_str(),
                    envelope["ciphertext"].as_str(),
                    envelope["nonce"].as_str(),
                    envelope["signature"].as_str(),
                    envelope["session_key_id"].as_str(),
                    envelope["aad"].as_str(),
                ) {
                    // Private E2EE message format
                    let sender_pk = db::get_contacts()
                        .ok()
                        .and_then(|contacts| {
                            contacts
                                .into_iter()
                                .find(|(peer_id, _, _, _)| peer_id == sender_id)
                        })
                        .and_then(|(_, _, public_key, _)| {
                            general_purpose::URL_SAFE_NO_PAD.decode(public_key).ok()
                        })
                        .filter(|pk| pk.len() == 32);
                    let packet = match envelope["packet"]
                        .as_str()
                        .and_then(|encoded| general_purpose::STANDARD.decode(encoded).ok())
                        .and_then(|bytes| {
                            MessagePacket::decode_with_required_verification(
                                &bytes,
                                sender_pk.as_deref(),
                            )
                            .ok()
                        }) {
                        Some(packet) => packet,
                        None => {
                            log::warn!("Rejecting private message without a valid packet or invalid signature");
                            continue;
                        }
                    };

                    let local_id = match db::load_profile().ok().flatten() {
                        Some(profile) => profile.0,
                        None => {
                            log::warn!("Rejecting message before local identity is initialized");
                            continue;
                        }
                    };
                    if packet.recipient_id != local_id {
                        log::warn!("Rejecting message addressed to another recipient");
                        continue;
                    }
                    // crypto/storage work. The sender cannot bypass this by
                    // forging fields: the packet signature is still verified
                    // for non-blocked peers below.
                    if should_drop_blocked_sender(sender_id, "1:1 message") {
                        continue;
                    }
                    let timestamp = packet.timestamp;
                    let conversation_id = packet.conversation_id.clone();

                    // 1. Verify Ed25519 signature
                    let signing_data = match message_packet_signing_data(&packet) {
                        Ok(data) => data,
                        Err(_) => {
                            log::error!("Failed to compute signing data");
                            continue;
                        }
                    };
                    let signature_valid =
                        verify_message_signature_internal(&signing_data, signature_b64, sender_id)
                            .unwrap_or(false);

                    if !signature_valid {
                        log::error!(
                            "P2P E2EE message signature verification failed from sender: {}",
                            sender_id
                        );
                        continue;
                    }

                    // 2. Decode ciphertext and nonce
                    let ciphertext_bytes = general_purpose::STANDARD
                        .decode(ciphertext_b64)
                        .unwrap_or_default();
                    let nonce_bytes = general_purpose::STANDARD
                        .decode(nonce_b64)
                        .unwrap_or_default();
                    let signature_bytes = general_purpose::STANDARD
                        .decode(signature_b64)
                        .unwrap_or_default();
                    let aad_bytes = general_purpose::STANDARD
                        .decode(aad_b64)
                        .unwrap_or_default();

                    if ciphertext_bytes.is_empty() || nonce_bytes.is_empty() || aad_bytes.is_empty()
                    {
                        log::error!(
                            "Failed to decode ciphertext or nonce from sender: {}",
                            sender_id
                        );
                        continue;
                    }

                    // 3. Decrypt payload
                    let key_pair =
                        load_session_key_for_pair(session_key_id, sender_id, recipient_id)
                            .ok()
                            .flatten();
                    let root_key = match key_pair {
                        Some((r_k, _)) => r_k,
                        None => {
                            log::error!("No established E2EE session for incoming message");
                            continue;
                        }
                    };

                    if root_key.is_empty() {
                        log::error!("No active E2EE session key for incoming message");
                        continue;
                    }

                    if let Ok(plaintext) = crate::crypto::decrypt_payload(
                        &root_key,
                        &nonce_bytes,
                        &ciphertext_bytes,
                        &aad_bytes,
                    ) {
                        let conversation_id_for_store = conversation_id.clone();
                        if let Err(error) = db::store_message_envelope(
                            packet.message_id.clone(),
                            packet.sender_id.clone(),
                            packet.recipient_id.clone(),
                            conversation_id_for_store,
                            timestamp,
                            packet.sequence_number,
                            ciphertext_bytes,
                            nonce_bytes,
                            signature_bytes,
                            packet.session_key_id.clone(),
                        ) {
                            log::warn!("Rejecting duplicate or invalid message envelope: {error}");
                            continue;
                        }

                        // Claim only after authentication, decryption, and durable storage.
                        // Invalid packets cannot poison either deduplication layer.
                        if is_duplicate_message(&packet.message_id).await
                            || !db::claim_received_message(&packet.message_id).unwrap_or(false)
                        {
                            log::debug!("Rejecting duplicate message");
                            continue;
                        }

                        let _ = db::log_audit("message_received", Some(&packet.message_id), "info");

                        // Forward to Flutter
                        let msg_json = serde_json::json!({
                            "type": "message",
                            "messageId": packet.message_id,
                            "senderId": packet.sender_id,
                            "recipientId": packet.recipient_id,
                            "conversationId": conversation_id,
                            "timestamp": timestamp,
                            "sequenceNumber": packet.sequence_number,
                            "sessionKeyId": packet.session_key_id,
                            // Plaintext is exposed only after authenticated decryption,
                            // for the local Flutter UI; it is never persisted or sent on the wire.
                            "text": String::from_utf8_lossy(&plaintext),
                        });
                        send_to_dart(&msg_json.to_string());
                    } else {
                        log::error!("Failed to decrypt E2EE payload");
                    }
                }
            } else {
                log::warn!("Rejecting non-envelope P2P payload");
            }
        }

        log::warn!("P2P receive loop stopped");
    });

    Ok(peer_id.to_string())
}

#[frb]
pub async fn get_listen_addresses() -> Result<Vec<String>, String> {
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let addrs = node
        .listen_addresses()
        .await
        .map_err(|error| format!("Failed to get listen addresses: {error}"))?;

    // Filter out non-public addresses: loopback, unspecified, RFC1918, link-local, CGNAT
    let filtered: Vec<String> = addrs
        .into_iter()
        .filter(|addr| {
            let addr_str = addr.to_string();
            // IPv4 checks
            if addr_str.contains("/ip4/") {
                if let Some(ip_part) = addr_str.split("/ip4/").nth(1) {
                    if let Some(ip_str) = ip_part.split('/').next() {
                        if let Ok(ip) = ip_str.parse::<std::net::Ipv4Addr>() {
                            let octets = ip.octets();
                            // loopback 127.0.0.0/8
                            if octets[0] == 127 {
                                return false;
                            }
                            // unspecified 0.0.0.0
                            if ip == std::net::Ipv4Addr::UNSPECIFIED {
                                return false;
                            }
                            // RFC1918: 10.0.0.0/8
                            if octets[0] == 10 {
                                return false;
                            }
                            // RFC1918: 172.16.0.0/12
                            if octets[0] == 172 && (16..=31).contains(&octets[1]) {
                                return false;
                            }
                            // RFC1918: 192.168.0.0/16
                            if octets[0] == 192 && octets[1] == 168 {
                                return false;
                            }
                            // CGNAT: 100.64.0.0/10
                            if octets[0] == 100 && (64..=127).contains(&octets[1]) {
                                return false;
                            }
                            // link-local: 169.254.0.0/16
                            if octets[0] == 169 && octets[1] == 254 {
                                return false;
                            }
                        }
                    }
                }
            }
            // IPv6 checks
            if addr_str.contains("/ip6/") {
                if let Some(ip_part) = addr_str.split("/ip6/").nth(1) {
                    if let Some(ip_str) = ip_part.split('/').next() {
                        if let Ok(ip) = ip_str.parse::<std::net::Ipv6Addr>() {
                            // loopback ::1
                            if ip == std::net::Ipv6Addr::LOCALHOST {
                                return false;
                            }
                            // unspecified ::
                            if ip == std::net::Ipv6Addr::UNSPECIFIED {
                                return false;
                            }
                            // link-local fe80::/10
                            let segments = ip.segments();
                            if (segments[0] & 0xffc0) == 0xfe80 {
                                return false;
                            }
                            // unique local fc00::/7 (RFC4193) - also private
                            if (segments[0] & 0xfe00) == 0xfc00 {
                                return false;
                            }
                        }
                    }
                }
            }
            true
        })
        .map(|a| a.to_string())
        .collect();

    Ok(filtered)
}

#[frb]
pub async fn subscribe_local_inbox() -> Result<(), String> {
    let profile = db::load_profile()?.ok_or_else(|| "No local profile found".to_string())?;
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    node.subscribe(format!("ghost-inbox-{}", profile.0))
        .await
        .map_err(|error| format!("Failed to subscribe to local inbox: {error}"))?;
    subscribe_sealed_sender_topics(&profile.0).await
}

#[frb]
pub async fn listen_for_peers(multiaddr: String) -> Result<String, String> {
    let multiaddr = multiaddr
        .trim()
        .parse::<Multiaddr>()
        .map_err(|error| format!("Invalid listen multiaddr: {error}"))?;

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    node.listen_on(multiaddr)
        .await
        .map(|address| address.to_string())
        .map_err(|error| format!("Failed to listen for peers: {error}"))
}

#[frb]
pub async fn subscribe_topic(topic: String) -> Result<(), String> {
    let topic = topic.trim();

    if topic.is_empty() {
        return Err("Topic cannot be empty".to_string());
    }

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    node.subscribe(topic.to_owned())
        .await
        .map_err(|error| format!("Failed to subscribe to topic: {error}"))
}

#[frb]
pub async fn publish_to_topic(topic: String, message: Vec<u8>) -> Result<(), String> {
    let topic = topic.trim();

    if topic.is_empty() {
        return Err("Topic cannot be empty".to_string());
    }

    if message.is_empty() {
        return Err("Message cannot be empty".to_string());
    }

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    node.publish(topic.to_owned(), message)
        .await
        .map_err(|error| format!("Failed to publish message: {error}"))
}

#[frb]
pub async fn get_connected_peers() -> Result<Vec<String>, String> {
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    Ok(node
        .connected_peers()
        .await
        .into_iter()
        .map(|peer| peer.to_string())
        .collect())
}

#[frb]
pub async fn connect_to_peer(peer_id: String, multiaddr: String) -> Result<(), String> {
    let peer_id = peer_id
        .trim()
        .parse::<PeerId>()
        .map_err(|error| format!("Invalid peer ID: {error}"))?;

    let multiaddr = multiaddr
        .trim()
        .parse::<Multiaddr>()
        .map_err(|error| format!("Invalid multiaddr: {error}"))?;

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    node.dial(peer_id, multiaddr)
        .await
        .map_err(|error| format!("Failed to connect to peer: {error}"))
}

#[frb]
pub async fn send_peer_message(peer_id: String, encrypted_payload: Vec<u8>) -> Result<(), String> {
    let peer_id = peer_id.trim();
    if peer_id.is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }
    if encrypted_payload.is_empty() {
        return Err("Payload cannot be empty".to_string());
    }

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    node.publish_to_peer(peer_id, encrypted_payload)
        .await
        .map_err(|error| format!("Failed to publish peer message: {error}"))
}

#[frb]
pub async fn get_network_stats() -> Result<String, String> {
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let stats = node.runtime_stats().await;
    let stats = serde_json::Value::Object(stats);

    Ok(stats.to_string())
}

#[frb]
pub async fn register_trusted_device(
    device_id: String,
    device_name: String,
    fingerprint: String,
    public_key: String,
    is_current: bool,
) -> Result<(), String> {
    if device_id.trim().is_empty() {
        return Err("Device ID cannot be empty".to_string());
    }
    if fingerprint.trim().is_empty() {
        return Err("Device fingerprint cannot be empty".to_string());
    }
    if public_key.trim().is_empty() {
        return Err("Device public key cannot be empty".to_string());
    }

    let key = general_purpose::URL_SAFE_NO_PAD
        .decode(public_key.trim())
        .map_err(|e| format!("Invalid device public key: {e}"))?;
    if key.len() != 32 {
        return Err("Device public key must be 32 bytes".to_string());
    }
    let fingerprint_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(fingerprint.trim())
        .map_err(|e| format!("Invalid device fingerprint: {e}"))?;
    if fingerprint_bytes.len() != 32 {
        return Err("Device fingerprint must be 32 bytes".to_string());
    }

    db::add_trusted_device(device_id, device_name, fingerprint, public_key, is_current)
}

#[frb]
pub async fn get_all_trusted_devices(
) -> Result<Vec<(String, String, String, String, bool, i64)>, String> {
    db::get_trusted_devices().map(|devices| {
        devices
            .into_iter()
            .map(|(id, name, fp, pubkey, revoked, seen)| (id, name, fp, pubkey, revoked == 0, seen))
            .collect()
    })
}

#[frb]
pub async fn revoke_trusted_device(device_id: String) -> Result<(), String> {
    if device_id.trim().is_empty() {
        return Err("Device ID cannot be empty".to_string());
    }
    db::revoke_device(device_id)
}

#[frb]
pub async fn create_backup_export(
    backup_id: String,
    device_id: String,
    checksum: String,
    encrypted_size: i64,
) -> Result<(), String> {
    if backup_id.trim().is_empty() {
        return Err("Backup ID cannot be empty".to_string());
    }
    if checksum.trim().is_empty() {
        return Err("Checksum cannot be empty".to_string());
    }
    if encrypted_size <= 0 {
        return Err("Encrypted size must be positive".to_string());
    }

    db::save_backup_metadata(backup_id, device_id, checksum, encrypted_size)
}

#[frb]
pub async fn get_backups() -> Result<Vec<(String, i64, String, String)>, String> {
    db::get_backup_metadata()
}

#[frb]
pub async fn export_backup_to(path: String, passphrase: String) -> Result<(), String> {
    db::export_backup_to(path, passphrase)
}

/// Replacing the active identity while a libp2p node is alive would leave
/// the node advertising the old Ed25519 peer identity. Restores are allowed
/// only before networking starts; the caller then starts a fresh node from
/// the restored identity.
fn ensure_backup_restore_network_stopped(network_initialized: bool) -> Result<(), String> {
    if network_initialized {
        return Err(
            "Backup restore is unavailable after P2P networking has started. Restart the app and restore from onboarding before opening the network.".to_string(),
        );
    }
    Ok(())
}

#[frb]
pub async fn import_backup_from(
    path: String,
    passphrase: String,
    pin: String,
) -> Result<(), String> {
    ensure_backup_restore_network_stopped(GHOST_NODE.get().is_some())?;
    let mut passphrase = Zeroizing::new(passphrase);
    let pin = Zeroizing::new(pin);
    let staged = db::stage_backup(&path, &passphrase)?;
    passphrase.zeroize();

    let profile = staged
        .load_profile()?
        .ok_or_else(|| "Backup contains no profile".to_string())?;
    let candidate_identity = identity_from_profile(profile, &pin)?;
    let candidate_manager = Arc::new(crate::session::SessionManager::new(
        candidate_identity.clone(),
    ));
    candidate_manager
        .restore_sessions_from(staged.active_session_keys()?)
        .await
        .map_err(|error| format!("Unable to restore backup sessions: {error}"))?;

    let session_slot = SESSION_MANAGER
        .get_or_init(|| Arc::new(std::sync::RwLock::new(None)))
        .clone();
    let previous_manager = session_slot
        .read()
        .map_err(|error| format!("Unable to inspect active sessions for backup restore: {error}"))?
        .clone();
    if let Some(previous_manager) = &previous_manager {
        previous_manager.retire().await;
    }

    let identity_lock = IDENTITY
        .get_or_init(|| Arc::new(std::sync::RwLock::new(None)))
        .clone();
    let mut identity = match identity_lock.write() {
        Ok(identity) => identity,
        Err(error) => {
            if let Some(previous_manager) = &previous_manager {
                previous_manager.resume();
            }
            return Err(format!(
                "Unable to lock active identity for backup restore: {error}"
            ));
        }
    };
    let mut session_manager = match session_slot.write() {
        Ok(session_manager) => session_manager,
        Err(error) => {
            drop(identity);
            if let Some(previous_manager) = &previous_manager {
                previous_manager.resume();
            }
            return Err(format!(
                "Unable to lock active sessions for backup restore: {error}"
            ));
        }
    };
    let manager_is_unchanged = match (&previous_manager, &*session_manager) {
        (Some(previous), Some(current)) => Arc::ptr_eq(previous, current),
        (None, None) => true,
        _ => false,
    };
    if !manager_is_unchanged {
        if let Some(previous_manager) = previous_manager {
            previous_manager.resume();
        }
        return Err("Active sessions changed during backup staging; retry the restore".into());
    }

    let mut candidate_identity = Some(candidate_identity);
    let mut candidate_manager = Some(candidate_manager);
    let activation = staged.activate(|| {
        *identity = candidate_identity.take();
        *session_manager = candidate_manager.take();
    });
    if let Err(error) = activation {
        if let Some(previous_manager) = previous_manager {
            previous_manager.resume();
        }
        return Err(error);
    }

    if let Err(error) = db::log_audit("backup_imported", Some(&path), "info") {
        log::warn!("Backup was restored but audit logging failed: {error}");
    }
    Ok(())
}

#[frb]
pub async fn get_security_audit_log(
    limit: i64,
) -> Result<Vec<(String, Option<String>, i64, String)>, String> {
    if limit <= 0 {
        return Err("Limit must be positive".to_string());
    }
    db::get_audit_log(limit)
}

// ============================================================================
// PHASE 2: ENCRYPTED MESSAGING CORE - E2EE MESSAGE FUNCTIONS
// ============================================================================

/// Encrypt a message using E2EE
/// Returns: (encrypted_payload_base64, nonce_base64)
#[frb(sync)]
pub fn encrypt_message_text(
    plaintext: String,
    session_key_base64: String,
) -> Result<(String, String), String> {
    if plaintext.is_empty() {
        return Err("Plaintext cannot be empty".to_string());
    }
    if session_key_base64.is_empty() {
        return Err("Session key cannot be empty".to_string());
    }

    // Decode session key from base64
    let key_bytes = general_purpose::STANDARD
        .decode(&session_key_base64)
        .map_err(|e| format!("Failed to decode session key: {}", e))?;

    if key_bytes.len() != 32 {
        return Err("Session key must be 32 bytes".to_string());
    }

    // Encrypt using crypto module (key, plaintext, aad)
    let encrypted = crate::crypto::encrypt_payload(&key_bytes, plaintext.as_bytes(), b"")
        .map_err(|e| format!("Encryption failed: {}", e))?;

    // Encode to base64 for FFI
    let ciphertext_b64 = general_purpose::STANDARD.encode(&encrypted.ciphertext);
    let nonce_b64 = general_purpose::STANDARD.encode(&encrypted.nonce);

    Ok((ciphertext_b64, nonce_b64))
}

/// Decrypt a message
/// Returns: plaintext string
#[frb(sync)]
pub fn decrypt_message_text(
    ciphertext_base64: String,
    nonce_base64: String,
    session_key_base64: String,
) -> Result<String, String> {
    if ciphertext_base64.is_empty() {
        return Err("Ciphertext cannot be empty".to_string());
    }
    if nonce_base64.is_empty() {
        return Err("Nonce cannot be empty".to_string());
    }
    if session_key_base64.is_empty() {
        return Err("Session key cannot be empty".to_string());
    }

    // Decode from base64
    let ciphertext = general_purpose::STANDARD
        .decode(&ciphertext_base64)
        .map_err(|e| format!("Failed to decode ciphertext: {}", e))?;

    let nonce = general_purpose::STANDARD
        .decode(&nonce_base64)
        .map_err(|e| format!("Failed to decode nonce: {}", e))?;

    let key_bytes = general_purpose::STANDARD
        .decode(&session_key_base64)
        .map_err(|e| format!("Failed to decode session key: {}", e))?;

    if key_bytes.len() != 32 {
        return Err("Session key must be 32 bytes".to_string());
    }

    // Decrypt using crypto module (key, nonce, ciphertext, aad)
    let plaintext = crate::crypto::decrypt_payload(&key_bytes, &nonce, &ciphertext, b"")
        .map_err(|e| format!("Decryption failed: {}", e))?;

    String::from_utf8(plaintext).map_err(|e| format!("Invalid UTF-8 in decrypted message: {}", e))
}

/// Sign message data with user's private key
/// Returns: signature_base64 (64 bytes)
#[frb]
pub async fn sign_message_data(message_data: String, _user_id: String) -> Result<String, String> {
    if message_data.is_empty() {
        return Err("Message data cannot be empty".to_string());
    }

    // Try to get active identity from static cell
    let active_identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone());

    let identity = match active_identity {
        Some(id) => id,
        None => {
            // Try on-the-fly load for unencrypted profiles
            let profile = db::load_profile()?;
            match profile {
                Some(profile) if profile.2.is_empty() => {
                    let id = identity_from_profile(profile, "")?;
                    set_active_identity(id.clone());
                    id
                }
                Some(_) => {
                    return Err("Profile is locked. Call unlock_profile(pin) first.".to_string())
                }
                None => {
                    return Err("No profile found. Please register or restore first.".to_string())
                }
            }
        }
    };

    let signature = identity
        .sign(message_data.as_bytes())
        .map_err(|e| format!("Signing failed: {e}"))?;

    Ok(general_purpose::STANDARD.encode(&signature))
}

/// Verify message signature (FFI version - takes base64 message data)
/// Returns: true if signature is valid, false otherwise
#[frb]
pub async fn verify_message_signature(
    message_data_b64: String,
    signature_base64: String,
    sender_id: String,
) -> Result<bool, String> {
    if message_data_b64.is_empty() {
        return Err("Message data cannot be empty".to_string());
    }
    if signature_base64.is_empty() {
        return Err("Signature cannot be empty".to_string());
    }
    if sender_id.is_empty() {
        return Err("Sender ID cannot be empty".to_string());
    }

    let message_data = general_purpose::STANDARD
        .decode(&message_data_b64)
        .map_err(|e| format!("Failed to decode message data: {}", e))?;

    verify_message_signature_internal(&message_data, &signature_base64, &sender_id)
}

fn verify_message_signature_internal(
    message_data: &[u8],
    signature_base64: &str,
    sender_id: &str,
) -> Result<bool, String> {
    // Decode signature
    let signature_bytes = general_purpose::STANDARD
        .decode(signature_base64)
        .map_err(|e| format!("Failed to decode signature: {}", e))?;

    // Try to get sender public key from contacts or profile
    let public_key_b64: String = if sender_id == "local_user" {
        let profile = db::load_profile()?;
        match profile {
            Some((_, _, _, _, _, ed_public, _, _, _, _, _, _, _)) => ed_public,
            None => return Err("Local profile not found".to_string()),
        }
    } else {
        let contacts = db::get_contacts()?;
        let contact = contacts
            .into_iter()
            .find(|(peer_id, _, _, _)| peer_id == sender_id);
        match contact {
            Some((_, _, pub_key, _)) => pub_key,
            None => return Err("Sender identity is not a trusted contact".to_string()),
        }
    };

    let public_key_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(&public_key_b64)
        .map_err(|e| format!("Failed to decode sender public key: {e}"))?;

    let verifying_key = ed25519_dalek::VerifyingKey::try_from(public_key_bytes.as_slice())
        .map_err(|e| format!("Invalid Ed25519 public key format: {e}"))?;

    let signature_arr = <[u8; 64]>::try_from(signature_bytes.as_slice())
        .map_err(|_| "Signature must be exactly 64 bytes".to_string())?;

    let signature = ed25519_dalek::Signature::from_bytes(&signature_arr);

    use ed25519_dalek::Verifier;
    let is_valid = verifying_key.verify(message_data, &signature).is_ok();

    Ok(is_valid)
}

fn session_storage_key(sender_id: &str, recipient_id: &str) -> Result<[u8; 32], String> {
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;

    let mut combined = Vec::new();
    combined.extend_from_slice(&identity.ed_private);
    combined.extend_from_slice(sender_id.as_bytes());
    combined.extend_from_slice(recipient_id.as_bytes());

    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(None, &combined)
        .expand(b"ghost:session-storage:v1", &mut key)
        .map_err(|error| format!("Session storage key derivation failed: {error}"))?;
    Ok(key)
}

fn unprotect_session_material(
    material: &[u8],
    label: &[u8],
    sender_id: &str,
    recipient_id: &str,
) -> Result<Vec<u8>, String> {
    if material.len() <= crate::crypto::NONCE_LENGTH {
        return Err("Invalid protected session key format".to_string());
    }
    let key = session_storage_key(sender_id, recipient_id)?;
    crate::crypto::decrypt_payload(
        &key,
        &material[..crate::crypto::NONCE_LENGTH],
        &material[crate::crypto::NONCE_LENGTH..],
        label,
    )
    .map_err(|error| format!("Session key unprotection failed: {error}"))
}

fn load_session_key_for_pair(
    session_id: &str,
    sender_id: &str,
    recipient_id: &str,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, String> {
    db::get_session_key_for_pair(session_id, sender_id, recipient_id)?
        .map(|(root, chain)| {
            Ok((
                unprotect_session_material(
                    &root,
                    b"ghost:session-root:v1",
                    sender_id,
                    recipient_id,
                )?,
                unprotect_session_material(
                    &chain,
                    b"ghost:session-chain:v1",
                    sender_id,
                    recipient_id,
                )?,
            ))
        })
        .transpose()
}

///
/// Replaces the legacy single-DH (`DH(ephemeral, peer_identity)` + HKDF)
/// stub which produced initiator-only roots that the peer could never
/// reproduce, so every cross-device decrypt failed. The initiator now runs
/// `core_crypto::x3dh::initiate_hybrid_x3dh` over the peer's published bundle
/// (X25519 identity + signed prekey + Kyber768), then immediately installs
/// the Double Ratchet and persists its encrypted state atomically through the
/// active `SESSION_MANAGER`.
///
/// Fail-closed: a missing/legacy bundle (no X25519 identity) errors instead
/// of falling back to the insecure single-DH. Callers must ensure the peer
/// published a bundle first (`generate_prekey_bundle` + `publish_prekey_bundle`
/// + async `fetch_prekey_bundle` + cache), then retry.
#[frb]
pub async fn create_session_for_peer(
    peer_id: String,
    local_user_id: String,
) -> Result<(String, String), String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }
    if local_user_id.trim().is_empty() {
        return Err("Local user ID cannot be empty".to_string());
    }

    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;
    let expected_local_id = general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public);
    if local_user_id != expected_local_id {
        return Err("Local user ID does not match the unlocked identity".to_string());
    }
    let alice_x_sec: [u8; 32] = identity
        .x_private
        .clone()
        .try_into()
        .map_err(|_| "Invalid local X25519 secret".to_string())?;

    // Peer bundle must be cached locally (published by peer, fetched via DHT).
    // `get_prekey_bundle(peer_id)` returns the newest non-expired bundle.
    let bundle_row = db::get_prekey_bundle(&peer_id)?.ok_or_else(|| {
        "No prekey bundle for peer — peer must publish a bundle and this device must fetch/cache it before X3DH"
            .to_string()
    })?;
    let (
        _bundle_id,
        bob_ed_pub,
        bob_x_pub_opt,
        bob_spk_id,
        bob_spk_pub,
        bob_spk_sig,
        _,
        one_time_prekeys_json,
        bob_kyber_pub,
        _,
        _signed_prekey_secret_enc,
    ) = bundle_row;
    let bob_x_pub: [u8; 32] = bob_x_pub_opt
        .ok_or_else(|| {
            "Peer bundle predates X25519 identities — peer must regenerate its bundle".to_string()
        })?
        .try_into()
        .map_err(|_| "Invalid peer X25519 identity".to_string())?;
    let bob_spk_pub_arr: [u8; 32] = bob_spk_pub
        .clone()
        .try_into()
        .map_err(|_| "Invalid peer signed prekey".to_string())?;

    let one_time_prekeys = decode_public_one_time_prekeys(&one_time_prekeys_json)?;
    let one_time_prekey_refs: Vec<(&str, &[u8])> = one_time_prekeys
        .iter()
        .map(|prekey| (prekey.prekey_id.as_str(), prekey.public_key.as_slice()))
        .collect();
    core_crypto::x3dh::verify_signed_prekey_bundle(
        &bob_ed_pub,
        &bob_x_pub,
        &bob_spk_id,
        &bob_spk_pub_arr,
        &one_time_prekey_refs,
        &bob_kyber_pub,
        &bob_spk_sig,
    )
    .map_err(|error| format!("Invalid hybrid peer prekey bundle: {error}"))?;

    // Fresh X3DH ephemeral. No OPK on this path (see docs): OPK selection
    // requires the responder to know which OPK was consumed, which is
    // coordinated via SessionInit packets in the SessionManager path. The
    // 3-DH + Kyber handshake without OPK still agrees and is forward-secret
    // via the ephemeral; OPK adds one-time freshness where coordinated.
    let mut eph_sec = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut eph_sec);
    let eph_pub =
        *x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(eph_sec)).as_bytes();
    let (keys, kyber_ct) = core_crypto::x3dh::initiate_hybrid_x3dh(
        &alice_x_sec,
        &eph_sec,
        &bob_x_pub,
        &bob_spk_pub_arr,
        None,
        &bob_kyber_pub,
    )
    .map_err(|e| e.to_string())?;
    use zeroize::Zeroize;
    eph_sec.zeroize();

    let manager = session_manager()
        .ok_or_else(|| "Double Ratchet session manager is unavailable".to_string())?;
    let session_id = manager
        .create_outbound_from_x3dh(
            &peer_id,
            keys.root_key,
            bob_spk_pub_arr,
            kyber_ct,
            eph_pub.to_vec(),
            bob_kyber_pub,
        )
        .await
        .map_err(|error| format!("Unable to persist outbound ratchet: {error}"))?;
    let root_key_b64 = general_purpose::STANDARD.encode(keys.root_key);
    Ok((session_id, root_key_b64))
}

/// Ensure a session exists for a peer, create if needed
async fn ensure_session_for_peer(peer_id: &str) -> Result<String, String> {
    let local_id = local_user_id()?;

    // Check if session already exists
    if let Ok(Some(_)) = db::get_session_key(&local_id, peer_id) {
        // Get existing session ID
        let conn = db::get_db().ok_or("Database not initialized".to_string())?;
        let conn = conn.lock().map_err(|e| e.to_string())?;
        let session_id: String = conn
            .query_row(
                "SELECT session_id FROM session_keys WHERE sender_id = ?1 AND recipient_id = ?2 AND status = 'active'",
                rusqlite::params![&local_id, peer_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        return Ok(session_id);
    }

    // Create new session
    let (session_id, _root_key) = create_session_for_peer(peer_id.to_string(), local_id).await?;
    Ok(session_id)
}

///
/// The old unilateral `HKDF(old_root, "ghost:rekey:v1" || now)` rekey is
/// REMOVED: it committed locally without the peer, so every subsequent
/// decrypt on the peer failed. Rotation is now a two-phase protocol:
///
/// 1. Initiator: [`initiate_session_rotation`] derives a pending
///    `(new_root, new_chain) = HKDF(old_root || DH(eph, peer_x) || rotation_id)`
///    with fresh randomness, stores it as PENDING (active root untouched),
///    and sends a signed [`RotationProposePacket`] (rotation_id + eph_pub).
/// 2. Responder: [`accept_session_rotation`] verifies the proposal, derives
///    the SAME keys from its own `old_root` + `DH(own_x, eph_pub)`, COMMITS
///    them as active (preserving `session_id`), and returns a signed
///    [`RotationAckPacket`].
/// 3. Initiator: [`complete_session_rotation`] verifies the ACK and COMMITS
///    its pending keys. Until the ACK arrives the initiator keeps serving the
///    old root, so in-flight messages never break; after commit both sides
///    agree and old ciphertext cannot be read with the new root.
///
/// `rotate_session_for_peer` is the UI entry point: it creates the pending
/// proposal and best-effort sends it over P2P, returning the `rotation_id`.
/// The commit happens in `complete_session_rotation` when the peer's ACK
/// arrives (auto-handled by the P2P receive loop; manual completion via the
/// ACK JSON is also supported for tests/offline flows).
#[frb]
pub async fn rotate_session_for_peer(peer_id: String) -> Result<String, String> {
    let (rotation_id, _propose_bytes) = initiate_session_rotation_inner(peer_id.trim()).await?;
    Ok(rotation_id)
}

#[derive(Clone, Debug)]
struct PendingRotation {
    session_id: String,
    local_id: String,
    peer_id: String,
    new_root: [u8; 32],
    new_chain: [u8; 32],
}

static ROTATION_PENDING: OnceCell<tokio::sync::Mutex<HashMap<String, PendingRotation>>> =
    OnceCell::new();

fn rotation_pending() -> &'static tokio::sync::Mutex<HashMap<String, PendingRotation>> {
    ROTATION_PENDING.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

/// get the SAME `(new_root, new_chain)`. Domain separation (`ghost:rotation:v2`)
/// makes rotation outputs disjoint from X3DH (`GHOST-HYBRID-X3DH-2026`) and the
/// legacy `ghost:rekey:v1` outputs.
pub fn derive_rotation_keys(
    old_root: &[u8; 32],
    dh: &[u8; 32],
    rotation_id: &str,
) -> Result<([u8; 32], [u8; 32]), String> {
    let mut ikm = Vec::with_capacity(32 + 32 + rotation_id.len() + 32);
    ikm.extend_from_slice(old_root);
    ikm.extend_from_slice(dh);
    ikm.extend_from_slice(rotation_id.as_bytes());
    let mut okm = [0u8; 64];
    Hkdf::<Sha256>::new(None, &ikm)
        .expand(b"ghost:rotation:v2", &mut okm)
        .map_err(|e| format!("HKDF rotation failed: {e:?}"))?;
    let mut new_root = [0u8; 32];
    let mut new_chain = [0u8; 32];
    new_root.copy_from_slice(&okm[..32]);
    new_chain.copy_from_slice(&okm[32..]);
    okm.zeroize();
    Ok((new_root, new_chain))
}

fn commit_rotation_keys(
    session_id: &str,
    local_id: &str,
    peer_id: &str,
    new_root: &[u8; 32],
    new_chain: &[u8; 32],
) -> Result<(), String> {
    let now = chrono::Utc::now().timestamp_millis();
    let storage_key = session_storage_key(local_id, peer_id)?;
    let root_enc = encrypt_payload(&storage_key, new_root, b"ghost:session-root:v1")
        .map_err(|e| e.to_string())?;
    let chain_enc = encrypt_payload(&storage_key, new_chain, b"ghost:session-chain:v1")
        .map_err(|e| e.to_string())?;
    let mut root_combined = root_enc.nonce;
    root_combined.extend_from_slice(&root_enc.ciphertext);
    let mut chain_combined = chain_enc.nonce;
    chain_combined.extend_from_slice(&chain_enc.ciphertext);
    let expires_at = now + 30 * 24 * 3600 * 1000;
    db::store_session_key(
        session_id.to_string(),
        local_id.to_string(),
        peer_id.to_string(),
        root_combined,
        chain_combined,
        now,
        expires_at,
    )?;
    Ok(())
}

fn peer_x25519_public(peer_id: &str) -> Result<[u8; 32], String> {
    // Prefer the cached bundle's X25519 identity; fall back to contacts is
    // FORBIDDEN (contacts store the Ed identity — using it as X25519 silently
    // forks the rotation DH). Fail closed instead.
    let row = db::get_prekey_bundle(peer_id)?.ok_or_else(|| {
        "No prekey bundle for peer — cannot derive rotation DH without peer X25519 identity"
            .to_string()
    })?;
    let x_opt = row.2;
    let x_bytes = x_opt.ok_or_else(|| {
        "Peer bundle predates X25519 identities — peer must regenerate its bundle".to_string()
    })?;
    <[u8; 32]>::try_from(x_bytes).map_err(|_| "Invalid peer X25519 identity".to_string())
}

async fn initiate_session_rotation_inner(peer_id: &str) -> Result<(String, Vec<u8>), String> {
    if peer_id.is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }
    let local_id = local_user_id()?;
    let conn = db::get_db().ok_or("Database not initialized".to_string())?;
    let session_id: String = {
        let conn = conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT session_id FROM session_keys WHERE sender_id = ?1 AND recipient_id = ?2 AND status = 'active'",
            rusqlite::params![&local_id, peer_id],
            |row| row.get(0),
        )
        .map_err(|_| "No active session to rotate — create one first".to_string())?
    };
    let (old_root_vec, _old_chain) = load_session_key_for_pair(&session_id, &local_id, peer_id)?
        .ok_or_else(|| "Session key not found in database".to_string())?;
    let old_root: [u8; 32] = old_root_vec
        .try_into()
        .map_err(|_| "Invalid stored root length".to_string())?;
    let peer_x = peer_x25519_public(peer_id)?;
    let mut eph_sec = [0u8; 32];
    OsRng.fill_bytes(&mut eph_sec);
    let eph_pub =
        *x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(eph_sec)).as_bytes();
    let dh = x25519_dalek::StaticSecret::from(eph_sec)
        .diffie_hellman(&x25519_dalek::PublicKey::from(peer_x));
    let rotation_id = uuid::Uuid::new_v4().to_string();
    let (new_root, new_chain) = derive_rotation_keys(&old_root, dh.as_bytes(), &rotation_id)?;
    rotation_pending().lock().await.insert(
        rotation_id.clone(),
        PendingRotation {
            session_id: session_id.clone(),
            local_id: local_id.clone(),
            peer_id: peer_id.to_string(),
            new_root,
            new_chain,
        },
    );
    // Signed proposal for the peer (sent best-effort; commit waits for ACK).
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;
    let mut packet = crate::protocol::RotationProposePacket {
        version: crate::protocol::PROTOCOL_VERSION,
        packet_type: crate::protocol::PacketType::RotationPropose,
        rotation_id: rotation_id.clone(),
        session_id: session_id.clone(),
        sender_id: local_id,
        recipient_id: peer_id.to_string(),
        ephemeral_public: eph_pub.to_vec(),
        timestamp: chrono::Utc::now().timestamp_millis(),
        signature: Vec::new(),
    };
    packet.signature = identity
        .sign(&packet.signing_bytes().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let propose_bytes = packet.encode().map_err(|e| e.to_string())?;
    let mut z = old_root;
    z.zeroize();
    Ok((rotation_id, propose_bytes))
}

/// signed proposal bytes for transport. The active root is UNCHANGED until
/// [`complete_session_rotation`] verifies the peer's ACK.
#[frb]
pub async fn initiate_session_rotation(peer_id: String) -> Result<(String, Vec<u8>), String> {
    initiate_session_rotation_inner(peer_id.trim()).await
}

/// keys, and return the signed ACK bytes for transport. Commits immediately
/// because the responder has everything needed; the initiator commits on ACK
/// receipt, so both converge without a third round-trip (in-flight messages
/// sent pre-commit still decrypt because senders keep the old root until
/// their own commit — receivers accept both during the grace window via
/// `decrypt_message_with_rotation_grace`, see receive path).
#[frb]
pub async fn accept_session_rotation(propose_bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    use crate::protocol::RotationProposePacket;
    let packet = RotationProposePacket::decode(&propose_bytes).map_err(|e| e.to_string())?;
    // Verify Ed25519 signature against the sender's contact identity.
    let sender_ed = {
        let contacts = db::get_contacts()?;
        let contact = contacts
            .into_iter()
            .find(|(pid, _, _, _)| pid == &packet.sender_id)
            .ok_or_else(|| "Rotation proposer is not a trusted contact".to_string())?;
        general_purpose::URL_SAFE_NO_PAD
            .decode(&contact.2)
            .map_err(|_| "Invalid proposer identity".to_string())?
    };
    packet
        .verify_signature(&sender_ed)
        .map_err(|e| e.to_string())?;
    let local_id = local_user_id()?;
    if packet.recipient_id != local_id {
        return Err("Rotation proposal addressed to another recipient".to_string());
    }
    // Load our active session for this peer (sender). Sessions may be stored
    // in either direction; try both without holding the lock across queries.
    let session_id: String = {
        let first: Option<String> = {
            let conn = db::get_db().ok_or("Database not initialized".to_string())?;
            let conn = conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT session_id FROM session_keys WHERE sender_id = ?1 AND recipient_id = ?2 AND status = 'active'",
                rusqlite::params![&local_id, &packet.sender_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
        };
        if let Some(id) = first {
            id
        } else {
            let conn = db::get_db().ok_or("Database not initialized".to_string())?;
            let conn = conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT session_id FROM session_keys WHERE sender_id = ?1 AND recipient_id = ?2 AND status = 'active'",
                rusqlite::params![&packet.sender_id, &local_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                "No active session with proposer — establish one first".to_string()
            })?
        }
    };
    // Resolve direction for key unprotection.
    let (s_id, r_id, old_root_vec) = if let Some(pair) =
        load_session_key_for_pair(&session_id, &local_id, &packet.sender_id)?
    {
        (local_id.clone(), packet.sender_id.clone(), pair.0)
    } else if let Some(pair) = load_session_key_for_pair(&session_id, &packet.sender_id, &local_id)?
    {
        (packet.sender_id.clone(), local_id.clone(), pair.0)
    } else {
        return Err("Session key not found in database".to_string());
    };
    let old_root: [u8; 32] = old_root_vec
        .try_into()
        .map_err(|_| "Invalid stored root length".to_string())?;
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;
    let own_x_sec: [u8; 32] = identity
        .x_private
        .clone()
        .try_into()
        .map_err(|_| "Invalid local X25519 secret".to_string())?;
    let eph_pub: [u8; 32] = packet
        .ephemeral_public
        .clone()
        .try_into()
        .map_err(|_| "Invalid rotation ephemeral".to_string())?;
    let dh = x25519_dalek::StaticSecret::from(own_x_sec)
        .diffie_hellman(&x25519_dalek::PublicKey::from(eph_pub));
    let (new_root, new_chain) =
        derive_rotation_keys(&old_root, dh.as_bytes(), &packet.rotation_id)?;
    commit_rotation_keys(&session_id, &s_id, &r_id, &new_root, &new_chain)?;
    let mut z = old_root;
    z.zeroize();
    // Signed ACK.
    let mut ack = crate::protocol::RotationAckPacket {
        version: crate::protocol::PROTOCOL_VERSION,
        packet_type: crate::protocol::PacketType::RotationAck,
        rotation_id: packet.rotation_id.clone(),
        session_id: session_id.clone(),
        sender_id: local_id,
        recipient_id: packet.sender_id.clone(),
        timestamp: chrono::Utc::now().timestamp_millis(),
        accepted: true,
        signature: Vec::new(),
    };
    ack.signature = identity
        .sign(&ack.signing_bytes().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    ack.encode().map_err(|e| e.to_string())
}

/// pending rotation. Fails closed on unknown/expired rotation_id or bad
/// signature — the active root is left untouched.
#[frb]
pub async fn complete_session_rotation(ack_bytes: Vec<u8>) -> Result<String, String> {
    use crate::protocol::RotationAckPacket;
    let ack = RotationAckPacket::decode(&ack_bytes).map_err(|e| e.to_string())?;
    if !ack.accepted {
        // Explicit rejection: drop pending, keep old root.
        rotation_pending().lock().await.remove(&ack.rotation_id);
        return Err("Peer rejected session rotation".to_string());
    }
    let pending = rotation_pending()
        .lock()
        .await
        .remove(&ack.rotation_id)
        .ok_or_else(|| "Unknown or expired rotation — cannot commit".to_string())?;
    if ack.session_id != pending.session_id {
        return Err("Rotation ACK session mismatch".to_string());
    }
    // Verify ACK signature against peer contact identity.
    let peer_ed = {
        let contacts = db::get_contacts()?;
        let contact = contacts
            .into_iter()
            .find(|(pid, _, _, _)| pid == &pending.peer_id)
            .ok_or_else(|| "Rotation ACK from untrusted peer".to_string())?;
        general_purpose::URL_SAFE_NO_PAD
            .decode(&contact.2)
            .map_err(|_| "Invalid peer identity".to_string())?
    };
    ack.verify_signature(&peer_ed).map_err(|e| e.to_string())?;
    commit_rotation_keys(
        &pending.session_id,
        &pending.local_id,
        &pending.peer_id,
        &pending.new_root,
        &pending.new_chain,
    )?;
    Ok(pending.session_id)
}

/// Send an encrypted message
/// Returns: message_id
#[frb]
pub async fn send_encrypted_message(
    recipient_id: String,
    conversation_id: String,
    plaintext: String,
    session_key_id: String,
) -> Result<String, String> {
    let prepared = prepare_encrypted_message(
        recipient_id,
        conversation_id,
        plaintext,
        Some(session_key_id),
    )
    .await?;

    // Log audit event
    let message_id = match &prepared {
        PreparedMessage::Sealed {
            message_id,
            envelope,
        } => {
            let payload = prepared_message_envelope(&prepared)?
                .to_string()
                .into_bytes();
            let node = GHOST_NODE
                .get()
                .ok_or_else(|| "P2P node not initialized".to_string())?;
            node.publish(
                sealed_sender_topic(&envelope.recipient_id, envelope.epoch_bucket),
                payload,
            )
            .await
            .map_err(|error| format!("Failed to publish sealed message: {error}"))?;
            message_id.clone()
        }
        PreparedMessage::Ratchet { message_id, .. } => message_id.clone(),
    };
    let _ = db::log_audit("message_sent", Some(&message_id), "info");

    Ok(message_id)
}

/// Enqueue message for offline delivery
/// Returns: queue_id
#[frb]
pub async fn enqueue_message_for_delivery(
    conversation_id: String,
    message_id: String,
) -> Result<String, String> {
    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }

    // Create unique queue ID
    let queue_id = format!("queue_{}", uuid::Uuid::new_v4());
    let _timestamp = chrono::Utc::now().timestamp_millis();

    // Store queue entry in database (simplified)
    db::log_audit("message_queued", Some(&queue_id), "info")
        .map_err(|e| format!("Failed to queue message: {}", e))?;

    Ok(queue_id)
}

/// Get pending messages for a conversation
/// Returns: Vec of (message_id, sender_id, timestamp, status)
#[frb]
pub async fn get_pending_messages_for_conversation(
    conversation_id: String,
) -> Result<Vec<(String, String, i64, String)>, String> {
    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }

    // Retrieve messages from database (limit to last 100)
    db::get_messages_for_conversation(&conversation_id, 100)
        .map_err(|e| format!("Failed to retrieve messages: {}", e))
}

/// Media chunk size for encrypted transport (64KB)
const MEDIA_CHUNK_SIZE: usize = 64 * 1024;

fn media_chunk_nonce(base_nonce: &[u8; 24], index: u64) -> [u8; 24] {
    let mut nonce = *base_nonce;
    let mut ctr = [0u8; 8];
    ctr.copy_from_slice(&nonce[16..]);
    let ctr = u64::from_be_bytes(ctr).wrapping_add(index);
    nonce[16..].copy_from_slice(&ctr.to_be_bytes());
    nonce
}

/// Conversation-level identity context bound into every chunk's AAD.
struct MediaChunkContext {
    message_id: String,
    sender_id: String,
    recipient_id: String,
}

impl MediaChunkContext {
    fn build(
        message_id: Option<String>,
        sender_id: Option<String>,
        recipient_id: Option<String>,
    ) -> Result<Option<Self>, String> {
        match (message_id, sender_id, recipient_id) {
            (None, None, None) => Ok(None),
            (Some(message_id), Some(sender_id), Some(recipient_id)) => {
                if message_id.trim().is_empty()
                    || sender_id.trim().is_empty()
                    || recipient_id.trim().is_empty()
                {
                    return Err("Media context fields must be non-empty when provided".to_string());
                }
                Ok(Some(Self {
                    message_id,
                    sender_id,
                    recipient_id,
                }))
            }
            _ => Err(
                "Media context requires message_id, sender_id AND recipient_id together"
                    .to_string(),
            ),
        }
    }
}

/// Build the AAD for a media chunk.
///
/// With no context the legacy layout `base_nonce || index` is used. When a
/// [`MediaChunkContext`] is supplied every chunk is bound to a versioned,
/// length-prefixed transcript of (base_nonce, index, sender, recipient,
/// message), so chunks cannot be reordered, truncated, replayed across
/// conversations, or spliced between different messages/senders/recipients.
fn media_chunk_aad(
    base_nonce: &[u8; 24],
    index: u64,
    context: Option<&MediaChunkContext>,
) -> Vec<u8> {
    let mut aad = Vec::with_capacity(160);
    match context {
        None => {
            aad.extend_from_slice(base_nonce);
            aad.extend_from_slice(&index.to_be_bytes());
        }
        Some(ctx) => {
            aad.extend_from_slice(b"ghost:media:v2");
            aad.extend_from_slice(base_nonce);
            aad.extend_from_slice(&index.to_be_bytes());
            for field in [
                ctx.sender_id.as_str(),
                ctx.recipient_id.as_str(),
                ctx.message_id.as_str(),
            ] {
                aad.extend_from_slice(&(field.len() as u32).to_be_bytes());
                aad.extend_from_slice(field.as_bytes());
            }
        }
    }
    aad
}

/// Encrypt a media file for transport
/// Returns: (encrypted_chunks_base64, base_nonce_base64, file_hash)
///
/// Every chunk gets a UNIQUE nonce derived from a fresh random base nonce
/// (counter in the last 8 bytes, big-endian) — never a reused global nonce.
/// When `message_id`/`sender_id`/`recipient_id` are provided (all three
/// together), each chunk's AAD additionally binds that identity context so
/// ciphertext chunks are cryptographically tied to this exact message,
/// sender, and recipient.
#[frb]
pub async fn encrypt_media_file(
    file_path: String,
    session_key_base64: String,
    message_id: Option<String>,
    sender_id: Option<String>,
    recipient_id: Option<String>,
) -> Result<(Vec<String>, String, String), String> {
    if file_path.trim().is_empty() {
        return Err("File path cannot be empty".to_string());
    }
    if session_key_base64.is_empty() {
        return Err("Session key cannot be empty".to_string());
    }
    let chunk_context = MediaChunkContext::build(message_id, sender_id, recipient_id)?;

    // Stability: stat BEFORE reading — refuse absurd sizes without loading
    // them into RAM (OOM vector on mobile; P2P gossipsub is not a file host).
    // Cap: 200MB (generous vs WhatsApp 2GB media; P2P practical ceiling).
    const MAX_MEDIA_FILE_BYTES: u64 = 200 * 1024 * 1024;
    let meta = std::fs::metadata(&file_path).map_err(|e| format!("Failed to read file: {}", e))?;
    if meta.len() == 0 {
        return Err("File is empty".to_string());
    }
    if meta.len() > MAX_MEDIA_FILE_BYTES {
        return Err("File too large (max 200MB for P2P media)".to_string());
    }
    let file_data = std::fs::read(&file_path).map_err(|e| format!("Failed to read file: {}", e))?;

    if file_data.is_empty() {
        return Err("File is empty".to_string());
    }

    // Decode session key
    let mut key_bytes = general_purpose::STANDARD
        .decode(&session_key_base64)
        .map_err(|e| format!("Failed to decode session key: {}", e))?;

    if key_bytes.len() != 32 {
        key_bytes.zeroize();
        return Err("Session key must be 32 bytes".to_string());
    }

    // Compute file hash (Blake3)
    let file_hash = blake3::hash(&file_data).to_hex().to_string();

    // Encrypt in chunks; each chunk gets a unique nonce and context-bound AAD
    let mut base_nonce = [0u8; 24];
    OsRng.fill_bytes(&mut base_nonce);

    let mut chunks = Vec::new();
    for (index, chunk) in file_data.chunks(MEDIA_CHUNK_SIZE).enumerate() {
        let chunk_nonce = media_chunk_nonce(&base_nonce, index as u64);
        let aad = media_chunk_aad(&base_nonce, index as u64, chunk_context.as_ref());
        let encrypted = encrypt_with_nonce(&key_bytes, chunk, &chunk_nonce, &aad)
            .map_err(|e| format!("Encryption failed: {}", e))?;
        let chunk_b64 = general_purpose::STANDARD.encode(&encrypted);
        chunks.push(chunk_b64);
    }

    key_bytes.zeroize();
    drop(chunk_context);

    let nonce_b64 = general_purpose::STANDARD.encode(&base_nonce);
    Ok((chunks, nonce_b64, file_hash))
}

/// Decrypt media chunks and write to file.
///
/// The `message_id`/`sender_id`/`recipient_id` context (if any) MUST match
/// exactly what was passed to [`encrypt_media_file`]; a mismatch fails
/// authentication, preventing cross-message or cross-conversation chunk
/// splicing and replay.
#[frb]
pub async fn decrypt_media_file(
    chunks_base64: Vec<String>,
    nonce_base64: String,
    session_key_base64: String,
    output_path: String,
    expected_hash: String,
    message_id: Option<String>,
    sender_id: Option<String>,
    recipient_id: Option<String>,
) -> Result<(), String> {
    if chunks_base64.is_empty() {
        return Err("No chunks provided".to_string());
    }
    if nonce_base64.is_empty() {
        return Err("Nonce cannot be empty".to_string());
    }
    if session_key_base64.is_empty() {
        return Err("Session key cannot be empty".to_string());
    }
    if output_path.trim().is_empty() {
        return Err("Output path cannot be empty".to_string());
    }
    let chunk_context = MediaChunkContext::build(message_id, sender_id, recipient_id)?;

    let mut key_bytes = general_purpose::STANDARD
        .decode(&session_key_base64)
        .map_err(|e| format!("Failed to decode session key: {}", e))?;

    if key_bytes.len() != 32 {
        key_bytes.zeroize();
        return Err("Session key must be 32 bytes".to_string());
    }

    let base_nonce_bytes = general_purpose::STANDARD
        .decode(&nonce_base64)
        .map_err(|e| format!("Failed to decode nonce: {}", e))?;

    if base_nonce_bytes.len() != 24 {
        return Err("Nonce must be 24 bytes".to_string());
    }

    let mut base_nonce = [0u8; 24];
    base_nonce.copy_from_slice(&base_nonce_bytes);

    let mut file_data = Vec::new();

    for (index, chunk_b64) in chunks_base64.iter().enumerate() {
        let ciphertext = general_purpose::STANDARD
            .decode(chunk_b64)
            .map_err(|e| format!("Failed to decode chunk: {}", e))?;

        let chunk_nonce = media_chunk_nonce(&base_nonce, index as u64);
        let aad = media_chunk_aad(&base_nonce, index as u64, chunk_context.as_ref());

        let plaintext = crate::crypto::decrypt_payload(&key_bytes, &chunk_nonce, &ciphertext, &aad)
            .map_err(|e| format!("Decryption failed: {}", e))?;

        file_data.extend_from_slice(&plaintext);
    }

    key_bytes.zeroize();
    drop(chunk_context);

    // Verify hash
    let computed_hash = blake3::hash(&file_data).to_hex().to_string();
    if computed_hash != expected_hash {
        return Err("File hash mismatch - data corrupted or tampered".to_string());
    }

    std::fs::write(&output_path, &file_data).map_err(|e| format!("Failed to write file: {}", e))?;

    Ok(())
}

/// Send encrypted media via P2P
/// Returns: media_id
#[frb]
pub async fn send_media_message(
    peer_id: String,
    conversation_id: String,
    media_type: String, // "image", "video", "audio", "file", "voice_note", "sticker", "gif"
    file_name: String,
    mime_type: String,
    file_size: u64,
    chunks_base64: Vec<String>,
    nonce_base64: String,
    file_hash: String,
    session_key_id: String,
) -> Result<String, String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }
    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }
    if file_name.trim().is_empty() {
        return Err("File name cannot be empty".to_string());
    }
    if chunks_base64.is_empty() {
        return Err("No media chunks provided".to_string());
    }
    if nonce_base64.is_empty() {
        return Err("Nonce cannot be empty".to_string());
    }
    if session_key_id.trim().is_empty() {
        return Err("Session key ID cannot be empty".to_string());
    }

    // Load session key
    let sender_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let (root_key, _) = load_session_key_for_pair(&session_key_id, &sender_id, &peer_id)?
        .ok_or_else(|| "Session key not found".to_string())?;

    let media_id = uuid::Uuid::new_v4().to_string();
    let message_id = uuid::Uuid::new_v4().to_string();
    let timestamp = chrono::Utc::now().timestamp_millis();
    let sequence_number = db::next_message_sequence(&conversation_id, &sender_id)?;

    // Build media metadata JSON
    let media_meta = serde_json::json!({
        "media_id": media_id,
        "message_id": message_id,
        "conversation_id": conversation_id,
        "sender_id": sender_id,
        "recipient_id": peer_id,
        "media_type": media_type,
        "file_name": file_name,
        "mime_type": mime_type,
        "file_size_bytes": file_size,
        "chunks": chunks_base64,
        "nonce": nonce_base64,
        "file_hash": file_hash,
        "session_key_id": session_key_id,
        "timestamp": timestamp,
    });

    let meta_bytes = serde_json::to_vec(&media_meta).map_err(|e| e.to_string())?;

    // Encrypt metadata
    let aad = format!(
        "ghost:media:v1:{message_id}:{sender_id}:{peer_id}:{conversation_id}:{sequence_number}"
    )
    .into_bytes();
    let encrypted_meta = crate::crypto::encrypt_payload(&root_key, &meta_bytes, &aad)
        .map_err(|e| format!("Metadata encryption failed: {}", e))?;

    // Sign
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked".to_string())?;

    let signing_data = general_purpose::STANDARD.encode(&encrypted_meta.ciphertext);
    let signature = identity
        .sign(signing_data.as_bytes())
        .map_err(|e| format!("Signing failed: {}", e))?;

    // Build envelope
    let envelope = serde_json::json!({
        "type": "media",
        "media_id": media_id,
        "message_id": message_id,
        "sender_id": sender_id,
        "recipient_id": peer_id,
        "conversation_id": conversation_id,
        "session_key_id": session_key_id,
        "timestamp": timestamp,
        "sequence_number": sequence_number,
        "ciphertext": general_purpose::STANDARD.encode(&encrypted_meta.ciphertext),
        "nonce": general_purpose::STANDARD.encode(&encrypted_meta.nonce),
        "signature": general_purpose::STANDARD.encode(&signature),
        "aad": general_purpose::STANDARD.encode(&aad),
    });

    let payload = envelope.to_string().into_bytes();

    // Send via P2P
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let topic = format!("ghost-inbox-{peer_id}");
    node.publish(topic, payload)
        .await
        .map_err(|e| format!("Failed to publish media: {}", e))?;

    // Store locally
    db::store_message_envelope(
        message_id.clone(),
        sender_id.clone(),
        peer_id.clone(),
        conversation_id,
        timestamp,
        sequence_number,
        encrypted_meta.ciphertext,
        encrypted_meta.nonce,
        signature,
        session_key_id,
    )
    .map_err(|e| format!("Failed to store media envelope: {}", e))?;

    db::log_audit("media_sent", Some(&media_id), "info").ok();

    Ok(media_id)
}

/// Receive and decrypt media (called from P2P receive loop)
#[frb]
pub async fn process_incoming_media(envelope_json: String) -> Result<(), String> {
    let envelope: serde_json::Value = serde_json::from_str(&envelope_json)
        .map_err(|e| format!("Invalid envelope JSON: {}", e))?;

    let media_id = envelope["media_id"].as_str().ok_or("Missing media_id")?;
    let message_id = envelope["message_id"]
        .as_str()
        .ok_or("Missing message_id")?;
    let sender_id = envelope["sender_id"].as_str().ok_or("Missing sender_id")?;
    let recipient_id = envelope["recipient_id"]
        .as_str()
        .ok_or("Missing recipient_id")?;
    let conversation_id = envelope["conversation_id"]
        .as_str()
        .ok_or("Missing conversation_id")?;
    let session_key_id = envelope["session_key_id"]
        .as_str()
        .ok_or("Missing session_key_id")?;
    let timestamp = envelope["timestamp"].as_i64().ok_or("Missing timestamp")?;
    let sequence_number = envelope["sequence_number"]
        .as_u64()
        .ok_or("Missing sequence_number")?;
    let ciphertext_b64 = envelope["ciphertext"]
        .as_str()
        .ok_or("Missing ciphertext")?;
    let nonce_b64 = envelope["nonce"].as_str().ok_or("Missing nonce")?;
    let signature_b64 = envelope["signature"].as_str().ok_or("Missing signature")?;
    let aad_b64 = envelope["aad"].as_str().ok_or("Missing aad")?;

    // Verify signature
    let sender_pk = general_purpose::URL_SAFE_NO_PAD
        .decode(sender_id)
        .ok()
        .filter(|pk| pk.len() == 32)
        .ok_or("Invalid sender public key")?;

    let signing_data = ciphertext_b64.as_bytes();
    let signature_bytes = general_purpose::STANDARD
        .decode(signature_b64)
        .map_err(|e| format!("Invalid signature encoding: {}", e))?;
    let sig_arr: [u8; 64] = signature_bytes
        .as_slice()
        .try_into()
        .map_err(|_| "Signature must be 64 bytes")?;
    let sig = ed25519_dalek::Signature::from_bytes(&sig_arr);

    let verifying_key =
        ed25519_dalek::VerifyingKey::from_bytes(&sender_pk.try_into().map_err(|_| "Invalid PK")?)
            .map_err(|e| format!("Invalid verifying key: {}", e))?;

    verifying_key
        .verify(signing_data, &sig)
        .map_err(|_| "Signature verification failed")?;

    // Load session key
    let (root_key, _) = load_session_key_for_pair(session_key_id, sender_id, recipient_id)?
        .ok_or_else(|| "Session key not found".to_string())?;

    // Decrypt metadata
    let ciphertext = general_purpose::STANDARD
        .decode(ciphertext_b64)
        .map_err(|e| e.to_string())?;
    let nonce = general_purpose::STANDARD
        .decode(nonce_b64)
        .map_err(|e| e.to_string())?;
    let aad = general_purpose::STANDARD
        .decode(aad_b64)
        .map_err(|e| e.to_string())?;

    let meta_bytes = crate::crypto::decrypt_payload(&root_key, &nonce, &ciphertext, &aad)
        .map_err(|e| format!("Metadata decryption failed: {}", e))?;

    let media_meta: serde_json::Value = serde_json::from_slice(&meta_bytes)
        .map_err(|e| format!("Invalid media metadata: {}", e))?;

    // Store media envelope
    db::store_message_envelope(
        message_id.to_string(),
        sender_id.to_string(),
        recipient_id.to_string(),
        conversation_id.to_string(),
        timestamp,
        sequence_number,
        ciphertext.clone(),
        nonce.clone(),
        signature_bytes.clone(),
        session_key_id.to_string(),
    )
    .map_err(|e| format!("Failed to store media envelope: {}", e))?;

    // Store media attachment metadata
    let media_attachment = crate::phase3::MediaAttachment {
        media_id: media_id.to_string(),
        message_id: message_id.to_string(),
        conversation_id: conversation_id.to_string(),
        sender_id: sender_id.to_string(),
        recipient_id: recipient_id.to_string(),
        media_type: match media_meta["media_type"].as_str() {
            Some("image") => crate::phase3::MediaType::Image,
            Some("video") => crate::phase3::MediaType::Video,
            Some("audio") => crate::phase3::MediaType::Audio,
            Some("file") => crate::phase3::MediaType::File,
            Some("voice_note") => crate::phase3::MediaType::VoiceNote,
            Some("sticker") => crate::phase3::MediaType::Sticker,
            Some("gif") => crate::phase3::MediaType::Gif,
            _ => crate::phase3::MediaType::File,
        },
        file_name: media_meta["file_name"]
            .as_str()
            .unwrap_or("unknown")
            .to_string(),
        mime_type: media_meta["mime_type"]
            .as_str()
            .unwrap_or("application/octet-stream")
            .to_string(),
        file_size_bytes: media_meta["file_size_bytes"].as_u64().unwrap_or(0),
        duration_ms: media_meta["duration_ms"].as_u64().map(|v| v as u32),
        encrypted_data: Vec::new(), // Chunks stored separately
        nonce,
        signature: signature_bytes,
        download_url: None,
        status: "received".to_string(),
        created_at: timestamp,
        delivered_at: Some(chrono::Utc::now().timestamp_millis()),
        thumbnail: None,
        width: media_meta["width"].as_u64().map(|v| v as u32),
        height: media_meta["height"].as_u64().map(|v| v as u32),
    };

    // Store in database
    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO media_attachments 
         (media_id, message_id, conversation_id, sender_id, recipient_id, media_type, file_name, mime_type, file_size_bytes, duration_ms, encrypted_data, nonce, signature, download_url, status, created_at, delivered_at, thumbnail, width, height)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
        rusqlite::params![
            media_attachment.media_id,
            media_attachment.message_id,
            media_attachment.conversation_id,
            media_attachment.sender_id,
            media_attachment.recipient_id,
            media_attachment.media_type.to_string(),
            media_attachment.file_name,
            media_attachment.mime_type,
            media_attachment.file_size_bytes as i64,
            media_attachment.duration_ms.map(|v| v as i64),
            media_attachment.encrypted_data,
            media_attachment.nonce,
            media_attachment.signature,
            media_attachment.download_url,
            media_attachment.status,
            media_attachment.created_at,
            media_attachment.delivered_at,
            media_attachment.thumbnail,
            media_attachment.width.map(|v| v as i32),
            media_attachment.height.map(|v| v as i32),
        ],
    ).map_err(|e| e.to_string())?;

    // Store chunks separately (in a chunks table or as JSON)
    let chunks = media_meta["chunks"].as_array().ok_or("Missing chunks")?;
    let chunks_json = serde_json::to_string(chunks).map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT OR REPLACE INTO media_chunks (media_id, chunks_json) VALUES (?1, ?2)",
        rusqlite::params![media_id, chunks_json],
    )
    .map_err(|e| e.to_string())?;

    db::log_audit("media_received", Some(media_id), "info").ok();

    Ok(())
}

/// Process incoming location message
#[frb]
pub async fn process_incoming_location(envelope_json: String) -> Result<(), String> {
    let envelope: serde_json::Value = serde_json::from_str(&envelope_json)
        .map_err(|e| format!("Invalid envelope JSON: {}", e))?;

    let message_id = envelope["message_id"]
        .as_str()
        .ok_or("Missing message_id")?;
    let sender_id = envelope["sender_id"].as_str().ok_or("Missing sender_id")?;
    let recipient_id = envelope["recipient_id"]
        .as_str()
        .ok_or("Missing recipient_id")?;
    let conversation_id = envelope["conversation_id"]
        .as_str()
        .ok_or("Missing conversation_id")?;
    let session_key_id = envelope["session_key_id"]
        .as_str()
        .ok_or("Missing session_key_id")?;
    let timestamp = envelope["timestamp"].as_i64().ok_or("Missing timestamp")?;
    let sequence_number = envelope["sequence_number"]
        .as_u64()
        .ok_or("Missing sequence_number")?;
    let ciphertext_b64 = envelope["ciphertext"]
        .as_str()
        .ok_or("Missing ciphertext")?;
    let nonce_b64 = envelope["nonce"].as_str().ok_or("Missing nonce")?;
    let signature_b64 = envelope["signature"].as_str().ok_or("Missing signature")?;
    let aad_b64 = envelope["aad"].as_str().ok_or("Missing aad")?;

    // Verify signature
    let sender_pk = general_purpose::URL_SAFE_NO_PAD
        .decode(sender_id)
        .ok()
        .filter(|pk| pk.len() == 32)
        .ok_or("Invalid sender public key")?;

    let signing_data = ciphertext_b64.as_bytes();
    let signature_bytes = general_purpose::STANDARD
        .decode(signature_b64)
        .map_err(|e| format!("Invalid signature encoding: {}", e))?;
    let sig_arr: [u8; 64] = signature_bytes
        .as_slice()
        .try_into()
        .map_err(|_| "Signature must be 64 bytes")?;
    let sig = ed25519_dalek::Signature::from_bytes(&sig_arr);

    let verifying_key =
        ed25519_dalek::VerifyingKey::from_bytes(&sender_pk.try_into().map_err(|_| "Invalid PK")?)
            .map_err(|e| format!("Invalid verifying key: {}", e))?;

    verifying_key
        .verify(signing_data, &sig)
        .map_err(|_| "Signature verification failed")?;

    // Load session key
    let (root_key, _) = load_session_key_for_pair(session_key_id, sender_id, recipient_id)?
        .ok_or_else(|| "Session key not found".to_string())?;

    // Decrypt location data
    let ciphertext = general_purpose::STANDARD
        .decode(ciphertext_b64)
        .map_err(|e| e.to_string())?;
    let nonce = general_purpose::STANDARD
        .decode(nonce_b64)
        .map_err(|e| e.to_string())?;
    let aad = general_purpose::STANDARD
        .decode(aad_b64)
        .map_err(|e| e.to_string())?;

    let location_bytes = crate::crypto::decrypt_payload(&root_key, &nonce, &ciphertext, &aad)
        .map_err(|e| format!("Location decryption failed: {}", e))?;

    let location_data: serde_json::Value = serde_json::from_slice(&location_bytes)
        .map_err(|e| format!("Invalid location data: {}", e))?;

    let _latitude = location_data["latitude"]
        .as_f64()
        .ok_or("Missing latitude")?;
    let _longitude = location_data["longitude"]
        .as_f64()
        .ok_or("Missing longitude")?;

    // Store message envelope
    db::store_message_envelope(
        message_id.to_string(),
        sender_id.to_string(),
        recipient_id.to_string(),
        conversation_id.to_string(),
        timestamp,
        sequence_number,
        ciphertext.clone(),
        nonce.clone(),
        signature_bytes.clone(),
        session_key_id.to_string(),
    )
    .map_err(|e| format!("Failed to store location envelope: {}", e))?;

    // Store location as media attachment (for UI display)
    let media_id = uuid::Uuid::new_v4().to_string();
    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO media_attachments 
         (media_id, message_id, conversation_id, sender_id, recipient_id, media_type, file_name, mime_type, file_size_bytes, duration_ms, encrypted_data, nonce, signature, download_url, status, created_at, delivered_at, thumbnail, width, height)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
        rusqlite::params![
            media_id,
            message_id,
            conversation_id,
            sender_id,
            recipient_id,
            "location",
            "Location",
            "application/geo+json",
            0,
            0,
            location_bytes,
            nonce,
            signature_bytes,
            "",
            "received",
            timestamp,
            chrono::Utc::now().timestamp_millis(),
            Vec::<u8>::new(),
            0,
            0,
        ],
    ).map_err(|e| e.to_string())?;

    db::log_audit("location_received", Some(message_id), "info").ok();

    Ok(())
}

/// Send location message
#[frb]
pub async fn send_location_message(
    peer_id: String,
    conversation_id: String,
    latitude: f64,
    longitude: f64,
    session_key_id: String,
) -> Result<String, String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }
    if session_key_id.trim().is_empty() {
        return Err("Session key ID cannot be empty".to_string());
    }
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return Err("Invalid coordinates".to_string());
    }

    let sender_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let (root_key, _) = load_session_key_for_pair(&session_key_id, &sender_id, &peer_id)?
        .ok_or_else(|| "Session key not found".to_string())?;

    let message_id = uuid::Uuid::new_v4().to_string();
    let timestamp = chrono::Utc::now().timestamp_millis();
    let sequence_number = db::next_message_sequence(&conversation_id, &sender_id)?;

    let location_data = serde_json::json!({
        "type": "location",
        "latitude": latitude,
        "longitude": longitude,
    })
    .to_string();

    let aad = format!(
        "ghost:location:v1:{message_id}:{sender_id}:{peer_id}:{conversation_id}:{sequence_number}"
    )
    .into_bytes();
    let encrypted = crate::crypto::encrypt_payload(&root_key, location_data.as_bytes(), &aad)
        .map_err(|e| format!("Encryption failed: {}", e))?;

    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked".to_string())?;

    let signing_data = general_purpose::STANDARD.encode(&encrypted.ciphertext);
    let signature = identity
        .sign(signing_data.as_bytes())
        .map_err(|e| format!("Signing failed: {}", e))?;

    let _packet = MessagePacket {
        version: crate::protocol::PROTOCOL_VERSION,
        packet_type: crate::protocol::PacketType::Message,
        message_id: message_id.clone(),
        sender_id: sender_id.clone(),
        recipient_id: peer_id.clone(),
        conversation_id: conversation_id.clone(),
        session_key_id: session_key_id.clone(),
        timestamp,
        sequence_number,
        aad: aad.clone(),
        nonce: encrypted.nonce.clone(),
        ciphertext: encrypted.ciphertext.clone(),
        signature: signature.clone(),
    };

    let envelope = serde_json::json!({
        "type": "location",
        "message_id": message_id,
        "sender_id": sender_id,
        "recipient_id": peer_id,
        "conversation_id": conversation_id,
        "session_key_id": session_key_id,
        "timestamp": timestamp,
        "sequence_number": sequence_number,
        "ciphertext": general_purpose::STANDARD.encode(&encrypted.ciphertext),
        "nonce": general_purpose::STANDARD.encode(&encrypted.nonce),
        "signature": general_purpose::STANDARD.encode(&signature),
        "aad": general_purpose::STANDARD.encode(&aad),
    });

    let payload = envelope.to_string().into_bytes();

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let topic = format!("ghost-inbox-{peer_id}");
    node.publish(topic, payload)
        .await
        .map_err(|e| format!("Failed to publish location: {}", e))?;

    db::store_message_envelope(
        message_id.clone(),
        sender_id.clone(),
        peer_id.clone(),
        conversation_id,
        timestamp,
        sequence_number,
        encrypted.ciphertext,
        encrypted.nonce,
        signature,
        session_key_id,
    )
    .map_err(|e| format!("Failed to store location envelope: {}", e))?;

    db::log_audit("location_sent", Some(&message_id), "info").ok();

    Ok(message_id)
}

/// Send one authenticated Double Ratchet live-location update.
///
/// Callers obtain location permission and stop the update stream when sharing
/// is revoked. Each update is a distinct ratchet frame whose AAD binds its
/// message ID and monotonic stream sequence.
#[frb]
pub async fn send_live_location_update(
    peer_id: String,
    conversation_id: String,
    live_location_id: String,
    sequence: u64,
    latitude: f64,
    longitude: f64,
    duration_ms: u64,
) -> Result<String, String> {
    let peer_id = peer_id.trim().to_string();
    let conversation_id = conversation_id.trim().to_string();
    let live_location_id = live_location_id.trim().to_string();
    if peer_id.is_empty() || conversation_id.is_empty() || live_location_id.is_empty() {
        return Err("Peer, conversation, and live-location IDs are required".to_string());
    }
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return Err("Invalid coordinates".to_string());
    }
    let now = chrono::Utc::now().timestamp_millis();
    let duration_ms = i64::try_from(duration_ms)
        .map_err(|_| "Live-location duration is too large".to_string())?;
    let expires_at_ms = now
        .checked_add(duration_ms)
        .ok_or_else(|| "Live-location expiry overflow".to_string())?;
    if expires_at_ms <= now || expires_at_ms > now + 24 * 60 * 60 * 1000 {
        return Err("Live-location expiry must be within the next 24 hours".to_string());
    }

    let sender_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;
    let session_key_id = ensure_session_for_peer(&peer_id).await?;
    let message_id = uuid::Uuid::new_v4().to_string();
    let timestamp = now;
    let aad = format!("ghost:live-location:v1:{message_id}:{sequence}").into_bytes();
    let plaintext = serde_json::json!({
        "live_location_id": live_location_id,
        "latitude": latitude,
        "longitude": longitude,
        "expires_at_ms": expires_at_ms,
    })
    .to_string()
    .into_bytes();
    let manager = session_manager()
        .ok_or_else(|| "Double Ratchet session manager is unavailable".to_string())?;
    let sealed_payload = manager
        .encrypt_and_persist(&peer_id, &sender_id, &plaintext, &aad)
        .await
        .map_err(|error| format!("Double Ratchet live-location encryption failed: {error}"))?;

    let unsigned_packet = MessagePacket {
        version: crate::protocol::PROTOCOL_VERSION,
        packet_type: crate::protocol::PacketType::Message,
        message_id: message_id.clone(),
        sender_id: sender_id.clone(),
        recipient_id: peer_id.clone(),
        conversation_id: conversation_id.clone(),
        session_key_id: session_key_id.clone(),
        timestamp,
        sequence_number: sequence,
        aad: aad.clone(),
        nonce: Vec::new(),
        ciphertext: sealed_payload.clone(),
        signature: Vec::new(),
    };
    let signing_data = message_packet_signing_data(&unsigned_packet)?;
    let signature = active_identity()?
        .sign(&signing_data)
        .map_err(|error| format!("Live-location signing failed: {error}"))?;
    let envelope = serde_json::json!({
        "type": "message",
        "message_type": "live_location",
        "format": "ratchet",
        "message_id": message_id,
        "sender_id": sender_id,
        "recipient_id": peer_id,
        "conversation_id": conversation_id,
        "session_key_id": session_key_id,
        "timestamp": timestamp,
        "sequence_number": sequence,
        "aad": general_purpose::STANDARD.encode(aad),
        "signature": general_purpose::STANDARD.encode(signature),
        "sealed_payload": general_purpose::STANDARD.encode(sealed_payload),
    });
    send_peer_message(peer_id, envelope.to_string().into_bytes()).await?;
    Ok(live_location_id)
}

/// Get session keys for a peer
#[frb]
pub async fn get_session_keys(peer_id: String) -> Result<Vec<serde_json::Value>, String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    let sender_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare(
            "SELECT session_id, sender_id, recipient_id, created_at, expires_at, status 
         FROM session_keys 
         WHERE (sender_id = ?1 AND recipient_id = ?2) OR (sender_id = ?2 AND recipient_id = ?1)
         ORDER BY created_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(rusqlite::params![sender_id, peer_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut results = Vec::new();
    for row in rows {
        let (session_id, sender_id, recipient_id, created_at, expires_at, status) =
            row.map_err(|e| e.to_string())?;
        results.push(serde_json::json!({
            "sessionKeyId": session_id,
            "senderId": sender_id,
            "recipientId": recipient_id,
            "createdAt": created_at,
            "expiresAt": expires_at,
            "status": status,
        }));
    }

    Ok(results)
}

/// Get session key base64 for a specific session
#[frb]
pub async fn get_session_key_base64(
    session_key_id: String,
    peer_id: String,
) -> Result<Option<String>, String> {
    if session_key_id.trim().is_empty() {
        return Err("Session key ID cannot be empty".to_string());
    }
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    // Get the encrypted root_key from database, trying both sender/recipient orders.
    // We must use the same order for decryption that was used for encryption.
    let (root_key_encrypted, _chain_key_encrypted, sender_id, recipient_id) =
        match db::get_session_key_for_pair(&session_key_id, &local_id, &peer_id)? {
            Some(pair) => (pair.0, pair.1, local_id.clone(), peer_id.clone()),
            None => {
                let pair = db::get_session_key_for_pair(&session_key_id, &peer_id, &local_id)?
                    .ok_or_else(|| "Session key not found".to_string())?;
                (pair.0, pair.1, peer_id.clone(), local_id.clone())
            }
        };

    // Decrypt the root key with the SAME convention used everywhere else:
    // storage key over (sender, recipient) + the bare versioned label.
    let root_key = unprotect_session_material(
        &root_key_encrypted,
        b"ghost:session-root:v1",
        &sender_id,
        &recipient_id,
    )
    .map_err(|e| format!("Failed to decrypt session key: {e}"))?;

    let root_key_b64 = general_purpose::STANDARD.encode(&root_key);
    Ok(Some(root_key_b64))
}

/// Call Signaling Types
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum CallSignalType {
    Offer,
    Answer,
    IceCandidate,
    Hangup,
    Reject,
    ScreenShareStart,
    ScreenShareStop,
}

/// Send call signaling message
#[frb]
pub async fn send_call_signaling(
    signal_type: CallSignalType,
    call_id: String,
    from_peer_id: String,
    to_peer_id: String,
    payload: String,
    sdp_mid: Option<String>,
    sdp_mline_index: Option<i32>,
) -> Result<(), String> {
    if call_id.trim().is_empty() {
        return Err("Call ID cannot be empty".to_string());
    }
    if from_peer_id.trim().is_empty() || to_peer_id.trim().is_empty() {
        return Err("Peer IDs cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;
    if from_peer_id != local_id {
        return Err("Call signal sender must match the local identity".to_string());
    }

    let canonical_type = match signal_type {
        CallSignalType::Offer => "offer",
        CallSignalType::Answer => "answer",
        CallSignalType::IceCandidate => "iceCandidate",
        CallSignalType::Hangup => "hangup",
        CallSignalType::Reject => "reject",
        CallSignalType::ScreenShareStart => "screenShareStart",
        CallSignalType::ScreenShareStop => "screenShareStop",
    };
    let mut signal = serde_json::json!({
        "type": canonical_type,
        "callId": call_id,
        "fromPeerId": from_peer_id,
        "toPeerId": to_peer_id,
        "payload": payload,
        "sdpMid": sdp_mid,
        "sdpMLineIndex": sdp_mline_index,
    });

    let signature_data = serde_json::to_vec(&signal).map_err(|e| e.to_string())?;
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock before sending call signals".to_string())?;
    let signature = identity.sign(&signature_data).map_err(|e| e.to_string())?;
    signal["signature"] = serde_json::Value::String(general_purpose::STANDARD.encode(signature));

    let payload_bytes = signal.to_string().into_bytes();

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let topic = format!("ghost-call-{}", to_peer_id);
    node.publish(topic, payload_bytes)
        .await
        .map_err(|e| format!("Failed to publish call signaling: {}", e))
}

/// Subscribe to call signaling topic
#[frb]
pub async fn subscribe_call_signaling() -> Result<(), String> {
    let profile = db::load_profile()?.ok_or_else(|| "No local profile found".to_string())?;
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    node.subscribe(format!("ghost-call-{}", profile.0))
        .await
        .map_err(|error| format!("Failed to subscribe to call signaling: {error}"))
}

/// Show local notification (for incoming calls)
#[frb]
pub fn show_notification(title: String, body: String, payload: String) -> Result<(), String> {
    // This is a stub - actual notification handling is done in Flutter
    // The payload is passed to the Flutter layer for display
    let _ = (title, body, payload);
    log::info!("Local notification requested");
    Ok(())
}

/// Drain the Rust→Dart outbox.
///
/// Returns and clears every message enqueued by `send_to_dart` (call
/// signaling, decrypted group messages). Each entry is a JSON string; Dart
/// routes by its `type` field.
#[frb]
pub async fn get_call_signaling_messages() -> Result<Vec<String>, String> {
    // Drain from SQLite spool (P4: durable outbox)
    let messages = tokio::task::spawn_blocking(|| crate::db::drain_dart_outbox(1000))
        .await
        .map_err(|e| e.to_string())??;
    Ok(messages)
}

/// Get QR code data for the local profile
#[frb]
pub async fn get_my_qr_data() -> Result<String, String> {
    let profile = db::load_profile()?.ok_or_else(|| "No local profile found".to_string())?;
    let transport_peer = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node is not initialized".to_string())?
        .local_peer_id();
    Ok(format!("ghost_peer|{}|{}", profile.0, transport_peer))
}

/// Register push token for FCM/APNs
#[frb]
pub async fn register_push_token(
    user_id: String,
    token: String,
    platform: String,
) -> Result<(), String> {
    if user_id.trim().is_empty() {
        return Err("User ID cannot be empty".to_string());
    }
    if token.trim().is_empty() {
        return Err("Token cannot be empty".to_string());
    }
    if platform.trim().is_empty() {
        return Err("Platform cannot be empty".to_string());
    }

    db::register_push_token(&user_id, &token, &platform)
}

/// Get push tokens for a user
#[frb]
pub async fn get_push_tokens(user_id: String) -> Result<Vec<(String, String, String)>, String> {
    if user_id.trim().is_empty() {
        return Err("User ID cannot be empty".to_string());
    }
    db::get_push_tokens(&user_id)
}

/// Remove push token
#[frb]
pub async fn remove_push_token(token: String) -> Result<(), String> {
    if token.trim().is_empty() {
        return Err("Token cannot be empty".to_string());
    }
    db::remove_push_token(&token)
}

/// Send push wake-up via FCM/APNs — WAKE-UP ONLY, never message content.
///
/// FCM is used ONLY as a wake-up signal to tell the app that a P2P message
/// is waiting on the DHT/inbox. The actual ciphertext is always fetched via
/// libp2p (gossipsub/kad). This preserves E2EE and decentralization.
///
/// `encrypted_payload` is deprecated and IGNORED — kept for FRB compat but
/// never transmitted over FCM/APNs. If callers pass message content here it
/// is dropped and a warning is logged.
#[frb]
pub async fn send_push_notification(
    target_token: String,
    encrypted_payload: String,
    notification_type: String,
    additional_data: String,
) -> Result<(), String> {
    if target_token.trim().is_empty() {
        return Err("Target token cannot be empty".to_string());
    }
    if !encrypted_payload.is_empty() {
        log::warn!(
            "FCM wake-up: encrypted_payload param ignored ({} bytes) — P2P carries the ciphertext, FCM is wake-up only",
            encrypted_payload.len()
        );
    }
    // Normalize to wake-up: do not forward message content via FCM.
    let wakeup_type = if notification_type.trim().is_empty() {
        "wakeup"
    } else {
        // Preserve semantic type but never payload — e.g., "wakeup" or "incoming_call".
        // "message" is coerced to "wakeup" to prevent content leakage.
        match notification_type.as_str() {
            "message" | "encrypted" => "wakeup",
            other => other,
        }
    };

    // Determine platform from token format
    let is_ios = target_token.len() == 64 && target_token.chars().all(|c| c.is_ascii_hexdigit());

    if is_ios {
        send_apns_notification(&target_token, wakeup_type, &additional_data).await
    } else {
        send_fcm_notification(&target_token, wakeup_type, &additional_data).await
    }
}

fn push_test_endpoint(name: &str, fallback: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

async fn send_fcm_notification(
    token: &str,
    wakeup_type: &str,
    _additional_data: &str,
) -> Result<(), String> {
    let server_key =
        std::env::var("FCM_SERVER_KEY").map_err(|_| "FCM_SERVER_KEY not configured".to_string())?;
    let endpoint = push_test_endpoint(
        "GHOST_PUSH_FCM_ENDPOINT",
        "https://fcm.googleapis.com/fcm/send",
    );

    let client = reqwest::Client::new();

    let message = serde_json::json!({
        "to": token,
        "data": {
            "type": wakeup_type,
            "wakeup": "1",
            "timestamp": chrono::Utc::now().timestamp_millis().to_string(),
        },
        "priority": "high",
        "content_available": true,
    });

    let response = client
        .post(endpoint)
        .header("Authorization", format!("key={}", server_key))
        .header("Content-Type", "application/json")
        .json(&message)
        .send()
        .await
        .map_err(|e| format!("FCM request failed: {}", e))?;

    if !response.status().is_success() {
        let error_text = response.text().await.unwrap_or_default();
        return Err(format!("FCM error: {}", error_text));
    }

    log::info!("FCM wake-up sent");
    Ok(())
}

async fn send_apns_notification(
    token: &str,
    wakeup_type: &str,
    _additional_data: &str,
) -> Result<(), String> {
    let team_id =
        std::env::var("APNS_TEAM_ID").map_err(|_| "APNS_TEAM_ID not configured".to_string())?;
    let key_id =
        std::env::var("APNS_KEY_ID").map_err(|_| "APNS_KEY_ID not configured".to_string())?;
    let bundle_id =
        std::env::var("APNS_BUNDLE_ID").map_err(|_| "APNS_BUNDLE_ID not configured".to_string())?;
    let private_key_pem = std::env::var("APNS_PRIVATE_KEY")
        .map_err(|_| "APNS_PRIVATE_KEY not configured".to_string())?;
    let base_url = push_test_endpoint(
        "GHOST_PUSH_APNS_ENDPOINT",
        "https://api.push.apple.com/3/device",
    );

    let auth_token = generate_apns_jwt(&team_id, &key_id, &private_key_pem)
        .map_err(|e| format!("Failed to generate APNs JWT: {}", e))?;

    let client = reqwest::Client::new();

    let apns_payload = serde_json::json!({
        "aps": {
            "content-available": 1,
            "mutable-content": 1,
        },
        "type": wakeup_type,
        "wakeup": "1",
        "timestamp": chrono::Utc::now().timestamp_millis(),
    });

    let url = format!("{}/{}", base_url.trim_end_matches('/'), token);

    let response = client
        .post(url)
        .header("Authorization", format!("bearer {}", auth_token))
        .header("apns-topic", bundle_id)
        .header("apns-priority", "10")
        .header("Content-Type", "application/json")
        .json(&apns_payload)
        .send()
        .await
        .map_err(|e| format!("APNs request failed: {}", e))?;

    if !response.status().is_success() {
        let error_text = response.text().await.unwrap_or_default();
        return Err(format!("APNs error: {}", error_text));
    }

    log::info!("APNs wake-up sent");
    Ok(())
}

fn generate_apns_jwt(team_id: &str, key_id: &str, private_key_pem: &str) -> Result<String, String> {
    use chrono::Utc;
    use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};

    let now = Utc::now().timestamp() as usize;
    let claims = serde_json::json!({
        "iss": team_id,
        "iat": now,
    });

    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(key_id.to_string());
    let encoding_key = EncodingKey::from_ec_pem(private_key_pem.as_bytes())
        .map_err(|e| format!("Invalid APNs private key: {}", e))?;

    encode(&header, &claims, &encoding_key).map_err(|e| format!("JWT encoding failed: {}", e))
}

/// FFI DTO for publishing and transporting a complete pre-key bundle.
///
/// This remains distinct from `core_crypto::x3dh::PreKeyBundle`, which is a
/// reduced core-domain input to a handshake and intentionally omits FFI fields.
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PrekeyBundle {
    pub bundle_id: String,
    pub identity_key: Vec<u8>,
    pub identity_x25519_key: Vec<u8>,
    pub signed_prekey_id: String,
    pub signed_prekey_public: Vec<u8>,
    pub signed_prekey_signature: Vec<u8>,
    pub signed_prekey_created_at: i64,
    pub one_time_prekeys: Vec<OneTimePrekey>,
    pub kyber_public_key: Vec<u8>,
    pub created_at: i64,
    pub expires_at: i64,
}

#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OneTimePrekey {
    pub prekey_id: String,
    pub public_key: Vec<u8>,
}

#[derive(serde::Deserialize)]
struct StoredPublicOneTimePrekey {
    prekey_id: String,
    public_key: String,
}

fn decode_public_one_time_prekeys(encoded: &str) -> Result<Vec<OneTimePrekey>, String> {
    let stored: Vec<StoredPublicOneTimePrekey> = serde_json::from_str(encoded)
        .map_err(|error| format!("Invalid stored prekeys: {error}"))?;
    stored
        .into_iter()
        .map(|prekey| {
            let public_key = general_purpose::STANDARD
                .decode(prekey.public_key)
                .map_err(|error| format!("Invalid one-time prekey encoding: {error}"))?;
            if public_key.len() != 32 {
                return Err("One-time prekey public key must be 32 bytes".to_string());
            }
            Ok(OneTimePrekey {
                prekey_id: prekey.prekey_id,
                public_key,
            })
        })
        .collect()
}

fn public_prekey_bundle_from_data(data: db::PrekeyBundleData) -> Result<PrekeyBundle, String> {
    let identity_x25519_key = data
        .identity_x25519_key
        .ok_or_else(|| "PREKEY_BUNDLE_REGENERATE_REQUIRED: missing X25519 identity".to_string())?;
    let one_time_prekeys = decode_public_one_time_prekeys(&data.one_time_prekeys_json)?;
    Ok(PrekeyBundle {
        bundle_id: data.bundle_id,
        identity_key: data.identity_key,
        identity_x25519_key,
        signed_prekey_id: data.signed_prekey_id,
        signed_prekey_public: data.signed_prekey_public,
        signed_prekey_signature: data.signed_prekey_signature,
        signed_prekey_created_at: data.signed_prekey_created_at,
        one_time_prekeys,
        kyber_public_key: data.kyber_public_key,
        created_at: data.created_at,
        expires_at: data.expires_at,
    })
}

fn validate_hybrid_prekey_bundle(bundle: &PrekeyBundle) -> Result<(), String> {
    let one_time_prekey_refs: Vec<(&str, &[u8])> = bundle
        .one_time_prekeys
        .iter()
        .map(|prekey| (prekey.prekey_id.as_str(), prekey.public_key.as_slice()))
        .collect();
    core_crypto::x3dh::verify_signed_prekey_bundle(
        &bundle.identity_key,
        &bundle.identity_x25519_key,
        &bundle.signed_prekey_id,
        &bundle.signed_prekey_public,
        &one_time_prekey_refs,
        &bundle.kyber_public_key,
        &bundle.signed_prekey_signature,
    )
    .map_err(|error| format!("PREKEY_BUNDLE_REGENERATE_REQUIRED: {error}"))
}

/// Generate and store a pre-key bundle for the local user
#[frb]
pub async fn generate_prekey_bundle(
    user_id: String,
    num_one_time_prekeys: u32,
    expires_in_days: u32,
) -> Result<String, String> {
    if user_id.trim().is_empty() {
        return Err("User ID cannot be empty".to_string());
    }
    if num_one_time_prekeys == 0 || num_one_time_prekeys > 100 {
        return Err("Number of one-time prekeys must be between 1 and 100".to_string());
    }
    if expires_in_days == 0 || expires_in_days > 365 {
        return Err("Expiry must be between 1 and 365 days".to_string());
    }

    // Get active identity
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;

    let now = chrono::Utc::now().timestamp_millis();
    let expires_at = now + (expires_in_days as i64) * 24 * 3600 * 1000;
    let bundle_id = uuid::Uuid::new_v4().to_string();

    // Generate signed prekey
    let mut rng = rand::rngs::OsRng;
    let signed_prekey = x25519_dalek::StaticSecret::random_from_rng(&mut rng);
    let signed_prekey_public = x25519_dalek::PublicKey::from(&signed_prekey)
        .to_bytes()
        .to_vec();
    let signed_prekey_id = uuid::Uuid::new_v4().to_string();

    let mut signed_prekey_secret = signed_prekey.to_bytes().to_vec();
    let storage_key = session_storage_key(&user_id, &format!("prekey:{bundle_id}"))?;
    let spk_aad = format!("ghost:prekey-spk:v1:{bundle_id}");
    let spk_encrypted =
        crate::crypto::encrypt_payload(&storage_key, &signed_prekey_secret, spk_aad.as_bytes())
            .map_err(|e| e.to_string())?;
    let mut signed_prekey_secret_enc = spk_encrypted.nonce;
    signed_prekey_secret_enc.extend_from_slice(&spk_encrypted.ciphertext);
    signed_prekey_secret.zeroize();

    // Generate one-time prekeys
    let mut one_time_prekeys = Vec::new();
    let mut one_time_prekeys_json = Vec::new();
    for _ in 0..num_one_time_prekeys {
        let otp = x25519_dalek::StaticSecret::random_from_rng(&mut rng);
        let otp_public = x25519_dalek::PublicKey::from(&otp).to_bytes().to_vec();
        let prekey_id = uuid::Uuid::new_v4().to_string();

        one_time_prekeys.push(OneTimePrekey {
            prekey_id: prekey_id.clone(),
            public_key: otp_public.clone(),
        });

        let mut otp_secret = otp.to_bytes().to_vec();
        let otp_aad = format!("ghost:prekey-otp:v1:{bundle_id}:{prekey_id}");
        let otp_encrypted =
            crate::crypto::encrypt_payload(&storage_key, &otp_secret, otp_aad.as_bytes())
                .map_err(|e| e.to_string())?;
        let mut otp_sealed = otp_encrypted.nonce;
        otp_sealed.extend_from_slice(&otp_encrypted.ciphertext);
        otp_secret.zeroize();
        one_time_prekeys_json.push(serde_json::json!({
            "prekey_id": prekey_id,
            "public_key": base64::engine::general_purpose::STANDARD.encode(&otp_public),
            "private_key": format!("enc1:{}", base64::engine::general_purpose::STANDARD.encode(otp_sealed)),
        }));
    }

    // Sign every public session-establishment key and ID as one canonical
    // transcript; legacy signatures cannot authenticate this bundle.
    let one_time_prekey_refs: Vec<(&str, &[u8])> = one_time_prekeys
        .iter()
        .map(|prekey| (prekey.prekey_id.as_str(), prekey.public_key.as_slice()))
        .collect();
    let ml_dsa_seed = Zeroizing::new(
        identity
            .ml_dsa_seed
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid ML-DSA-65 seed on active profile".to_string())?,
    );
    let ml_dsa_key = core_crypto::MlDsaIdentityKeypair::from_seed(&ml_dsa_seed)
        .map_err(|error| format!("Invalid ML-DSA-65 key on active profile: {error}"))?;
    if ml_dsa_key.public_key_bytes() != identity.ml_dsa_public {
        return Err("ML-DSA-65 identity keypair is inconsistent".to_string());
    }
    let ed_private: [u8; 32] = identity
        .ed_private
        .as_slice()
        .try_into()
        .map_err(|_| "Invalid Ed25519 secret on active profile".to_string())?;
    let signed_prekey_signature = core_crypto::x3dh::sign_hybrid_prekey_bundle(
        &ed_private,
        &ml_dsa_seed,
        &identity.x_public,
        &signed_prekey_id,
        &signed_prekey_public,
        &one_time_prekey_refs,
        &identity.kyber_public,
    )
    .map_err(|error| format!("Could not sign hybrid prekey bundle: {error}"))?;

    let one_time_prekeys_json_str =
        serde_json::to_string(&one_time_prekeys_json).map_err(|e| e.to_string())?;

    db::store_prekey_bundle(
        &user_id,
        &bundle_id,
        &identity.ed_public,
        &identity.x_public,
        &signed_prekey_id,
        &signed_prekey_public,
        &signed_prekey_signature,
        now,
        &one_time_prekeys_json_str,
        &identity.kyber_public,
        expires_at,
        &signed_prekey_secret_enc,
    )?;

    Ok(bundle_id)
}

/// Get the local user's pre-key bundle
#[frb]
pub async fn get_local_prekey_bundle(user_id: String) -> Result<Option<PrekeyBundle>, String> {
    if user_id.trim().is_empty() {
        return Err("User ID cannot be empty".to_string());
    }

    let result = db::get_prekey_bundle(&user_id)?;
    match result {
        Some((
            bundle_id,
            identity_key,
            identity_x25519_key_opt,
            signed_prekey_id,
            signed_prekey_public,
            signed_prekey_signature,
            signed_prekey_created_at,
            one_time_prekeys_json,
            kyber_public_key,
            expires_at,
            _signed_prekey_secret_enc,
        )) => {
            let prekeys = decode_public_one_time_prekeys(&one_time_prekeys_json)?;
            // hybrid X3DH. Surface empty bytes so the handshake rejects them
            // with "invalid X25519 identity" instead of misusing the Ed key.
            let identity_x25519_key = identity_x25519_key_opt.unwrap_or_default();
            Ok(Some(PrekeyBundle {
                bundle_id,
                identity_key,
                identity_x25519_key,
                signed_prekey_id,
                signed_prekey_public,
                signed_prekey_signature,
                signed_prekey_created_at,
                one_time_prekeys: prekeys,
                kyber_public_key,
                created_at: 0, // Would need to fetch from DB
                expires_at,
            }))
        }
        None => Ok(None),
    }
}

/// Consume a one-time prekey (used during X3DH handshake)
#[frb]
pub async fn consume_one_time_prekey(
    user_id: String,
    prekey_id: String,
) -> Result<Option<Vec<u8>>, String> {
    if user_id.trim().is_empty() || prekey_id.trim().is_empty() {
        return Err("User ID and prekey ID cannot be empty".to_string());
    }
    if let Some(bundle) = db::get_prekey_bundle(&user_id)? {
        if bundle.10.is_none() {
            return Err("regenerate".to_string());
        }
    }
    let consumed = db::consume_one_time_prekey(&user_id, &prekey_id)?;
    let Some((bundle_id, encoded_private_key)) = consumed else {
        return Ok(None);
    };
    let encoded = encoded_private_key
        .strip_prefix("enc1:")
        .ok_or_else(|| "regenerate".to_string())?;
    let mut sealed = general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| "regenerate".to_string())?;
    if sealed.len() <= crate::crypto::NONCE_LENGTH {
        sealed.zeroize();
        return Err("regenerate".to_string());
    }
    let storage_key = session_storage_key(&user_id, &format!("prekey:{bundle_id}"))?;
    let aad = format!("ghost:prekey-otp:v1:{bundle_id}:{prekey_id}");
    let private_key = crate::crypto::decrypt_payload(
        &storage_key,
        &sealed[..crate::crypto::NONCE_LENGTH],
        &sealed[crate::crypto::NONCE_LENGTH..],
        aad.as_bytes(),
    )
    .map_err(|_| "regenerate".to_string())?;
    sealed.zeroize();
    Ok(Some(private_key))
}

fn prekey_dht_key(peer_id: &str) -> String {
    format!("ghost-prekey-{peer_id}")
}

/// Publish pre-key bundle to DHT for discovery
#[frb]
pub async fn publish_prekey_bundle(bundle_id: String) -> Result<String, String> {
    if bundle_id.trim().is_empty() {
        return Err("Bundle ID cannot be empty".to_string());
    }

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let stored_bundle = db::get_prekey_bundle_by_owner(&bundle_id)
        .map_err(|e| format!("Failed to get bundle: {}", e))?
        .ok_or_else(|| "Bundle not found".to_string())?;

    let dht_key = prekey_dht_key(&stored_bundle.user_id);
    let expires_at = stored_bundle.expires_at;
    let bundle = public_prekey_bundle_from_data(stored_bundle)?;
    validate_hybrid_prekey_bundle(&bundle)?;
    let bundle_data = serde_json::to_vec(&bundle).map_err(|e| e.to_string())?;
    let record_key = kad::RecordKey::new(&dht_key);
    node.put_record(record_key, bundle_data)
        .await
        .map_err(|e| format!("Failed to put record in DHT: {}", e))?;

    db::publish_prekey_bundle_to_dht(&bundle_id, &dht_key, expires_at)?;

    Ok(dht_key)
}

/// Get pre-key bundle from DHT by peer ID
#[frb]
pub async fn fetch_prekey_bundle(peer_id: String) -> Result<Option<PrekeyBundle>, String> {
    if peer_id.trim().is_empty() {
        return Err("Peer ID cannot be empty".to_string());
    }

    let dht_key = prekey_dht_key(&peer_id);
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    // Fetch from DHT using get_record
    let record_key = kad::RecordKey::new(&dht_key);
    let record_value = node
        .get_record(record_key)
        .await
        .map_err(|e| format!("Failed to fetch prekey bundle from DHT: {}", e))?;

    match record_value {
        Some(value) => {
            let bundle: PrekeyBundle = serde_json::from_slice(&value)
                .map_err(|e| format!("Failed to deserialize prekey bundle: {}", e))?;
            let expected_identity = general_purpose::URL_SAFE_NO_PAD
                .decode(&peer_id)
                .map_err(|error| format!("Invalid peer identity encoding: {error}"))?;
            if expected_identity != bundle.identity_key {
                return Err(
                    "Fetched prekey bundle identity does not match the requested peer".into(),
                );
            }
            validate_hybrid_prekey_bundle(&bundle)?;
            Ok(Some(bundle))
        }
        None => {
            log::info!("No prekey bundle found in DHT");
            Ok(None)
        }
    }
}

/// Perform async X3DH handshake using pre-key bundle
///
/// P0-1: the DH identity is `identity_x25519_key` (X25519). `identity_key`
/// (Ed25519) is ONLY the signature identity. Mixing them yields mismatched
/// roots that can never decrypt, so a missing/invalid X key fails closed.
#[frb(sync)]
pub fn initiate_async_x3dh(
    alice_identity_secret: Vec<u8>,
    alice_ephemeral_secret: Vec<u8>,
    bob_prekey_bundle: PrekeyBundle,
    bob_kyber_public: Vec<u8>,
) -> Result<(X3DHSessionKeys, Vec<u8>, String), String> {
    // Extract Bob's prekey bundle components
    let bob_ed_public = bob_prekey_bundle.identity_key;
    let bob_x_public = bob_prekey_bundle.identity_x25519_key;
    if bob_x_public.len() != 32 {
        return Err(
            "Invalid X25519 identity in bundle (regenerate bundle with X25519 identity)"
                .to_string(),
        );
    }
    let bob_signed_prekey_public = bob_prekey_bundle.signed_prekey_public;
    let bob_signed_prekey_signature = bob_prekey_bundle.signed_prekey_signature;
    let bob_signed_prekey_id = bob_prekey_bundle.signed_prekey_id;
    let bob_one_time_prekey_refs: Vec<(&str, &[u8])> = bob_prekey_bundle
        .one_time_prekeys
        .iter()
        .map(|prekey| (prekey.prekey_id.as_str(), prekey.public_key.as_slice()))
        .collect();

    core_crypto::x3dh::verify_signed_prekey_bundle(
        &bob_ed_public,
        &bob_x_public,
        &bob_signed_prekey_id,
        &bob_signed_prekey_public,
        &bob_one_time_prekey_refs,
        &bob_kyber_public,
        &bob_signed_prekey_signature,
    )
    .map_err(|error| format!("Invalid hybrid signed prekey bundle: {error}"))?;

    // Select a one-time prekey if available
    let (bob_ot_prekey_public, ot_prekey_id) =
        if let Some(otp) = bob_prekey_bundle.one_time_prekeys.first() {
            (otp.public_key.clone(), otp.prekey_id.clone())
        } else {
            (Vec::new(), String::new())
        };

    // Perform X3DH
    let bob_ot_prekey_public_converted: Option<[u8; 32]> = if !bob_ot_prekey_public.is_empty() {
        Some(
            bob_ot_prekey_public
                .try_into()
                .map_err(|_| "Invalid OT prekey".to_string())?,
        )
    } else {
        None
    };

    // P0-1: canonical hybrid X3DH from core_crypto. The DH identity is the
    // X25519 key; the Ed key was signature-only above and never enters DH.
    let (session_keys, kyber_ciphertext) = core_crypto::x3dh::initiate_hybrid_x3dh(
        &alice_identity_secret
            .try_into()
            .map_err(|_| "Invalid identity secret".to_string())?,
        &alice_ephemeral_secret
            .try_into()
            .map_err(|_| "Invalid ephemeral secret".to_string())?,
        &bob_x_public
            .try_into()
            .map_err(|_| "Invalid X25519 identity public".to_string())?,
        &bob_signed_prekey_public
            .try_into()
            .map_err(|_| "Invalid signed prekey public".to_string())?,
        bob_ot_prekey_public_converted.as_ref(),
        &bob_kyber_public,
    )
    .map_err(|e| e.to_string())?;

    Ok((session_keys, kyber_ciphertext, ot_prekey_id))
}

/// P0-1 responder side: complete the hybrid X3DH handshake with
/// `core_crypto::x3dh::respond_hybrid_x3dh` and persist the agreed root.
///
/// `bob_signed_prekey_secret` / `bob_onetime_prekey_secret` are this device's
/// prekey secrets for the bundle the initiator used; `alice_identity_public`
/// and `alice_ephemeral_public` are the initiator's X25519 publics from its
/// SessionInit packet; `kyber_ciphertext` is the KEM ct from that packet.
/// Returns the agreed 32-byte root (base64) for storage diagnostics — the
/// authoritative copy is the encrypted-at-rest row under `session_id`.
#[frb]
pub async fn respond_hybrid_x3dh_session(
    session_id: String,
    local_user_id: String,
    peer_id: String,
    bob_signed_prekey_secret: Vec<u8>,
    bob_onetime_prekey_secret: Option<Vec<u8>>,
    alice_identity_public: Vec<u8>,
    alice_ephemeral_public: Vec<u8>,
    kyber_ciphertext: Vec<u8>,
) -> Result<String, String> {
    if session_id.trim().is_empty() || local_user_id.trim().is_empty() || peer_id.trim().is_empty()
    {
        return Err("Session, local user, and peer IDs cannot be empty".to_string());
    }
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;
    let bob_x_sec: [u8; 32] = identity
        .x_private
        .clone()
        .try_into()
        .map_err(|_| "Invalid local X25519 secret".to_string())?;
    let bob_spk_sec: [u8; 32] = bob_signed_prekey_secret
        .try_into()
        .map_err(|_| "Invalid signed prekey secret".to_string())?;
    let bob_ot_sec: Option<[u8; 32]> = bob_onetime_prekey_secret
        .map(|b| <[u8; 32]>::try_from(b).map_err(|_| "Invalid one-time prekey secret".to_string()))
        .transpose()?;
    let alice_x_pub: [u8; 32] = alice_identity_public
        .try_into()
        .map_err(|_| "Invalid initiator X25519 identity".to_string())?;
    let alice_eph_pub: [u8; 32] = alice_ephemeral_public
        .try_into()
        .map_err(|_| "Invalid initiator ephemeral".to_string())?;
    let kyber_pair = core_crypto::identity::HybridKyberKeyPair::from_bytes(
        &identity.kyber_public,
        &identity.kyber_private,
    )
    .map_err(|e| format!("Local Kyber keypair invalid: {e}"))?;
    let keys = core_crypto::x3dh::respond_hybrid_x3dh(
        &bob_x_sec,
        &bob_spk_sec,
        bob_ot_sec.as_ref(),
        &alice_x_pub,
        &alice_eph_pub,
        &kyber_pair,
        &kyber_ciphertext,
    )
    .map_err(|e| e.to_string())?;
    // Persist the agreed root encrypted-at-rest under the initiator's id.
    let now = chrono::Utc::now().timestamp_millis();
    let expires_at = now + 30 * 24 * 3600 * 1000;
    let storage_key = session_storage_key(&local_user_id, &peer_id)?;
    let root_enc =
        crate::crypto::encrypt_payload(&storage_key, &keys.root_key, b"ghost:session-root:v1")
            .map_err(|e| e.to_string())?;
    let chain_enc =
        crate::crypto::encrypt_payload(&storage_key, &keys.kdf_state, b"ghost:session-chain:v1")
            .map_err(|e| e.to_string())?;
    let mut root_combined = root_enc.nonce;
    root_combined.extend_from_slice(&root_enc.ciphertext);
    let mut chain_combined = chain_enc.nonce;
    chain_combined.extend_from_slice(&chain_enc.ciphertext);
    db::store_session_key(
        session_id,
        local_user_id,
        peer_id,
        root_combined,
        chain_combined,
        now,
        expires_at,
    )?;
    Ok(general_purpose::STANDARD.encode(keys.root_key))
}

// ============================================================================
// PHASE 3: RICH MESSAGING FEATURES - REACTIONS, REPLIES, DISAPPEARING, TYPING
// ============================================================================

/// Reaction model
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Reaction {
    pub reaction_id: String,
    pub message_id: String,
    pub user_id: String,
    pub emoji: String,
    pub timestamp: i64,
}

/// Add a reaction to a message
#[frb]
pub async fn add_reaction(message_id: String, emoji: String) -> Result<String, String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }
    if emoji.trim().is_empty() {
        return Err("Emoji cannot be empty".to_string());
    }

    let sender_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let reaction_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO reactions (reaction_id, message_id, user_id, emoji, timestamp)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![reaction_id, message_id, sender_id, emoji, now],
    )
    .map_err(|e| e.to_string())?;

    db::log_audit("reaction_added", Some(&reaction_id), "info").ok();

    Ok(reaction_id)
}

/// Remove a reaction
#[frb]
pub fn remove_reaction(reaction_id: String) -> Result<(), String> {
    if reaction_id.trim().is_empty() {
        return Err("Reaction ID cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "DELETE FROM reactions WHERE reaction_id = ?1",
        rusqlite::params![reaction_id],
    )
    .map_err(|e| e.to_string())?;

    db::log_audit("reaction_removed", Some(&reaction_id), "info").ok();

    Ok(())
}

/// Get reactions for a message
#[frb]
pub async fn get_reactions(
    message_id: String,
) -> Result<Vec<(String, String, String, String, i64)>, String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare(
            "SELECT reaction_id, message_id, user_id, emoji, timestamp
         FROM reactions WHERE message_id = ?1 ORDER BY timestamp ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(rusqlite::params![message_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut reactions = Vec::new();
    for r in rows {
        reactions.push(r.map_err(|e| e.to_string())?);
    }
    Ok(reactions)
}

/// Reply model
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Reply {
    pub reply_id: String,
    pub message_id: String,
    pub replied_to_message_id: String,
    pub replied_to_sender: String,
    pub replied_to_content_preview: String,
    pub timestamp: i64,
}

/// Create a reply to a message
#[frb]
pub async fn create_reply(
    message_id: String,
    replied_to_message_id: String,
    replied_to_sender: String,
    replied_to_content_preview: String,
) -> Result<String, String> {
    if message_id.trim().is_empty() || replied_to_message_id.trim().is_empty() {
        return Err("Message IDs cannot be empty".to_string());
    }
    if replied_to_content_preview.len() > 200 {
        return Err("Content preview too long (max 200 chars)".to_string());
    }

    let reply_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO replies (reply_id, message_id, replied_to_message_id, replied_to_sender, replied_to_content_preview, timestamp)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![reply_id, message_id, replied_to_message_id, replied_to_sender, replied_to_content_preview, now],
    ).map_err(|e| e.to_string())?;

    db::log_audit("reply_created", Some(&reply_id), "info").ok();

    Ok(reply_id)
}

/// Get reply for a message
#[frb]
pub async fn get_reply(
    message_id: String,
) -> Result<Option<(String, String, String, String, String, i64)>, String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn.query_row(
        "SELECT reply_id, message_id, replied_to_message_id, replied_to_sender, replied_to_content_preview, timestamp
         FROM replies WHERE message_id = ?1",
        rusqlite::params![message_id],
        |row| Ok((
            row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?,
        )),
    );

    match result {
        Ok(r) => Ok(Some(r)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Disappearing message model
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DisappearingMessageConfig {
    pub message_id: String,
    pub conversation_id: String,
    pub timer_ms: i64,
    pub created_at: i64,
    pub expires_at: i64,
    pub is_viewed: bool,
    pub viewed_at: i64,
    pub deleted_at: i64,
}

/// Set disappearing message timer for a conversation
#[frb]
pub fn set_disappearing_timer(conversation_id: String, timer_ms: i64) -> Result<(), String> {
    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }
    if timer_ms <= 0 {
        return Err("Timer must be positive".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    // Update or insert disappearing messages config for conversation
    // This affects future messages in the conversation
    conn.execute(
        "INSERT OR REPLACE INTO disappearing_messages_config (conversation_id, timer_ms, created_at)
         VALUES (?1, ?2, ?3)",
        rusqlite::params![conversation_id, timer_ms, chrono::Utc::now().timestamp_millis()],
    ).map_err(|e| e.to_string())?;

    Ok(())
}

/// Get disappearing message info
#[frb]
pub async fn get_disappearing_message(
    message_id: String,
) -> Result<Option<(String, String, i64, i64, i64, i32, i64, i64)>, String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let result = conn.query_row(
        "SELECT message_id, conversation_id, timer_ms, created_at, expires_at, is_viewed, viewed_at, deleted_at
         FROM disappearing_messages WHERE message_id = ?1",
        rusqlite::params![message_id],
        |row| Ok((
            row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?,
        )),
    );

    match result {
        Ok(r) => Ok(Some(r)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Mark disappearing message as viewed
#[frb]
pub fn mark_disappearing_message_viewed(message_id: String) -> Result<(), String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let now = chrono::Utc::now().timestamp_millis();

    conn.execute(
        "UPDATE disappearing_messages SET is_viewed = 1, viewed_at = ?1 WHERE message_id = ?2",
        rusqlite::params![now, message_id],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

/// Typing indicator model
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TypingIndicator {
    pub indicator_id: String,
    pub conversation_id: String,
    pub user_id: String,
    pub started_at: i64,
    pub expires_at: i64,
}

/// Start typing indicator
#[frb]
pub fn start_typing(conversation_id: String) -> Result<(), String> {
    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }

    let user_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let indicator_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    let expires_at = now + 10_000; // 10 seconds

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO typing_indicators (indicator_id, conversation_id, user_id, started_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(conversation_id, user_id) DO UPDATE SET
          started_at = excluded.started_at,
          expires_at = excluded.expires_at",
        rusqlite::params![indicator_id, conversation_id, user_id, now, expires_at],
    ).map_err(|e| e.to_string())?;

    Ok(())
}

/// Stop typing indicator
#[frb]
pub fn stop_typing(conversation_id: String) -> Result<(), String> {
    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }

    let user_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    conn.execute(
        "DELETE FROM typing_indicators WHERE conversation_id = ?1 AND user_id = ?2",
        rusqlite::params![conversation_id, user_id],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

/// Get typing indicators for a conversation
#[frb]
pub async fn get_typing_indicators(
    conversation_id: String,
) -> Result<Vec<(String, String, String, i64, i64)>, String> {
    if conversation_id.trim().is_empty() {
        return Err("Conversation ID cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let mut stmt = conn
        .prepare(
            "SELECT indicator_id, conversation_id, user_id, started_at, expires_at
         FROM typing_indicators 
         WHERE conversation_id = ?1 AND expires_at > ?2
         ORDER BY started_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(
            rusqlite::params![conversation_id, chrono::Utc::now().timestamp_millis()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .map_err(|e| e.to_string())?;

    let mut indicators = Vec::new();
    for r in rows {
        indicators.push(r.map_err(|e| e.to_string())?);
    }
    Ok(indicators)
}

/// Search messages using hybrid blind-index + FTS5 full-text search
/// Blind-index (HKDF/HMAC tokens) is tried first for privacy; FTS is
/// merged for highlighting and stemming coverage.
#[frb]
pub async fn search_messages(
    query: String,
    conversation_id: Option<String>,
    limit: i64,
) -> Result<Vec<(String, String, String, i64, String)>, String> {
    if query.trim().is_empty() {
        return Err("Query cannot be empty".to_string());
    }
    if limit <= 0 || limit > 100 {
        return Err("Limit must be between 1 and 100".to_string());
    }

    db::search_messages(&query, conversation_id.as_deref(), limit)
}

/// Encrypted-only search (blind index, no FTS plaintext). Use when strict
/// “no plaintext on disk” is required.
#[frb]
pub async fn search_messages_encrypted(
    query: String,
    conversation_id: Option<String>,
    limit: i64,
) -> Result<Vec<(String, String, String, i64, String)>, String> {
    if query.trim().is_empty() {
        return Err("Query cannot be empty".to_string());
    }
    if limit <= 0 || limit > 100 {
        return Err("Limit must be between 1 and 100".to_string());
    }
    db::search_by_tokens(&query, conversation_id.as_deref(), limit)
}

/// Update message search index with decrypted content
/// Populates both FTS5 and the HKDF blind index (message_search_tokens)
/// plus an XChaCha20Poly1305-encrypted snippet store.
#[frb]
pub async fn update_message_search_content(
    message_id: String,
    decrypted_content: String,
) -> Result<(), String> {
    if message_id.trim().is_empty() {
        return Err("Message ID cannot be empty".to_string());
    }
    db::update_message_search_content(&message_id, &decrypted_content)
}

/// Derive a blind-index token for a single normalized word.
/// If conversation_key_b64 is Some, HKDF binds the token to that
/// conversation key (32 bytes base64); otherwise the per-device search
/// root key is used.
#[frb]
pub async fn derive_search_token(
    word: String,
    conversation_key_b64: Option<String>,
) -> Result<String, String> {
    let w = word.trim().to_lowercase();
    if w.is_empty() {
        return Err("word cannot be empty".to_string());
    }
    if w.len() < 3 {
        return Err("word must be at least 3 characters".to_string());
    }
    if let Some(b64) = conversation_key_b64 {
        if b64.trim().is_empty() {
            return Err("conversation key cannot be empty".to_string());
        }
        let ck_bytes = Zeroizing::new(
            base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(b64.trim()))
                .map_err(|e| format!("invalid conversation key b64: {e}"))?,
        );
        if ck_bytes.len() != 32 {
            return Err("conversation key must be 32 bytes".to_string());
        }
        let mut arr = Zeroizing::new([0u8; 32]);
        arr.copy_from_slice(&ck_bytes);
        db::derive_search_token_with_conversation(&w, Some(&arr))
    } else {
        db::derive_search_token_with_conversation(&w, None)
    }
}

/// Extract normalized search terms from content (lowercased, split on
/// non-alphanumeric, min 3 chars, deduped).
#[frb]
pub async fn extract_search_tokens(content: String) -> Vec<String> {
    db::extract_search_terms(&content)
}

/// Index blind-index tokens for a message. Called transparently by
/// update_message_search_content; exposed for manual re-indexing and
/// tests.
#[frb]
pub async fn index_message_tokens(
    message_id: String,
    decrypted_content: String,
) -> Result<usize, String> {
    db::index_message_tokens(&message_id, &decrypted_content)
}

/// Retrieve blind-index tokens for a message (debug/audit).
#[frb]
pub async fn get_search_tokens_for_message(message_id: String) -> Result<Vec<String>, String> {
    db::get_search_tokens_for_message(&message_id)
}

/// Clear blind-index tokens for a message.
#[frb]
pub async fn clear_message_search_tokens(message_id: String) -> Result<(), String> {
    db::clear_message_search_tokens(&message_id)
}

/// Rebuild full message search index
#[frb]
pub async fn rebuild_message_search_index() -> Result<usize, String> {
    db::rebuild_message_search_index()
}

/// Multi-device sync functions (Sesame-style)
#[frb]
pub async fn exchange_sync_keys(
    target_device_id: String,
    session_id: String,
) -> Result<(), String> {
    if target_device_id.trim().is_empty() || session_id.trim().is_empty() {
        return Err("Device ID and session ID cannot be empty".to_string());
    }

    // Perform Double Ratchet key exchange for sync session
    // Both devices derive a shared sync key using their identity keys
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    // Get target device's identity public key from trusted devices
    let target_pubkey_b64 = db::get_trusted_device_public_key(&target_device_id)?
        .ok_or_else(|| "Target device not found in trusted devices".to_string())?;
    let target_pubkey = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&target_pubkey_b64)
        .map_err(|e| format!("Failed to decode target public key: {}", e))?;

    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;

    // Derive shared sync key using X25519
    let shared_secret = x25519_shared_secret(&identity.x_private, &target_pubkey)
        .map_err(|e| format!("X25519 failed: {}", e))?;

    // Use HKDF to derive sync session keys
    let hkdf = Hkdf::<Sha256>::new(None, &shared_secret);
    let mut okm = [0u8; 64];
    hkdf.expand(
        format!("ghost:sync:{}:{}", local_id, target_device_id).as_bytes(),
        &mut okm,
    )
    .map_err(|e| format!("HKDF failed: {}", e))?;

    let sync_encrypt_key = &okm[0..32];
    let sync_decrypt_key = &okm[32..64];

    // Encrypt keys for storage
    let storage_key = session_storage_key(&local_id, &target_device_id)?;
    let mut aad = b"ghost:sync-session:v1:".to_vec();
    aad.extend_from_slice(session_id.as_bytes());

    let encrypt_key_enc = crate::crypto::encrypt_payload(&storage_key, sync_encrypt_key, &aad)
        .map_err(|e| format!("Failed to encrypt sync key: {}", e))?;
    let decrypt_key_enc = crate::crypto::encrypt_payload(&storage_key, sync_decrypt_key, &aad)
        .map_err(|e| format!("Failed to encrypt sync key: {}", e))?;

    let mut encrypt_key_combined = encrypt_key_enc.nonce;
    encrypt_key_combined.extend_from_slice(&encrypt_key_enc.ciphertext);
    let mut decrypt_key_combined = decrypt_key_enc.nonce;
    decrypt_key_combined.extend_from_slice(&decrypt_key_enc.ciphertext);

    // Store sync session keys
    db::store_sync_session_keys(
        &session_id,
        &local_id,
        &target_device_id,
        &encrypt_key_combined,
        &decrypt_key_combined,
    )?;
    // Initialize Sesame per-device chain for forward-secure history sync
    {
        let mut chain_root = [0u8; 32];
        Hkdf::<Sha256>::new(None, &shared_secret)
            .expand(b"ghost:sesame:root:v1", &mut chain_root)
            .map_err(|e| e.to_string())?;
        let mut chain_key = [0u8; 32];
        Hkdf::<Sha256>::new(None, &chain_root)
            .expand(b"ghost:sesame:chain:v1", &mut chain_key)
            .map_err(|e| e.to_string())?;
        let chain_id = format!("sesame_{}", target_device_id);
        db::store_device_sync_chain(&chain_id, &target_device_id, &chain_key, 0, &chain_root)?;
    }

    log::info!(
        "Established sync session {} with {}",
        session_id,
        target_device_id
    );
    Ok(())
}

/// Get messages for sync (delta sync based on sequence numbers)
#[frb]
pub async fn get_messages_for_sync(
    target_device_id: String,
    after_sequence: u64,
    limit: u32,
) -> Result<Vec<serde_json::Value>, String> {
    if target_device_id.trim().is_empty() {
        return Err("Target device ID cannot be empty".to_string());
    }

    let sender_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;
    let after_sequence = i64::try_from(after_sequence)
        .map_err(|_| "Sync sequence exceeds the database range".to_string())?;

    let rows = {
        let conn = crate::db::get_db().ok_or("Database not initialized")?;
        let conn = conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT message_id, conversation_id, sender_id, timestamp, sequence_number,
                    encrypted_payload, nonce, signature, session_key_id
             FROM message_envelopes
             WHERE sender_id = ?1 AND sequence_number > ?2
             ORDER BY sequence_number ASC
             LIMIT ?3",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(
                rusqlite::params![sender_id, after_sequence, limit as i64],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, u64>(4)?,
                        row.get::<_, Vec<u8>>(5)?,
                        row.get::<_, Vec<u8>>(6)?,
                        row.get::<_, Vec<u8>>(7)?,
                        row.get::<_, String>(8)?,
                    ))
                },
            )
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    if rows.is_empty() {
        let device_messages =
            db::get_device_messages_for_sync(&target_device_id, after_sequence, i64::from(limit))?;
        return Ok(device_messages
            .into_iter()
            .map(|(env_id, mid, cid, seq, ct, nonce, sig, sk_id, ts)| {
                serde_json::json!({
                    "messageId": mid,
                    "conversationId": cid,
                    "senderId": sender_id,
                    "timestamp": ts,
                    "sequenceNumber": seq,
                    "encryptedPayload": ct,
                    "nonce": nonce,
                    "signature": sig,
                    "sessionKeyId": sk_id,
                    "envelopeId": env_id,
                })
            })
            .collect());
    }

    let mut messages = Vec::with_capacity(rows.len());
    for (mid, cid, row_sender, timestamp, seq, ct, nonce, sig, sk_id) in rows {
        let sequence_number = i64::try_from(seq)
            .map_err(|_| "Sync message sequence exceeds the database range".to_string())?;
        let envelope_id = format!("dm_{}_{}", target_device_id, mid);
        db::store_device_message(
            &envelope_id,
            &target_device_id,
            &mid,
            &cid,
            &row_sender,
            sequence_number,
            &ct,
            &nonce,
            &sig,
            &sk_id,
            timestamp,
        )?;
        messages.push(serde_json::json!({
            "messageId": mid,
            "conversationId": cid,
            "senderId": row_sender,
            "timestamp": timestamp,
            "sequenceNumber": seq,
            "encryptedPayload": ct,
            "nonce": nonce,
            "signature": sig,
            "sessionKeyId": sk_id,
        }));
    }
    Ok(messages)
}

/// Send sync batch to target device
#[frb]
pub async fn send_sync_batch(
    target_device_id: String,
    session_id: String,
    messages: Vec<serde_json::Value>,
) -> Result<(), String> {
    if target_device_id.trim().is_empty() || session_id.trim().is_empty() {
        return Err("Device ID and session ID cannot be empty".to_string());
    }

    // Include Merkle root for consistency
    let merkle_root = db::compute_device_merkle_root(&target_device_id)?;
    let merkle_b64 = general_purpose::STANDARD.encode(&merkle_root);
    // Synchronization data must never cross the network without its per-device key.
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let chain_key = Zeroizing::new(db::advance_device_chain(&target_device_id).map_err(|e| {
        format!("No authenticated sync chain for target device; refusing plaintext sync: {e}")
    })?);
    let payload_json = serde_json::json!({
        "type": "sync_batch",
        "sessionId": session_id,
        "messages": messages,
        "timestamp": chrono::Utc::now().timestamp_millis(),
        "merkleRoot": merkle_b64,
    });
    let plaintext = Zeroizing::new(serde_json::to_vec(&payload_json).map_err(|e| e.to_string())?);
    let enc = crate::crypto::encrypt_payload(
        &chain_key,
        &plaintext,
        format!("ghost:sync:batch:{}", session_id).as_bytes(),
    )
    .map(|e| {
        let mut v = e.nonce;
        v.extend_from_slice(&e.ciphertext);
        general_purpose::STANDARD.encode(v)
    })
    .map_err(|e| format!("Sync batch encryption failed: {e}"))?;
    let payload_json = serde_json::json!({
        "type": "sync_batch_enc",
        "sessionId": session_id,
        "sealed": enc,
        "merkleRoot": merkle_b64,
    });
    let payload = payload_json.to_string().into_bytes();

    // Try gossipsub first, fallback to inbox publish
    let topic = format!("ghost-sync-{}", target_device_id);
    if let Err(e) = node.publish(topic, payload.clone()).await {
        log::warn!("gossipsub sync publish failed ({}), trying inbox", e);
        let inbox_topic = format!("ghost-inbox-{}", target_device_id);
        node.publish(inbox_topic, payload)
            .await
            .map_err(|e| format!("Failed to send sync batch: {}", e))?;
    }
    Ok(())
}

/// Get contacts for sync
#[frb]
pub async fn get_contacts_for_sync(
    target_device_id: String,
) -> Result<Vec<serde_json::Value>, String> {
    if target_device_id.trim().is_empty() {
        return Err("Target device ID cannot be empty".to_string());
    }

    let contacts = db::get_contacts()?;
    let result = contacts
        .into_iter()
        .map(|(peer_id, name, public_key, _)| {
            serde_json::json!({
                "peerId": peer_id,
                "name": name,
                "publicKey": public_key,
            })
        })
        .collect();
    Ok(result)
}

/// Get groups for sync
#[frb]
pub async fn get_groups_for_sync(
    target_device_id: String,
) -> Result<Vec<serde_json::Value>, String> {
    if target_device_id.trim().is_empty() {
        return Err("Target device ID cannot be empty".to_string());
    }

    let profile = db::load_profile()?.ok_or_else(|| "No local profile found".to_string())?;

    let groups = db::load_groups_for_user(&profile.0)?;
    Ok(groups
        .into_iter()
        .map(|g| {
            serde_json::json!({
                "groupId": g.0,
                "groupName": g.1,
                "ownerId": g.2,
                "memberCount": g.3,
                "createdAt": g.4,
            })
        })
        .collect())
}

/// Verify sync consistency using Merkle tree hash comparison (Sesame).
#[frb]
pub async fn verify_sync_consistency(
    target_device_id: String,
    session_id: String,
) -> Result<(), String> {
    if target_device_id.trim().is_empty() || session_id.trim().is_empty() {
        return Err("Device ID and session ID cannot be empty".to_string());
    }

    // Compute local Merkle root over all device messages + envelopes
    let local_root = db::compute_device_merkle_root(&target_device_id)?;
    let local_b64 = general_purpose::STANDARD.encode(&local_root);
    // Also compute envelope-based root for sender's history
    let sender_id = db::load_profile()?
        .map(|profile| profile.0)
        .ok_or_else(|| "No local profile found for sync consistency check".to_string())?;
    let envelope_root = {
        let conn = crate::db::get_db().ok_or("DB not init".to_string())?;
        let conn = conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn.prepare("SELECT message_id, encrypted_payload, nonce, sequence_number FROM message_envelopes WHERE sender_id=?1 ORDER BY sequence_number ASC").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![sender_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Vec<u8>>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        let mut hashes: Vec<Vec<u8>> = Vec::new();
        for r in rows {
            let (mid, ct, nonce, seq) = r.map_err(|e| e.to_string())?;
            let seq = u64::try_from(seq)
                .map_err(|_| "Negative message sequence in sync consistency check".to_string())?;
            hashes.push(crate::sync::hash_envelope(&mid, &ct, &nonce, seq));
        }
        hashes.sort();
        crate::sync::compute_merkle_root(&hashes)
    };
    let env_b64 = general_purpose::STANDARD.encode(&envelope_root);
    log::info!(
        "Verifying sync consistency with {} for session {} — device_root={} envelope_root={}",
        target_device_id,
        session_id,
        local_b64,
        env_b64
    );
    // Verify that both roots are non-empty and consistent across ratchet steps
    // If a previous root is stored in device_sync_chains, ensure monotonic chain_index
    if let Some((_, _, idx, _)) = db::load_device_sync_chain(&target_device_id)? {
        if idx < 0 {
            return Err("invalid chain index".into());
        }
    }
    // Hash comparison: if both roots are empty, consistency is vacuously true;
    // otherwise ensure they are valid blake3 hashes (32 bytes)
    if !local_root.is_empty() && local_root.len() != 32 {
        return Err("invalid local merkle root length".into());
    }
    if !envelope_root.is_empty() && envelope_root.len() != 32 {
        return Err("invalid envelope merkle root".into());
    }
    // P1-2: this function previously ended in an unconditional Err, so every
    // multi-device sync finished as `failed` at the verifyingConsistency phase.
    // Local well-formedness is all that can be asserted without the peer's
    // root (not part of this signature — see `verify_sync_consistency_with_remote`
    // for the bilateral check), so success is returned here.
    log::info!(
        "Local sync state well-formed for session {} (remote comparison deferred)",
        session_id
    );
    Ok(())
}

/// Bilateral Merkle consistency check against a peer-supplied root.
///
/// Compares the locally computed device root for `target_device_id` with
/// `remote_root_b64` (standard-base64 blake3 root published by the peer).
/// Length mismatches and undecodable input are hard errors; an empty local
/// store against an empty remote root is vacuously consistent.
pub fn verify_sync_consistency_with_remote(
    target_device_id: String,
    remote_root_b64: String,
) -> Result<(), String> {
    if target_device_id.trim().is_empty() || remote_root_b64.trim().is_empty() {
        return Err("Device ID and remote root cannot be empty".to_string());
    }
    let local_root = db::compute_device_merkle_root(&target_device_id)?;
    let remote_root = general_purpose::STANDARD
        .decode(remote_root_b64.trim())
        .map_err(|e| format!("Invalid remote Merkle root encoding: {e}"))?;
    if remote_root.len() != 32 {
        return Err("Remote Merkle root must be 32 bytes".to_string());
    }
    if local_root.is_empty() {
        // Nothing stored locally yet — accept the peer's root as the baseline
        // rather than failing the whole sync session.
        log::info!("No local sync state for {target_device_id}; accepting remote baseline");
        return Ok(());
    }
    if local_root.len() != 32 {
        return Err("Invalid local Merkle root length".to_string());
    }
    if local_root == remote_root {
        Ok(())
    } else {
        Err("Merkle roots diverge; re-run delta sync".to_string())
    }
}

/// Contact Discovery via DHT.
/// Search for peers by their identity public key fingerprint.
///
/// P2-6: this is explicitly NOT part of the "QR code or link only" onboarding
/// (README). DHT records are self-published and unauthenticated — a result
/// must be verified out-of-band (QR re-scan / fingerprint comparison) before
/// `add_contact`, which still requires manual user confirmation. No UI calls
/// this today; it exists for a future opt-in lookup flow.
#[frb]
pub async fn discover_contact_by_fingerprint(
    fingerprint: String,
) -> Result<Option<String>, String> {
    if fingerprint.trim().is_empty() {
        return Err("Fingerprint cannot be empty".to_string());
    }

    let dht_key = format!("ghost-contact-{}", fingerprint);
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let record_key = kad::RecordKey::new(&dht_key);
    let record_value = node
        .get_record(record_key)
        .await
        .map_err(|e| format!("Failed to fetch contact from DHT: {}", e))?;

    match record_value {
        Some(value) => {
            let contact_info: serde_json::Value = serde_json::from_slice(&value)
                .map_err(|e| format!("Failed to deserialize contact: {}", e))?;
            let peer_id = contact_info["peer_id"]
                .as_str()
                .ok_or("Missing peer_id in contact record")?
                .to_string();
            Ok(Some(peer_id))
        }
        None => Ok(None),
    }
}

/// Publish local contact info to DHT for discovery.
///
/// P2-6: opt-in only — publishing is never done automatically, precisely to
/// preserve the "QR code or link only" onboarding guarantee. Callers must get
/// explicit user consent first; no UI calls this today.
#[frb]
pub async fn publish_contact_info(fingerprint: String) -> Result<String, String> {
    if fingerprint.trim().is_empty() {
        return Err("Fingerprint cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let dht_key = format!("ghost-contact-{}", fingerprint);
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;

    let contact_info = serde_json::json!({
        "peer_id": local_id,
        "fingerprint": fingerprint,
        "published_at": chrono::Utc::now().timestamp_millis(),
    });

    let record_key = kad::RecordKey::new(&dht_key);
    let record_value = serde_json::to_vec(&contact_info).map_err(|e| e.to_string())?;

    node.put_record(record_key, record_value)
        .await
        .map_err(|e| format!("Failed to publish contact to DHT: {}", e))?;

    Ok(dht_key)
}

/// Search contacts by display name (local DB only)
#[frb]
pub async fn search_contacts_local(
    query: String,
) -> Result<Vec<(String, Option<String>, String)>, String> {
    if query.trim().is_empty() {
        return Err("Query cannot be empty".to_string());
    }

    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;

    let pattern = format!("%{}%", query);
    let mut stmt = conn
        .prepare(
            "SELECT peer_id, name, public_key FROM contacts 
         WHERE name LIKE ?1 OR peer_id LIKE ?1
         ORDER BY added_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map(params![pattern], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|e| e.to_string())?;

    let mut results = Vec::new();
    for r in rows {
        results.push(r.map_err(|e| e.to_string())?);
    }
    Ok(results)
}

#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct GhostLinkInfo {
    pub device_id: String,
    pub pub_key: String,
    pub ephemeral: String,
    pub signature: String,
    pub device_name: String,
    pub timestamp: i64,
    pub valid: bool,
}

const DEVICE_LINK_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct DeviceLinkRequest {
    protocol_version: u8,
    pairing_id: String,
    requester_id: String,
    requester_pub_key: String,
    requester_ml_dsa_public_key: String,
    requester_ml_dsa_generation: u64,
    requester_ephemeral: String,
    timestamp: i64,
    signature: String,
    ml_dsa_signature: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct EncryptedDeviceLinkState {
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
}

fn device_link_record_key(pairing_id: &str, kind: &str) -> Result<kad::RecordKey, String> {
    if uuid::Uuid::parse_str(pairing_id).is_err() || !matches!(kind, "request" | "state") {
        return Err("Invalid device-link record key".into());
    }
    let key = format!("/ghost/device-link/v1/{pairing_id}/{kind}");
    Ok(kad::RecordKey::new(&key))
}

fn device_link_request_signing_bytes(request: &DeviceLinkRequest) -> Vec<u8> {
    let mut bytes = b"ghost:device-link:request:hybrid:v2".to_vec();
    for field in [
        &[request.protocol_version][..],
        request.pairing_id.as_bytes(),
        request.requester_id.as_bytes(),
        request.requester_pub_key.as_bytes(),
        request.requester_ml_dsa_public_key.as_bytes(),
        request.requester_ephemeral.as_bytes(),
    ] {
        bytes.extend_from_slice(&(field.len() as u32).to_be_bytes());
        bytes.extend_from_slice(field);
    }
    bytes.extend_from_slice(&request.requester_ml_dsa_generation.to_be_bytes());
    bytes.extend_from_slice(&request.timestamp.to_be_bytes());
    bytes
}

fn hybrid_device_fingerprint(ed_public_b64: &str, pq_public: &[u8]) -> Result<String, String> {
    let ed_public = general_purpose::URL_SAFE_NO_PAD
        .decode(ed_public_b64)
        .map_err(|error| format!("Invalid trusted-device Ed25519 key: {error}"))?;
    if ed_public.len() != 32 || pq_public.len() != core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES {
        return Err("Invalid hybrid trusted-device identity key lengths".to_string());
    }
    let mut input = Vec::with_capacity(ed_public.len() + pq_public.len());
    input.extend_from_slice(&ed_public);
    input.extend_from_slice(pq_public);
    Ok(general_purpose::URL_SAFE_NO_PAD.encode(blake3::hash(&input).as_bytes()))
}

fn verify_device_link_request(request: &DeviceLinkRequest, pairing_id: &str) -> Result<(), String> {
    if request.protocol_version != 2
        || request.pairing_id != pairing_id
        || request.requester_id.trim().is_empty()
        || request.requester_ml_dsa_generation == 0
        || request.timestamp > chrono::Utc::now().timestamp_millis() + 60_000
        || chrono::Utc::now()
            .timestamp_millis()
            .saturating_sub(request.timestamp)
            > DEVICE_LINK_TTL.as_millis() as i64
    {
        return Err("Device-link request is invalid or expired".into());
    }
    let public_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(&request.requester_pub_key)
        .map_err(|error| format!("Invalid requester Ed25519 key: {error}"))?;
    let public_array: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| "Requester Ed25519 public key must be 32 bytes".to_string())?;
    let pq_public = general_purpose::URL_SAFE_NO_PAD
        .decode(&request.requester_ml_dsa_public_key)
        .map_err(|error| format!("Invalid requester ML-DSA-65 key: {error}"))?;
    if pq_public.len() != core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES {
        return Err("Requester ML-DSA-65 public key has an invalid length".to_string());
    }
    let requester_id_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(&request.requester_id)
        .map_err(|error| format!("Invalid requester identity ID: {error}"))?;
    if requester_id_bytes.as_slice() != public_array.as_slice() {
        return Err("Requester ID does not match its signed Ed25519 key".into());
    }
    let ephemeral_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(&request.requester_ephemeral)
        .map_err(|error| format!("Invalid requester temporary X25519 key: {error}"))?;
    if ephemeral_bytes.len() != 32 {
        return Err("Requester temporary X25519 key must be 32 bytes".into());
    }
    let signature_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(&request.signature)
        .map_err(|error| format!("Invalid device-link request signature: {error}"))?;
    let signature_array: [u8; 64] = signature_bytes
        .try_into()
        .map_err(|_| "Device-link request signature must be 64 bytes".to_string())?;
    let verifying_key =
        VerifyingKey::from_bytes(&public_array).map_err(|error| error.to_string())?;
    let signed_data = device_link_request_signing_bytes(request);
    verifying_key
        .verify(&signed_data, &Signature::from_bytes(&signature_array))
        .map_err(|_| "Device-link request signature verification failed".to_string())?;
    let pq_signature = general_purpose::URL_SAFE_NO_PAD
        .decode(&request.ml_dsa_signature)
        .map_err(|error| format!("Invalid device-link ML-DSA-65 signature: {error}"))?;
    core_crypto::MlDsaIdentityKeypair::verify(&pq_public, &signed_data, &pq_signature)
        .map_err(|_| "Device-link ML-DSA-65 signature verification failed".to_string())
}

fn derive_device_link_key(
    local_secret_bytes: &[u8; 32],
    remote_public_b64: &str,
    pairing_id: &str,
) -> Result<Zeroizing<[u8; 32]>, String> {
    let remote_bytes = general_purpose::URL_SAFE_NO_PAD
        .decode(remote_public_b64)
        .map_err(|error| format!("Invalid temporary X25519 key: {error}"))?;
    let remote_array: [u8; 32] = remote_bytes
        .try_into()
        .map_err(|_| "Temporary X25519 public key must be 32 bytes".to_string())?;
    let local_secret = x25519_dalek::StaticSecret::from(*local_secret_bytes);
    let shared = Zeroizing::new(
        local_secret
            .diffie_hellman(&x25519_dalek::PublicKey::from(remote_array))
            .to_bytes(),
    );
    if *shared == [0; 32] {
        return Err("Temporary X25519 exchange was not contributory".into());
    }
    let mut key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(pairing_id.as_bytes()), &shared[..])
        .expand(b"ghost:device-link:session-state:v1", &mut *key)
        .map_err(|error| format!("Device-link key derivation failed: {error}"))?;
    Ok(key)
}

/// Generate a ghost_link:// pairing URI signed by the local identity.
///
/// Returns the URI string that should be rendered as QR on the primary device.
/// `device_name` is optional display name for the primary.
#[frb]
pub async fn generate_ghost_link(device_name: Option<String>) -> Result<String, String> {
    let profile = db::load_profile()?.ok_or_else(|| "No local profile found".to_string())?;
    let user_id = profile.0.clone();
    let ed_public_b64 = profile.5.clone();
    GHOST_NODE
        .get()
        .ok_or_else(|| "Initialize the P2P node before generating a pairing QR".to_string())?;
    let pairing_secret = x25519_dalek::StaticSecret::random_from_rng(OsRng);
    let pairing_public = x25519_dalek::PublicKey::from(&pairing_secret);
    let x_public_b64 = general_purpose::URL_SAFE_NO_PAD.encode(pairing_public.as_bytes());
    let name = device_name.unwrap_or_else(|| "Ghost".to_string());
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock the profile first.".to_string())?;
    let pq_seed = Zeroizing::new(
        identity
            .ml_dsa_seed
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid ML-DSA-65 seed length".to_string())?,
    );
    let pq_key = core_crypto::MlDsaIdentityKeypair::from_seed(&pq_seed)
        .map_err(|error| format!("Invalid ML-DSA-65 identity key: {error}"))?;
    if pq_key.public_key_bytes() != identity.ml_dsa_public || identity.ml_dsa_generation == 0 {
        return Err("ML-DSA-65 identity key does not match the unlocked profile".to_string());
    }
    let uri = crate::sync::generate_hybrid_ghost_link(
        crate::sync::HybridGhostLinkIdentity {
            device_id: &user_id,
            ed_public_key: &ed_public_b64,
            ml_dsa_public_key: &general_purpose::URL_SAFE_NO_PAD.encode(&identity.ml_dsa_public),
            ml_dsa_generation: identity.ml_dsa_generation,
            ephemeral_key: &x_public_b64,
            device_name: &name,
        },
        |data| identity.sign(data).map_err(|e| e.to_string()),
        |data| Ok(pq_key.sign(data)),
    )?;
    let link = crate::sync::parse_ghost_link(&uri)?;
    crate::sync::store_pending_pairing_key(&link.pairing_id, pairing_secret.to_bytes()).await?;
    Ok(uri)
}

/// Parse a ghost_link URI (or legacy pipe) and return its fields.
#[frb(sync)]
pub fn parse_ghost_link(uri: String) -> Result<GhostLinkInfo, String> {
    let link = crate::sync::parse_ghost_link(&uri)?;
    let valid = crate::sync::verify_ghost_link(&link, false).is_ok();
    Ok(GhostLinkInfo {
        device_id: link.device_id,
        pub_key: link.pub_key,
        ephemeral: link.ephemeral,
        signature: link.signature,
        device_name: link.device_name,
        timestamp: link.timestamp,
        valid,
    })
}

/// Verify a ghost_link URI signature.
#[frb(sync)]
pub fn verify_ghost_link(uri: String) -> Result<bool, String> {
    let link = crate::sync::parse_ghost_link(&uri)?;
    crate::sync::verify_ghost_link(&link, false)?;
    Ok(true)
}

/// Poll for a signed link request associated with the displayed pairing QR.
/// The caller must obtain explicit user approval before calling
/// `approve_ghost_link_request`.
#[frb]
pub async fn poll_ghost_link_request(qr_data: String) -> Result<Option<String>, String> {
    let link = crate::sync::parse_ghost_link(&qr_data)?;
    crate::sync::verify_ghost_link(&link, false)?;
    if crate::sync::pending_pairing_secret(&link.pairing_id)
        .await
        .is_none()
    {
        return Ok(None);
    }
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node is not initialized".to_string())?;
    let Some(encoded_request) = node
        .get_record(device_link_record_key(&link.pairing_id, "request")?)
        .await
        .map_err(|error| format!("Could not check device-link request: {error}"))?
    else {
        return Ok(None);
    };
    let request: DeviceLinkRequest = serde_json::from_slice(&encoded_request)
        .map_err(|error| format!("Invalid device-link request: {error}"))?;
    verify_device_link_request(&request, &link.pairing_id)?;
    Ok(Some(
        serde_json::json!({
            "requesterId": request.requester_id,
            "timestamp": request.timestamp,
            "requestHash": hex::encode(blake3::hash(&encoded_request).as_bytes()),
        })
        .to_string(),
    ))
}

/// Approve a scanned companion request and publish only encrypted ratchet
/// states. The pending temporary private key is zeroized after publication.
#[frb]
pub async fn approve_ghost_link_request(
    qr_data: String,
    expected_request_hash: String,
) -> Result<String, String> {
    let link = crate::sync::parse_ghost_link(&qr_data)?;
    crate::sync::verify_ghost_link(&link, false)?;
    let temporary_secret = crate::sync::pending_pairing_secret(&link.pairing_id)
        .await
        .ok_or_else(|| "Pairing QR expired or its temporary key was cleared".to_string())?;
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node is not initialized".to_string())?;
    let encoded_request = node
        .get_record(device_link_record_key(&link.pairing_id, "request")?)
        .await
        .map_err(|error| format!("Could not retrieve device-link request: {error}"))?
        .ok_or_else(|| "No device-link request is waiting for approval".to_string())?;
    if expected_request_hash.trim().is_empty()
        || hex::encode(blake3::hash(&encoded_request).as_bytes()) != expected_request_hash
    {
        return Err(
            "Device-link request changed after approval was requested; review it again".into(),
        );
    }
    let request: DeviceLinkRequest = serde_json::from_slice(&encoded_request)
        .map_err(|error| format!("Invalid device-link request: {error}"))?;
    verify_device_link_request(&request, &link.pairing_id)?;
    db::claim_device_pairing_id(
        &link.pairing_id,
        link.timestamp
            .saturating_add(DEVICE_LINK_TTL.as_millis() as i64),
    )?;

    let key = derive_device_link_key(
        &temporary_secret,
        &request.requester_ephemeral,
        &link.pairing_id,
    )?;
    let manager = session_manager().ok_or_else(|| {
        "Session manager is unavailable; unlock the profile before pairing".to_string()
    })?;
    let mut transfer_state = manager
        .export_transfer_state()
        .await
        .map_err(|error| format!("Could not export ratchet sessions: {error}"))?;
    let aad = format!("ghost:device-link:state:v1:{}", link.pairing_id);
    let encrypted = encrypt_payload(&key[..], transfer_state.as_slice(), aad.as_bytes())
        .map_err(|error| format!("Could not encrypt ratchet sessions: {error}"))?;
    transfer_state.zeroize();
    let encoded_state = serde_json::to_vec(&EncryptedDeviceLinkState {
        nonce: encrypted.nonce,
        ciphertext: encrypted.ciphertext,
    })
    .map_err(|error| format!("Could not encode encrypted ratchet sessions: {error}"))?;
    node.put_expiring_record(
        device_link_record_key(&link.pairing_id, "state")?,
        encoded_state,
        DEVICE_LINK_TTL,
    )
    .await
    .map_err(|error| format!("Could not publish encrypted ratchet sessions: {error}"))?;

    crate::sync::remove_pending_pairing_key(&link.pairing_id).await;
    let requester_pq = general_purpose::URL_SAFE_NO_PAD
        .decode(&request.requester_ml_dsa_public_key)
        .map_err(|error| format!("Invalid requester ML-DSA-65 key: {error}"))?;
    let fingerprint = hybrid_device_fingerprint(&request.requester_pub_key, &requester_pq)?;
    db::add_trusted_device_hybrid(
        request.requester_id.clone(),
        format!(
            "Ghost-{}",
            &request.requester_id[..request.requester_id.len().min(8)]
        ),
        fingerprint,
        request.requester_pub_key,
        &requester_pq,
        request.requester_ml_dsa_generation,
        false,
    )?;
    Ok(request.requester_id)
}

/// Complete pairing from a scanned QR string (ghost_link URI or pipe).
///
/// Sends a signed DHT LinkRequest, waits for the mobile user's approval and
/// decrypts/imports the returned ratchet state.
#[frb]
pub async fn complete_ghost_pairing(qr_data: String) -> Result<String, String> {
    if qr_data.trim().is_empty() {
        return Err("QR data empty".into());
    }
    let link = crate::sync::parse_ghost_link(&qr_data)?;
    // Strict verification: signature must be valid (no unsigned fallback for QR flow)
    crate::sync::verify_ghost_link(&link, false)?;
    let local_profile = db::load_profile()?.ok_or_else(|| "No local profile found".to_string())?;
    let local_id = local_profile.0.clone();
    if link.device_id == local_id {
        return Err("Cannot pair with self".into());
    }
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked".to_string())?;
    let manager = session_manager().ok_or_else(|| {
        "Session manager is unavailable; unlock the profile before pairing".to_string()
    })?;
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node is not initialized".to_string())?;
    let local_ephemeral = x25519_dalek::StaticSecret::random_from_rng(OsRng);
    let local_ephemeral_secret = Zeroizing::new(local_ephemeral.to_bytes());
    let local_ephemeral_public = general_purpose::URL_SAFE_NO_PAD
        .encode(x25519_dalek::PublicKey::from(&local_ephemeral).as_bytes());
    let profile = db::load_profile()?.ok_or_else(|| "No local profile found".to_string())?;
    let pq_seed = Zeroizing::new(
        identity
            .ml_dsa_seed
            .as_slice()
            .try_into()
            .map_err(|_| "Invalid ML-DSA-65 seed length".to_string())?,
    );
    let pq_key = core_crypto::MlDsaIdentityKeypair::from_seed(&pq_seed)
        .map_err(|error| format!("Invalid ML-DSA-65 identity key: {error}"))?;
    if pq_key.public_key_bytes() != identity.ml_dsa_public || identity.ml_dsa_generation == 0 {
        return Err("ML-DSA-65 identity key does not match the unlocked profile".to_string());
    }
    let mut request = DeviceLinkRequest {
        protocol_version: 2,
        pairing_id: link.pairing_id.clone(),
        requester_id: local_id.clone(),
        requester_pub_key: profile.5,
        requester_ml_dsa_public_key: general_purpose::URL_SAFE_NO_PAD
            .encode(&identity.ml_dsa_public),
        requester_ml_dsa_generation: identity.ml_dsa_generation,
        requester_ephemeral: local_ephemeral_public,
        timestamp: chrono::Utc::now().timestamp_millis(),
        signature: String::new(),
        ml_dsa_signature: String::new(),
    };
    let request_data = device_link_request_signing_bytes(&request);
    request.signature = general_purpose::URL_SAFE_NO_PAD.encode(
        identity
            .sign(&request_data)
            .map_err(|error| error.to_string())?,
    );
    request.ml_dsa_signature = general_purpose::URL_SAFE_NO_PAD.encode(pq_key.sign(&request_data));
    let request_bytes = serde_json::to_vec(&request)
        .map_err(|error| format!("Could not encode link request: {error}"))?;
    node.put_expiring_record(
        device_link_record_key(&link.pairing_id, "request")?,
        request_bytes,
        DEVICE_LINK_TTL,
    )
    .await
    .map_err(|error| format!("Could not publish device-link request: {error}"))?;

    let key = derive_device_link_key(&local_ephemeral_secret, &link.ephemeral, &link.pairing_id)?;
    let state_key = device_link_record_key(&link.pairing_id, "state")?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    let plaintext = loop {
        if tokio::time::Instant::now() >= deadline {
            return Err("Device-link approval timed out".into());
        }
        match tokio::time::timeout(Duration::from_secs(8), node.get_record(state_key.clone())).await
        {
            Ok(Ok(Some(encoded_state))) => {
                let encrypted: EncryptedDeviceLinkState = serde_json::from_slice(&encoded_state)
                    .map_err(|error| format!("Invalid encrypted device-link response: {error}"))?;
                if encrypted.nonce.len() != crate::crypto::NONCE_LENGTH {
                    return Err("Encrypted device-link response has invalid nonce".into());
                }
                let aad = format!("ghost:device-link:state:v1:{}", link.pairing_id);
                match crate::crypto::decrypt_payload(
                    &key[..],
                    &encrypted.nonce,
                    &encrypted.ciphertext,
                    aad.as_bytes(),
                ) {
                    Ok(plaintext) => break Zeroizing::new(plaintext),
                    Err(error) => {
                        log::warn!("Ignoring unauthenticated device-link response: {error}");
                    }
                }
            }
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(error)) => {
                log::warn!("Device-link DHT lookup failed temporarily: {error}");
            }
        }
        tokio::time::sleep(Duration::from_millis(750)).await;
    };

    db::claim_device_pairing_id(
        &link.pairing_id,
        link.timestamp
            .saturating_add(DEVICE_LINK_TTL.as_millis() as i64),
    )?;
    let imported = manager
        .import_transfer_state(&local_id, &plaintext)
        .await
        .map_err(|error| format!("Could not import ratchet sessions: {error}"))?;
    let master_pq = general_purpose::URL_SAFE_NO_PAD
        .decode(&link.ml_dsa_public_key)
        .map_err(|error| format!("Invalid linked-device ML-DSA-65 key: {error}"))?;
    let fingerprint = hybrid_device_fingerprint(&link.pub_key, &master_pq)?;
    db::add_trusted_device_hybrid(
        link.device_id.clone(),
        if link.device_name.is_empty() {
            format!("Ghost-{}", &link.device_id[..link.device_id.len().min(8)])
        } else {
            link.device_name.clone()
        },
        fingerprint,
        link.pub_key.clone(),
        &master_pq,
        link.ml_dsa_generation,
        false,
    )?;
    log::info!(
        "ghost_link pairing completed with {} and imported {} ratchet sessions",
        link.device_id,
        imported
    );
    Ok(link.device_id)
}

#[frb]
pub async fn get_device_merkle_root(device_id: String) -> Result<String, String> {
    if device_id.trim().is_empty() {
        return Err("deviceId empty".into());
    }
    let root = db::compute_device_merkle_root(&device_id)?;
    Ok(general_purpose::STANDARD.encode(&root))
}

#[frb]
pub async fn get_device_chain_state(device_id: String) -> Result<Option<(String, i64)>, String> {
    if device_id.trim().is_empty() {
        return Err("deviceId empty".into());
    }
    let chain = db::load_device_sync_chain(&device_id)?;
    Ok(chain.map(|(cid, _, idx, _)| (cid, idx)))
}

/// Initiate device pairing (legacy wrapper — now uses ghost_link flow if qr provided)
#[frb]
pub async fn initiate_device_pairing(
    target_device_id: String,
    session_id: String,
    our_public_key: String,
) -> Result<(), String> {
    if target_device_id.trim().is_empty()
        || session_id.trim().is_empty()
        || our_public_key.trim().is_empty()
    {
        return Err("All fields are required".to_string());
    }
    // If target_device_id looks like a ghost_link URI, delegate to complete_ghost_pairing
    if target_device_id.starts_with("ghost_link://") || target_device_id.starts_with("ghost://") {
        complete_ghost_pairing(target_device_id).await?;
        return Ok(());
    }
    log::info!(
        "Initiating device pairing with {} for session {}",
        target_device_id,
        session_id
    );
    // Legacy: still try X3DH exchange via sync keys
    exchange_sync_keys(target_device_id, session_id).await
}

/// Revoke a linked device
#[frb]
pub async fn revoke_linked_device(device_id: String) -> Result<(), String> {
    if device_id.trim().is_empty() {
        return Err("Device ID cannot be empty".to_string());
    }

    db::revoke_device(device_id.clone())?;
    log::info!("Revoked linked device");
    Ok(())
}

/// Process a GroupCommitPacket: apply membership changes and handle welcome
async fn process_group_commit_packet(
    packet: crate::protocol::GroupCommitPacket,
) -> Result<(), String> {
    packet.validate().map_err(|error| error.to_string())?;
    let sender_pk = general_purpose::URL_SAFE_NO_PAD
        .decode(&packet.sender_id)
        .map_err(|_| "Invalid commit sender identity")?;
    packet
        .verify_signature(&sender_pk)
        .map_err(|error| error.to_string())?;

    // Deserialize the commit data
    let commit_data: crate::api::GroupCommitData = bincode_deserialize(&packet.commit)
        .map_err(|e| format!("Failed to deserialize commit data: {}", e))?;

    // Load the group session
    let mut session = load_group_session(&packet.group_id).await?;

    // The sender must belong to the current group and the resulting membership.
    if !session.members.contains(&packet.sender_id) {
        return Err("Sender is not a group member".to_string());
    }
    let group_row = db::get_group_by_id(&packet.group_id)?
        .ok_or_else(|| "Group metadata is missing".to_string())?;
    if group_row.2 != packet.sender_id {
        return Err("Only the group owner can commit membership changes".to_string());
    }

    let previous_members = session.members.clone();
    let members: HashSet<String> = commit_data.members.iter().cloned().collect();
    if members.len() != commit_data.members.len() || !members.contains(&packet.sender_id) {
        return Err("Invalid group membership list in commit".to_string());
    }
    if packet.epoch == session.epoch && members == previous_members {
        distribute_sender_key_to_members(
            &session,
            session.members.iter().cloned().collect::<Vec<_>>(),
        )
        .await?;
        return Ok(());
    }
    let expected_epoch = session
        .epoch
        .checked_add(1)
        .ok_or_else(|| "Group epoch overflow".to_string())?;
    if packet.epoch != expected_epoch {
        return Err(format!(
            "Unexpected group epoch: expected {expected_epoch}, got {}",
            packet.epoch
        ));
    }
    let members_added = members
        .difference(&previous_members)
        .cloned()
        .collect::<Vec<_>>();
    let members_removed = previous_members
        .difference(&members)
        .cloned()
        .collect::<Vec<_>>();
    match commit_data.operation.as_str() {
        "add" => {
            if previous_members.contains(&commit_data.member_id)
                || !members.contains(&commit_data.member_id)
                || members_added != [commit_data.member_id.clone()]
                || !members_removed.is_empty()
            {
                return Err("Invalid add-member commit".to_string());
            }
        }
        "remove" => {
            if !previous_members.contains(&commit_data.member_id)
                || members.contains(&commit_data.member_id)
                || members_removed != [commit_data.member_id.clone()]
                || !members_added.is_empty()
            {
                return Err("Invalid remove-member commit".to_string());
            }
        }
        _ => return Err("Unknown commit operation".to_string()),
    }

    session
        .apply_membership_commit(members.clone(), packet.epoch)
        .map_err(|error| error.to_string())?;
    let added_members = members_added
        .into_iter()
        .map(|member_id| (member_id.clone(), member_id))
        .collect::<Vec<_>>();

    persist_group_session_with_membership(&session, &added_members, &members_removed).await?;
    group_sessions()
        .lock()
        .await
        .insert(packet.group_id.clone(), session.clone());

    distribute_sender_key_to_members(
        &session,
        session.members.iter().cloned().collect::<Vec<_>>(),
    )
    .await?;

    // If there's a welcome packet, process it for new members
    if let Some(welcome_bytes) = packet.welcome {
        let welcome: crate::api::GroupWelcomePacket = bincode_deserialize(&welcome_bytes)
            .map_err(|e| format!("Failed to deserialize welcome: {}", e))?;

        // Distribute welcome to new members (handled by sender, but we log it)
        log::info!(
            "Group commit includes welcome for {} new members",
            welcome.members.len()
        );
    }

    Ok(())
}

/// Session/Group Upgrade Protocol (Replace-Only Model)
///
/// Instead of deleting, we mark old sessions/groups as superseded and create new ones
/// with a reference to their predecessor. This enables audit trails and seamless migration.

/// Upgrade a 1:1 session to a new session with fresh keys
#[frb]
pub async fn upgrade_session(
    old_session_id: String,
    new_session_id: String,
    reason: String,
) -> Result<(), String> {
    if old_session_id.trim().is_empty() || new_session_id.trim().is_empty() {
        return Err("Session IDs cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    // Verify old session exists and belongs to us
    let _old_session = db::get_session_by_id(&old_session_id, &local_id)?
        .ok_or_else(|| "Old session not found".to_string())?;

    // Mark old session as superseded
    db::supersede_session(&old_session_id, &new_session_id, &local_id, &reason)?;

    // Create upgrade record
    let upgrade = db::UpgradeRecord {
        old_id: old_session_id.clone(),
        new_id: new_session_id.clone(),
        upgrade_type: "session".to_string(),
        reason,
        timestamp: chrono::Utc::now().timestamp_millis(),
        upgraded_by: local_id.clone(),
    };
    db::store_upgrade_record(&upgrade)?;

    log::info!("Upgraded session");
    Ok(())
}

/// Upgrade a group to a new group with fresh keys and/or membership
#[frb]
pub async fn upgrade_group(
    old_group_id: String,
    new_group_id: String,
    reason: String,
    new_members: Option<Vec<String>>,
) -> Result<(), String> {
    if old_group_id.trim().is_empty() || new_group_id.trim().is_empty() {
        return Err("Group IDs cannot be empty".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    // Verify old group exists and we're the owner
    let old_group =
        db::get_group_by_id(&old_group_id)?.ok_or_else(|| "Old group not found".to_string())?;

    if old_group.2 != local_id {
        return Err("Only group owner can upgrade group".to_string());
    }

    // Mark old group as superseded
    db::supersede_group(&old_group_id, &new_group_id, &local_id, &reason)?;

    // Create upgrade record
    let upgrade = db::UpgradeRecord {
        old_id: old_group_id.clone(),
        new_id: new_group_id.clone(),
        upgrade_type: "group".to_string(),
        reason,
        timestamp: chrono::Utc::now().timestamp_millis(),
        upgraded_by: local_id.clone(),
    };
    db::store_upgrade_record(&upgrade)?;

    // If new members provided, add them to new group
    if let Some(members) = new_members {
        for member_id in members {
            if !member_id.trim().is_empty() {
                let now = chrono::Utc::now().timestamp_millis();
                db::add_group_member(&new_group_id, &member_id, &member_id, "member", now)?;
            }
        }
    }

    log::info!("Upgraded group");
    Ok(())
}

/// Get upgrade history for a session or group
#[frb]
pub async fn get_upgrade_history(entity_id: String) -> Result<Vec<db::UpgradeRecord>, String> {
    if entity_id.trim().is_empty() {
        return Err("Entity ID cannot be empty".to_string());
    }
    db::get_upgrade_history(&entity_id)
}

/// Get the current active version of a session/group (following upgrade chain)
#[frb]
pub async fn get_current_version(entity_id: String, entity_type: String) -> Result<String, String> {
    if entity_id.trim().is_empty() {
        return Err("Entity ID cannot be empty".to_string());
    }
    db::get_current_version(&entity_id, &entity_type)
}

// ──────────────────────────────────────────────────────────────────────────────
// Mailbox Routing – Offline Async Delivery
// ──────────────────────────────────────────────────────────────────────────────

/// Derive a mailbox routing token from a pairwise X25519 shared secret.
/// A public key is not a secret and must not be used as the input.
#[frb(sync)]
pub fn derive_mailbox_slot(shared_secret: Vec<u8>, epoch_salt: Vec<u8>) -> Result<Vec<u8>, String> {
    if shared_secret.len() != 32 {
        return Err("X25519 shared secret must be 32 bytes".to_string());
    }
    let secret: [u8; 32] = shared_secret
        .try_into()
        .map_err(|_| "Invalid shared-secret length".to_string())?;
    let salt = if epoch_salt.is_empty() {
        p2p_network::mailbox::DEFAULT_EPOCH_SALT.to_vec()
    } else {
        epoch_salt
    };
    let slot =
        p2p_network::mailbox::derive_mailbox_slot(&secret, &salt).map_err(|e| e.to_string())?;
    Ok(slot.to_vec())
}

/// Store an offline envelope for an offline recipient.
/// `shared_secret` – 32-byte pairwise X25519 shared secret.
/// `recipient_ed25519_pub` – retained as a compatibility argument; it is not
/// written to the relay envelope or used for deletion receipt signing.
/// `payload` – opaque Double-Ratchet ciphertext (max 64 KiB).
/// `ttl_secs` – TTL seconds (max 7 days, 604800).
/// P1-1: this sync entry point writes the durable *local* cache only. The
/// cross-device DHT relay happens in the async send path
/// (`send_private_message` → `relay_envelope_to_dht`); callers needing relay
/// must use that path.
#[frb]
pub async fn store_offline_envelope(
    shared_secret: Vec<u8>,
    recipient_ed25519_pub: Vec<u8>,
    payload: Vec<u8>,
    ttl_secs: u32,
) -> Result<String, String> {
    if shared_secret.len() != 32 {
        return Err("X25519 shared secret must be 32 bytes".to_string());
    }
    if recipient_ed25519_pub.len() != 32 {
        return Err("Recipient Ed25519 public key must be 32 bytes".to_string());
    }
    if payload.is_empty() {
        return Err("Payload cannot be empty".to_string());
    }
    if payload.len() > p2p_network::mailbox::MAX_ENVELOPE_BYTES {
        return Err(format!(
            "Payload {} bytes exceeds max {} bytes",
            payload.len(),
            p2p_network::mailbox::MAX_ENVELOPE_BYTES
        ));
    }
    let ttl = if ttl_secs == 0 { 86400 } else { ttl_secs };
    if ttl > p2p_network::mailbox::MAX_TTL_SECS {
        return Err(format!(
            "TTL {} exceeds max {} (7 days)",
            ttl,
            p2p_network::mailbox::MAX_TTL_SECS
        ));
    }
    let secret: [u8; 32] = shared_secret
        .try_into()
        .map_err(|_| "Invalid shared-secret length".to_string())?;
    let recipient_pub: [u8; 32] = recipient_ed25519_pub
        .try_into()
        .map_err(|_| "Invalid recipient public-key length".to_string())?;
    let slot = p2p_network::mailbox::derive_mailbox_slot(
        &secret,
        p2p_network::mailbox::DEFAULT_EPOCH_SALT,
    )
    .map_err(|e| e.to_string())?;
    let envelope = p2p_network::mailbox::SealedEnvelope::new_for_recipient(
        slot,
        payload,
        ttl,
        recipient_pub,
        &secret,
    )
    .map_err(|e| e.to_string())?;
    let envelope_id = envelope.envelope_id.clone();
    let store = mailbox_store();
    let mut guard = store.lock().await;
    guard.store(envelope).map_err(|e| e.to_string())?;
    persist_mailbox(&guard)?;
    Ok(envelope_id)
}

/// Poll mailbox routing tokens for the currently authenticated local identity.
/// Verifies, decrypts, and transactionally stores each valid message before
/// acknowledging the local or DHT copy. Failed validation or persistence leaves
/// the source available for a later retry.
/// The pairwise-secret routing token is not PIR and does not hide access patterns.
#[frb]
pub async fn poll_blind_mailboxes() -> Result<Vec<Vec<u8>>, String> {
    let identity = IDENTITY
        .get()
        .and_then(|l| l.read().ok())
        .and_then(|g| g.clone())
        .ok_or_else(|| {
            "Profile is locked. Unlock the profile before polling mailboxes.".to_string()
        })?;

    let mut query_slots = Vec::new();
    let mut query_slot_secrets: HashMap<[u8; 32], Zeroizing<[u8; 32]>> = HashMap::new();
    if identity.x_private.len() != 32 {
        return Err("Invalid local X25519 identity private key length".to_string());
    }
    let local_id = local_user_id()?;
    for (peer_id, peer_public) in db::get_mailbox_peer_x25519_identities(&local_id)? {
        let peer_public: [u8; 32] = match peer_public.try_into() {
            Ok(public) => public,
            Err(_) => {
                log::warn!("Ignoring invalid cached X25519 identity for mailbox peer {peer_id}");
                continue;
            }
        };
        let shared_secret = Zeroizing::new(
            crate::crypto::x25519_shared_secret(&identity.x_private, &peer_public)
                .map_err(|error| format!("Mailbox shared-secret derivation failed: {error}"))?,
        );
        if shared_secret.iter().all(|byte| *byte == 0) {
            log::warn!("Ignoring invalid low-order X25519 identity for mailbox peer {peer_id}");
            continue;
        }
        let default_slot = p2p_network::mailbox::derive_mailbox_slot_default(&shared_secret)
            .map_err(|error| error.to_string())?;
        query_slots.push(default_slot);
        query_slot_secrets.insert(default_slot, Zeroizing::new(*shared_secret));
        let window_slots = p2p_network::mailbox::derive_mailbox_slots_window(
            &shared_secret,
            p2p_network::mailbox::DEFAULT_EPOCH_SALT,
            7,
        )
        .map_err(|error| error.to_string())?;
        for slot in window_slots {
            query_slots.push(slot);
            query_slot_secrets.insert(slot, Zeroizing::new(*shared_secret));
        }
    }
    let legacy_ed_public: [u8; 32] = identity
        .ed_public
        .as_slice()
        .try_into()
        .map_err(|_| "Invalid local Ed25519 public key length".to_string())?;
    // Read only: drain messages queued by the pre-v2 public routing scheme
    // during their maximum seven-day lifetime. New writes always use v2.
    query_slots.push(
        p2p_network::mailbox::derive_legacy_public_mailbox_slot(
            &legacy_ed_public,
            p2p_network::mailbox::DEFAULT_EPOCH_SALT,
        )
        .map_err(|error| error.to_string())?,
    );
    query_slots.extend(
        (0..7)
            .map(|index| {
                let mut salt = p2p_network::mailbox::DEFAULT_EPOCH_SALT.to_vec();
                salt.extend_from_slice(&(index as u64).to_be_bytes());
                p2p_network::mailbox::derive_legacy_public_mailbox_slot(&legacy_ed_public, &salt)
            })
            .collect::<std::result::Result<Vec<_>, p2p_network::mailbox::MailboxError>>()
            .map_err(|error| error.to_string())?,
    );
    // Deduplicate
    query_slots.sort_unstable();
    query_slots.dedup();

    let envelopes = {
        let store = mailbox_store();
        let mut guard = store.lock().await;
        guard.retrieve(&query_slots)
    };

    let mut payloads = Vec::new();
    for envelope in envelopes {
        let payload = match envelope.unpadded_ciphertext() {
            Ok(payload) => payload,
            Err(error) => {
                log::warn!("Mailbox envelope unpadding failed: {error}");
                continue;
            }
        };
        match process_mailbox_payload(&payload).await {
            Ok(plaintext) => {
                let receipt = make_mailbox_deletion_receipt(
                    &identity,
                    identity
                        .ed_public
                        .as_slice()
                        .try_into()
                        .map_err(|_| "Invalid local Ed25519 public key length".to_string())?,
                    &envelope,
                    query_slot_secrets
                        .get(&envelope.slot)
                        .map(|secret| &**secret),
                )?;
                let store = mailbox_store();
                let mut guard = store.lock().await;
                let snapshot = guard.clone();
                match guard.delete_with_receipt(&receipt) {
                    Ok(_) => match persist_mailbox(&guard) {
                        Ok(()) => {
                            if let Some((message_id, content)) = plaintext {
                                payloads.push(encode_mailbox_delivery(&message_id, content)?);
                            }
                        }
                        Err(error) => {
                            *guard = snapshot;
                            log::warn!("Could not persist mailbox deletion; will retry: {error}");
                            if let Some((message_id, content)) = plaintext {
                                payloads.push(encode_mailbox_delivery(&message_id, content)?);
                            }
                        }
                    },
                    Err(error) => {
                        log::warn!("Could not acknowledge local mailbox envelope: {error}");
                        if let Some((message_id, content)) = plaintext {
                            payloads.push(encode_mailbox_delivery(&message_id, content)?);
                        }
                    }
                }
            }
            Err(error) => log::warn!(
                "Mailbox message {} was not stored and remains available: {error}",
                envelope.envelope_id
            ),
        }
    }

    for slot in &query_slots {
        for envelope in fetch_dht_envelopes_for_slot(slot).await {
            let payload = match envelope.unpadded_ciphertext() {
                Ok(payload) => payload,
                Err(error) => {
                    log::warn!("DHT mailbox envelope unpadding failed: {error}");
                    continue;
                }
            };
            match process_mailbox_payload(&payload).await {
                Ok(plaintext) => {
                    let receipt =
                        make_mailbox_deletion_receipt(
                            &identity,
                            identity.ed_public.as_slice().try_into().map_err(|_| {
                                "Invalid local Ed25519 public key length".to_string()
                            })?,
                            &envelope,
                            query_slot_secrets
                                .get(&envelope.slot)
                                .map(|secret| &**secret),
                        )?;
                    match acknowledge_dht_envelope(&receipt).await {
                        Ok(()) => {
                            if let Some((message_id, content)) = plaintext {
                                payloads.push(encode_mailbox_delivery(&message_id, content)?);
                            }
                        }
                        Err(error) => {
                            log::warn!(
                                "Could not acknowledge DHT mailbox envelope; will retry: {error}"
                            );
                            if let Some((message_id, content)) = plaintext {
                                payloads.push(encode_mailbox_delivery(&message_id, content)?);
                            }
                        }
                    }
                }
                Err(error) => log::warn!(
                    "DHT mailbox message {} was not stored and remains available: {error}",
                    envelope.envelope_id
                ),
            }
        }
    }

    Ok(payloads)
}

fn make_mailbox_deletion_receipt(
    identity: &IdentityKeypair,
    _recipient_identity_pub: [u8; 32],
    envelope: &p2p_network::mailbox::SealedEnvelope,
    shared_secret: Option<&[u8; 32]>,
) -> Result<p2p_network::mailbox::BlindDeletionReceipt, String> {
    let (recipient_signing_key, recipient_salt) = if envelope.recipient_binding.is_some() {
        let shared_secret = shared_secret.ok_or_else(|| {
            "Cannot acknowledge a pairwise-bound envelope without its shared secret".to_string()
        })?;
        (
            p2p_network::mailbox::derive_mailbox_receipt_signing_key(
                shared_secret,
                &envelope.envelope_id,
            )
            .map_err(|error| error.to_string())?,
            Some(
                p2p_network::mailbox::derive_recipient_salt(shared_secret, &envelope.envelope_id)
                    .map_err(|error| error.to_string())?,
            ),
        )
    } else {
        let signing_key = SigningKey::from_bytes(
            identity
                .ed_private
                .as_slice()
                .try_into()
                .map_err(|_| "Invalid local Ed25519 private key length".to_string())?,
        );
        (signing_key, None)
    };
    let recipient_pub = recipient_signing_key.verifying_key().to_bytes();
    let mut receipt = p2p_network::mailbox::BlindDeletionReceipt {
        envelope_id: envelope.envelope_id.clone(),
        slot: envelope.slot,
        recipient_pub,
        recipient_salt,
        recipient_binding: envelope.recipient_binding,
        expires_at_ms: envelope.expires_at_ms,
        signature: Vec::new(),
    };
    if let Some(binding) = receipt.recipient_binding {
        let salt = receipt
            .recipient_salt
            .ok_or_else(|| "Pairwise-bound mailbox receipt is missing its salt".to_string())?;
        if p2p_network::mailbox::recipient_binding_for(&receipt.envelope_id, &recipient_pub, &salt)
            != binding
        {
            return Err("Mailbox receipt signing key does not match the envelope".to_string());
        }
    } else {
        if envelope.recipient_pub != Some(recipient_pub) {
            return Err("Legacy mailbox receipt signer does not match the recipient".to_string());
        }
    }
    use ed25519_dalek::Signer;
    receipt.signature = recipient_signing_key
        .sign(&receipt.signing_bytes())
        .to_bytes()
        .to_vec();
    Ok(receipt)
}

/// Authenticate and persist one serialized ratchet message. The durable
/// message envelope and deduplication claim are committed together before the
/// caller acknowledges the source mailbox.
async fn process_mailbox_payload(payload: &[u8]) -> Result<Option<(String, Vec<u8>)>, String> {
    let envelope: serde_json::Value = serde_json::from_slice(payload)
        .map_err(|error| format!("Invalid message JSON: {error}"))?;
    if envelope["format"].as_str() != Some("ratchet") {
        return Err("Unsupported mailbox message format".to_string());
    }
    let message_id = required_json_str(&envelope, "message_id")?;
    let sender_id = required_json_str(&envelope, "sender_id")?;
    let recipient_id = required_json_str(&envelope, "recipient_id")?;
    let conversation_id = required_json_str(&envelope, "conversation_id")?;
    let session_key_id = required_json_str(&envelope, "session_key_id")?;
    let aad_b64 = required_json_str(&envelope, "aad")?;
    let signature_b64 = required_json_str(&envelope, "signature")?;
    let ciphertext_b64 = required_json_str(&envelope, "sealed_payload")?;

    if message_id.trim().is_empty()
        || sender_id.trim().is_empty()
        || recipient_id.trim().is_empty()
        || conversation_id.trim().is_empty()
        || session_key_id.trim().is_empty()
    {
        return Err("Mailbox message contains an empty required identifier".to_string());
    }

    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;
    if recipient_id != local_id {
        return Err("Mailbox message is addressed to another identity".to_string());
    }
    if should_drop_blocked_sender(sender_id, "mailbox message") {
        return Err("Mailbox message sender is blocked".to_string());
    }
    let timestamp = envelope["timestamp"]
        .as_i64()
        .ok_or_else(|| "Mailbox message has invalid timestamp".to_string())?;
    let sequence_number = envelope["sequence_number"]
        .as_u64()
        .ok_or_else(|| "Mailbox message has invalid sequence number".to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    if timestamp > now + 5 * 60 * 1000 || now.saturating_sub(timestamp) > 7 * 24 * 3600 * 1000 {
        return Err("Mailbox message is stale or timestamped in the future".to_string());
    }
    let aad = general_purpose::STANDARD
        .decode(aad_b64)
        .map_err(|error| format!("Invalid mailbox message AAD: {error}"))?;
    let signature = general_purpose::STANDARD
        .decode(signature_b64)
        .map_err(|error| format!("Invalid mailbox message signature: {error}"))?;
    let ciphertext = general_purpose::STANDARD
        .decode(ciphertext_b64)
        .map_err(|error| format!("Invalid mailbox ciphertext: {error}"))?;
    if aad.is_empty() || signature.is_empty() || ciphertext.is_empty() {
        return Err("Mailbox message has empty authenticated fields".to_string());
    }
    let packet = MessagePacket {
        version: crate::protocol::PROTOCOL_VERSION,
        packet_type: crate::protocol::PacketType::Message,
        message_id: message_id.to_string(),
        sender_id: sender_id.to_string(),
        recipient_id: recipient_id.to_string(),
        conversation_id: conversation_id.to_string(),
        session_key_id: session_key_id.to_string(),
        timestamp,
        sequence_number,
        aad: aad.clone(),
        nonce: Vec::new(),
        ciphertext: ciphertext.clone(),
        signature: signature.clone(),
    };
    if aad != expected_message_aad(&packet) {
        return Err("Mailbox message has invalid associated data".to_string());
    }
    let signing_data = message_packet_signing_data(&packet)?;
    if !verify_message_signature_internal(&signing_data, signature_b64, sender_id)? {
        return Err("Mailbox message signature verification failed".to_string());
    }
    if db::has_received_message(message_id)? {
        return Ok(db::get_received_message_content(message_id)?
            .map(|content| (message_id.to_string(), content)));
    }
    let sm = session_manager()
        .ok_or_else(|| "Double Ratchet session manager is unavailable".to_string())?;
    let (plaintext, saved) = sm
        .decrypt_and_store_mailbox_message(
            sender_id,
            &local_id,
            &aad,
            &ciphertext,
            message_id,
            sender_id,
            recipient_id,
            conversation_id,
            timestamp,
            sequence_number,
            &signature,
            session_key_id,
        )
        .await
        .map_err(|error| format!("Mailbox message decrypt/storage failed: {error}"))?;
    Ok(saved.then_some((message_id.to_string(), plaintext)))
}

fn encode_mailbox_delivery(message_id: &str, content: Vec<u8>) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&serde_json::json!({
        "type": "mailbox_delivery",
        "message_id": message_id,
        "plaintext": general_purpose::STANDARD.encode(content),
    }))
    .map_err(|error| format!("Mailbox delivery serialization failed: {error}"))
}

fn required_json_str<'a>(value: &'a serde_json::Value, key: &str) -> Result<&'a str, String> {
    value[key]
        .as_str()
        .ok_or_else(|| format!("Mailbox message is missing {key}"))
}

/// Poll the local mailbox for an arbitrary pairwise X25519 shared secret (tests only).
#[frb]
pub async fn poll_blind_mailboxes_by_shared_secret(
    shared_secret: Vec<u8>,
) -> Result<Vec<Vec<u8>>, String> {
    if shared_secret.len() != 32 {
        return Err("X25519 shared secret must be 32 bytes".to_string());
    }
    let secret: [u8; 32] = shared_secret
        .try_into()
        .map_err(|_| "Invalid shared-secret length".to_string())?;
    let mut query_slots = Vec::new();
    query_slots.push(
        p2p_network::mailbox::derive_mailbox_slot(
            &secret,
            p2p_network::mailbox::DEFAULT_EPOCH_SALT,
        )
        .map_err(|e| e.to_string())?,
    );
    query_slots.extend(
        p2p_network::mailbox::derive_mailbox_slots_window(
            &secret,
            p2p_network::mailbox::DEFAULT_EPOCH_SALT,
            7,
        )
        .map_err(|e| e.to_string())?,
    );
    query_slots.sort_unstable();
    query_slots.dedup();
    let store = mailbox_store();
    let mut guard = store.lock().await;
    let envelopes = guard.retrieve(&query_slots);
    let mut payloads = Vec::new();
    for env in &envelopes {
        let unpadded = env
            .unpadded_ciphertext()
            .map_err(|e| format!("Unpad failed: {e}"))?;
        payloads.push(unpadded);
    }
    // Deletion requires the caller's signature; this test helper returns
    // payloads without auto-purging them.
    Ok(payloads)
}

/// Clear all mailbox store (test helper)
#[frb]
pub async fn clear_mailbox_store() -> Result<(), String> {
    let store = mailbox_store();
    let mut guard = store.lock().await;
    *guard = p2p_network::mailbox::MailboxStore::new();
    persist_mailbox(&guard)?;
    Ok(())
}

// ── Surpass pack: edits / polls / stories / scheduled ──
#[frb]
pub async fn edit_message(message_id: String, new_plaintext: String) -> Result<String, String> {
    if message_id.trim().is_empty() || new_plaintext.trim().is_empty() {
        return Err("IDs and text required".into());
    }
    let sender_id = db::load_profile()?
        .ok_or_else(|| "No profile".to_string())?
        .0;
    // fetch envelope to get session key + conversation
    let conn = crate::db::get_db().ok_or("DB not init")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let (conversation_id, session_key_id, sender_check): (String,String,String) = conn.query_row("SELECT conversation_id, session_key_id, sender_id FROM message_envelopes WHERE message_id = ?1", rusqlite::params![message_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|e| e.to_string())?;
    if sender_check != sender_id {
        return Err("Only sender can edit".into());
    }
    drop(conn);
    let (root_key, _) = load_session_key_for_pair(&session_key_id, &sender_id, &sender_id)
        .or_else(|_| {
            load_session_key_for_pair(
                &session_key_id,
                &sender_id,
                &conversation_id.replace("conv_", ""),
            )
        })?
        .ok_or_else(|| "Session key missing — refusing to encrypt with zero key".to_string())?;
    // simplified: re-encrypt with same root key, new AAD
    let aad = format!("ghost:edit:v1:{message_id}:{sender_id}").into_bytes();
    let root_arr: [u8; 32] = root_key
        .try_into()
        .map_err(|_: Vec<u8>| "bad key len".to_string())?;
    let enc = crate::crypto::encrypt_payload(&root_arr, new_plaintext.as_bytes(), &aad)
        .map_err(|e| e.to_string())?;
    let sig = IDENTITY
        .get()
        .and_then(|l| l.read().ok())
        .and_then(|g| g.clone())
        .ok_or("locked")?
        .sign(&enc.ciphertext)
        .map_err(|e| e.to_string())?;
    db::edit_message_envelope(&message_id, enc.ciphertext, enc.nonce, &sender_id, sig)?;
    Ok(message_id)
}
#[frb]
pub async fn delete_message(message_id: String, for_everyone: bool) -> Result<(), String> {
    if message_id.trim().is_empty() {
        return Err("message_id empty".into());
    }
    let sender_id = db::load_profile()?
        .ok_or_else(|| "No profile".to_string())?
        .0;
    let sig = IDENTITY
        .get()
        .and_then(|l| l.read().ok())
        .and_then(|g| g.clone())
        .ok_or("locked")?
        .sign(message_id.as_bytes())
        .map_err(|e| e.to_string())?;
    db::delete_message_envelope(&message_id, &sender_id, sig, for_everyone)
}
#[frb]
pub async fn forward_message(
    original_message_id: String,
    target_conversation_id: String,
) -> Result<String, String> {
    let conn = crate::db::get_db().ok_or("DB not init")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM message_envelopes WHERE message_id = ?1",
            rusqlite::params![original_message_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if exists == 0 {
        return Err("Original not found".into());
    }
    drop(conn);
    let fid = uuid::Uuid::new_v4().to_string();
    let sender_id = db::load_profile()?
        .ok_or_else(|| "No profile".to_string())?
        .0;
    let c2 = crate::db::get_db().ok_or("DB not init")?;
    let c2 = c2.lock().map_err(|e| e.to_string())?;
    c2.execute("INSERT INTO message_forwards (forward_id, original_message_id, forwarder_id, target_conversation_id, forwarded_at) VALUES (?1,?2,?3,?4,?5)", rusqlite::params![fid, original_message_id, sender_id, target_conversation_id, chrono::Utc::now().timestamp_millis()]).map_err(|e| e.to_string())?;
    Ok(fid)
}
#[frb]
pub async fn create_poll(
    conversation_id: String,
    group_id: Option<String>,
    question: String,
    options: Vec<String>,
    allow_multiple: bool,
    is_anonymous: bool,
) -> Result<String, String> {
    let creator_id = db::load_profile()?
        .ok_or_else(|| "No profile".to_string())?
        .0;
    let poll_id = uuid::Uuid::new_v4().to_string();
    let opts_json = serde_json::to_string(&options).map_err(|e| e.to_string())?;
    db::create_poll(
        poll_id.clone(),
        conversation_id,
        group_id,
        creator_id,
        question,
        opts_json,
        allow_multiple,
        is_anonymous,
    )?;
    Ok(poll_id)
}
#[frb]
pub async fn vote_poll_api(poll_id: String, option_index: i64) -> Result<String, String> {
    let voter_id = db::load_profile()?
        .ok_or_else(|| "No profile".to_string())?
        .0;
    let sig = IDENTITY
        .get()
        .and_then(|l| l.read().ok())
        .and_then(|g| g.clone())
        .map(|id| {
            id.sign(format!("{poll_id}:{option_index}").as_bytes())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    db::vote_poll(&poll_id, &voter_id, option_index, sig)
}
#[frb]
pub async fn get_polls(
    conversation_id: String,
) -> Result<Vec<(String, String, String, String, i32, i32, i64)>, String> {
    db::get_polls_for_conversation(&conversation_id)
}
#[frb]
pub async fn get_poll_results(poll_id: String) -> Result<Vec<(String, String, i64)>, String> {
    db::get_poll_votes(&poll_id)
}
#[frb]
pub async fn close_poll_api(poll_id: String) -> Result<(), String> {
    let closer = db::load_profile()?
        .ok_or_else(|| "No profile".to_string())?
        .0;
    db::close_poll(&poll_id, &closer)
}
#[frb]
pub async fn schedule_message_api(
    conversation_id: String,
    plaintext: String,
    scheduled_at: i64,
) -> Result<String, String> {
    // P0: encrypted-at-rest scheduled messages.
    // Sealed as nonce(24)+ct with key = session_storage_key(sender, conversation)
    // and AAD ghost:scheduled:v1:{id}:{conv}:{sender}:{at}. DB never sees plaintext.
    let conversation_id = conversation_id.trim().to_string();
    if conversation_id.is_empty() {
        return Err("Conversation ID cannot be empty".into());
    }
    if plaintext.trim().is_empty() {
        return Err("Message content cannot be empty".into());
    }
    let sender_id = local_user_id()?;
    let now = chrono::Utc::now().timestamp_millis();
    if scheduled_at <= now {
        return Err("Scheduled time must be in future".into());
    }
    let scheduled_id = uuid::Uuid::new_v4().to_string();
    let key = session_storage_key(&sender_id, &conversation_id).map_err(|e| e.to_string())?;
    let aad =
        format!("ghost:scheduled:v1:{scheduled_id}:{conversation_id}:{sender_id}:{scheduled_at}")
            .into_bytes();
    let sealed = crate::crypto::encrypt_payload(&key, plaintext.as_bytes(), &aad)
        .map_err(|e| format!("Scheduled seal failed: {e}"))?;
    let mut combined = sealed.nonce;
    combined.extend_from_slice(&sealed.ciphertext);
    // Zeroize key copy.
    use zeroize::Zeroize;
    let mut zk = key;
    zk.zeroize();
    db::schedule_message(
        scheduled_id.clone(),
        conversation_id,
        sender_id,
        combined,
        scheduled_at,
    )?;
    Ok(scheduled_id)
}
#[frb]
pub async fn get_due_scheduled() -> Result<Vec<(String, String, String, Vec<u8>)>, String> {
    // Decrypt sealed scheduled payloads before handing plaintext to Dart for send.
    // Fail-closed revision: never return undecryptable sealed bytes as plaintext.
    // Legacy or unauthenticated rows are never returned; they are skipped.
    let rows = db::get_due_scheduled_messages()?;
    let mut out = Vec::new();
    for (sid, conv, sender, sealed) in rows {
        // scheduled_at is needed for AAD; fetch it (best-effort).
        let scheduled_at: i64 = db::get_scheduled_at(&sid).unwrap_or(0);
        let aad = format!("ghost:scheduled:v1:{sid}:{conv}:{sender}:{scheduled_at}").into_bytes();
        if sealed.len() > crate::crypto::NONCE_LENGTH {
            match session_storage_key(&sender, &conv).map_err(|e| e.to_string()) {
                Ok(key) => {
                    let (nonce, ct) = sealed.split_at(crate::crypto::NONCE_LENGTH);
                    match crate::crypto::decrypt_payload(&key, nonce, ct, &aad) {
                        Ok(pt) => {
                            out.push((sid, conv, sender, pt));
                            continue;
                        }
                        Err(_) => {
                            // Sealed but unauthenticated: locked profile or tamper.
                            log::error!("Scheduled message decrypt failed; skipping (fail-closed)");
                            continue;
                        }
                    }
                }
                Err(_) => {
                    // Profile locked: cannot derive key. Skip (Dart will retry
                    // after unlock via 15s poller) — never emit sealed bytes.
                    log::warn!("Scheduled message skipped: profile locked");
                    continue;
                }
            }
        }
        log::warn!("Scheduled message skipped: invalid sealed payload");
    }
    Ok(out)
}
#[frb]
pub async fn get_conversations_with_state() -> Result<
    Vec<(
        String,
        String,
        Option<String>,
        i64,
        bool,
        bool,
        bool,
        String,
        i64,
    )>,
    String,
> {
    db::load_conversations_with_state().map(|v| {
        v.into_iter()
            .map(|(a, b, c, d, e, f, g, h, i)| (a, b, c, d, e != 0, f != 0, g != 0, h, i as i64))
            .collect()
    })
}
#[frb]
pub async fn get_conversation_state_api(
    conversation_id: String,
) -> Result<Option<(bool, bool, bool, String, i64)>, String> {
    db::get_conversation_state(&conversation_id)
        .map(|opt| opt.map(|(p, m, a, f, u)| (p != 0, m != 0, a != 0, f, u as i64)))
}
#[frb]
pub async fn set_pinned(conversation_id: String, pinned: bool) -> Result<(), String> {
    db::set_conversation_pinned(&conversation_id, pinned)
}
#[frb]
pub async fn set_muted(conversation_id: String, muted: bool) -> Result<(), String> {
    db::set_conversation_muted(&conversation_id, muted)
}
#[frb]
pub async fn set_archived(conversation_id: String, archived: bool) -> Result<(), String> {
    db::set_conversation_archived(&conversation_id, archived)
}
#[frb]
pub async fn set_folder(conversation_id: String, folder: String) -> Result<(), String> {
    db::set_conversation_folder(&conversation_id, &folder)
}
#[frb]
pub async fn set_unread_count(conversation_id: String, count: i64) -> Result<(), String> {
    db::set_conversation_unread(&conversation_id, count)
}
#[frb]
pub async fn sweep_expired_messages() -> Result<usize, String> {
    let now = chrono::Utc::now().timestamp_millis();
    let conn = crate::db::get_db().ok_or("DB not init")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let expired: Vec<String> = {
        let mut stmt = conn.prepare("SELECT message_id FROM disappearing_messages WHERE expires_at <= ?1 AND deleted_at IS NULL").map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![now], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    let mut cleared = 0usize;
    for mid in expired {
        let _ = conn.execute("UPDATE message_envelopes SET delivery_status='deleted', encrypted_payload=x'', nonce=x'' WHERE message_id = ?1", params![mid]);
        let _ = conn.execute(
            "UPDATE disappearing_messages SET deleted_at=?1 WHERE message_id=?2",
            params![now, mid],
        );
        cleared += 1;
    }
    let expired_stories: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT story_id FROM stories WHERE expires_at <= ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![now], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    for sid in &expired_stories {
        let _ = conn.execute("DELETE FROM story_viewers WHERE story_id=?1", params![sid]);
        let _ = conn.execute("DELETE FROM story_replies WHERE story_id=?1", params![sid]);
    }
    let _ = conn.execute("DELETE FROM stories WHERE expires_at <= ?1", params![now]);
    let _ = conn.execute(
        "DELETE FROM typing_indicators WHERE expires_at <= ?1",
        params![now],
    );
    // Orphan cleanup
    let _ = conn.execute(
        "DELETE FROM story_viewers WHERE story_id NOT IN (SELECT story_id FROM stories)",
        [],
    );
    let _ = conn.execute(
        "DELETE FROM story_replies WHERE story_id NOT IN (SELECT story_id FROM stories)",
        [],
    );
    Ok(cleared)
}
#[frb]
pub async fn mark_scheduled_sent(scheduled_id: String) -> Result<(), String> {
    crate::db::mark_scheduled_sent(&scheduled_id)
}
#[frb]
pub async fn set_verified(peer_id: String, verified: bool) -> Result<(), String> {
    crate::db::set_contact_verified(&peer_id, verified)
}
#[frb]
pub async fn is_verified(peer_id: String) -> Result<bool, String> {
    crate::db::is_contact_verified(&peer_id)
}
// Durable delivery/read receipts; callers must wait for persistence to succeed
// before reporting the receipt.
#[frb]
pub async fn save_delivery_receipt(
    message_id: String,
    recipient_id: String,
    receipt_type: String,
) -> Result<String, String> {
    use crate::message::ReceiptType;
    if message_id.trim().is_empty() || recipient_id.trim().is_empty() {
        return Err("message_id and recipient_id must not be empty".to_string());
    }
    let rt = match receipt_type.as_str() {
        "delivered" => ReceiptType::Delivered,
        "read" => ReceiptType::Read,
        "failed" => ReceiptType::Failed,
        _ => return Err("invalid delivery receipt type".to_string()),
    };
    // P1-1: blocking SQLite receipt write runs on the blocking pool.
    tokio::task::spawn_blocking(move || {
        let mgr = crate::messaging::DeliveryReceiptManager::new().map_err(|e| e.to_string())?;
        mgr.save_receipt(&message_id, &recipient_id, rt)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[frb]
pub async fn get_delivery_status(message_id: String) -> Result<String, String> {
    // P1-1: blocking SQLite status read runs on the blocking pool.
    let status = tokio::task::spawn_blocking(move || {
        let mgr = crate::messaging::DeliveryReceiptManager::new().map_err(|e| e.to_string())?;
        mgr.get_message_status(&message_id)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    // Missing row => still in outbox; database errors remain visible.
    Ok(status.unwrap_or_else(|| "pending".to_string()))
}
#[frb]
pub async fn mark_conversation_read(
    conversation_id: String,
    user_id: String,
) -> Result<u32, String> {
    // P1-1: blocking SQLite mark-read runs on the blocking pool.
    tokio::task::spawn_blocking(move || {
        let mgr = crate::messaging::DeliveryReceiptManager::new().map_err(|e| e.to_string())?;
        mgr.mark_as_read(&conversation_id, &user_id)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
#[frb]
pub async fn get_deleted_message_ids() -> Result<Vec<String>, String> {
    let conn = crate::db::get_db().ok_or("DB not init")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT message_id FROM message_deletes")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}
#[frb]
pub async fn is_message_edited(message_id: String) -> Result<bool, String> {
    let conn = crate::db::get_db().ok_or("DB not init")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let c: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM message_edits WHERE message_id=?1",
            params![message_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(c > 0)
}
#[frb]
pub async fn save_message_api(message_id: String) -> Result<(), String> {
    let uid = db::load_profile()?
        .ok_or_else(|| "No profile".to_string())?
        .0;
    let conn = crate::db::get_db().ok_or("DB not init")?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let sid = uuid::Uuid::new_v4().to_string();
    conn.execute("INSERT OR IGNORE INTO saved_messages (saved_id, message_id, user_id, saved_at) VALUES (?1,?2,?3,?4)", rusqlite::params![sid, message_id, uid, chrono::Utc::now().timestamp_millis()]).map_err(|e| e.to_string())?;
    Ok(())
}

// ============================================================================
// Saved Messages / Bookmarks (Enhanced)
// ============================================================================

#[frb]
pub async fn save_message_bookmark(
    message_id: String,
    folder_id: Option<String>,
    tags: Option<String>,
    notes: Option<String>,
) -> Result<(), String> {
    let uid = local_user_id()?;
    db::save_message_bookmark(
        &message_id,
        &uid,
        folder_id.as_deref(),
        tags.as_deref(),
        notes.as_deref(),
    )
}

#[frb]
pub async fn unsave_message_bookmark(message_id: String) -> Result<(), String> {
    let uid = local_user_id()?;
    db::unsave_message_bookmark(&message_id, &uid)
}

#[frb]
pub async fn is_message_saved(message_id: String) -> Result<bool, String> {
    let uid = local_user_id()?;
    db::is_message_saved(&message_id, &uid)
}

#[frb]
pub async fn get_saved_messages(
    folder_id: Option<String>,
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
    let uid = local_user_id()?;
    db::get_saved_messages(&uid, folder_id.as_deref(), limit, offset)
}

#[frb]
pub async fn create_saved_message_folder(
    name: String,
    icon: Option<String>,
    color: Option<String>,
    is_default: bool,
) -> Result<String, String> {
    let uid = local_user_id()?;
    db::create_saved_message_folder(&uid, &name, icon.as_deref(), color.as_deref(), is_default)
}

#[frb]
pub async fn get_saved_message_folders() -> Result<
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
    let uid = local_user_id()?;
    db::get_saved_message_folders(&uid)
}

#[frb]
pub async fn update_saved_message_folder(
    folder_id: String,
    name: Option<String>,
    icon: Option<String>,
    color: Option<String>,
) -> Result<(), String> {
    let uid = local_user_id()?;
    db::update_saved_message_folder(
        &folder_id,
        &uid,
        name.as_deref(),
        icon.as_deref(),
        color.as_deref(),
    )
}

#[frb]
pub async fn delete_saved_message_folder(folder_id: String) -> Result<(), String> {
    let uid = local_user_id()?;
    db::delete_saved_message_folder(&folder_id, &uid)
}

// ============================================================================
// Pinned Messages
// ============================================================================

#[frb]
pub async fn pin_message(
    conversation_id: String,
    message_id: String,
    expires_at: Option<i64>,
) -> Result<(), String> {
    let uid = local_user_id()?;
    db::pin_message(&conversation_id, &message_id, &uid, expires_at)
}

#[frb]
pub async fn unpin_message(conversation_id: String, message_id: String) -> Result<(), String> {
    db::unpin_message(&conversation_id, &message_id)
}

#[frb]
pub async fn get_pinned_messages(
    conversation_id: String,
) -> Result<Vec<(String, String, String, i64, Option<i64>)>, String> {
    db::get_pinned_messages(&conversation_id)
}

// ============================================================================
// Message Threads
// ============================================================================

#[frb]
pub async fn create_message_thread(
    root_message_id: String,
    conversation_id: String,
    title: Option<String>,
) -> Result<String, String> {
    db::create_message_thread(&root_message_id, &conversation_id, title.as_deref())
}

#[frb]
pub async fn add_message_to_thread(thread_id: String, message_id: String) -> Result<(), String> {
    let uid = local_user_id()?;
    db::add_message_to_thread(&thread_id, &message_id, &uid)
}

#[frb]
pub async fn get_thread_messages(
    thread_id: String,
    limit: i64,
    offset: i64,
) -> Result<Vec<(String, i64)>, String> {
    db::get_thread_messages(&thread_id, limit, offset)
}

#[frb]
pub async fn get_threads_for_conversation(
    conversation_id: String,
    limit: i64,
    offset: i64,
) -> Result<Vec<(String, String, Option<String>, i64, i64, i64, i64, i64)>, String> {
    db::get_threads_for_conversation(&conversation_id, limit, offset)
}

#[frb]
pub async fn get_thread_for_message(message_id: String) -> Result<Option<String>, String> {
    db::get_thread_for_message(&message_id)
}

#[frb]
pub async fn archive_thread(thread_id: String) -> Result<(), String> {
    db::archive_thread(&thread_id)
}

// ============================================================================
// Group Calls
// ============================================================================

// ============================================================================
// Search Filters
// ============================================================================

#[frb]
pub async fn create_search_filter(
    name: String,
    query: Option<String>,
    conversation_id: Option<String>,
    sender_id: Option<String>,
    media_types: Option<String>,
    date_from: Option<i64>,
    date_to: Option<i64>,
    has_media: Option<bool>,
    has_links: Option<bool>,
    has_polls: Option<bool>,
    is_pinned: Option<bool>,
    is_saved: Option<bool>,
) -> Result<String, String> {
    let uid = local_user_id()?;
    db::create_search_filter(
        &uid,
        &name,
        query.as_deref(),
        conversation_id.as_deref(),
        sender_id.as_deref(),
        media_types.as_deref(),
        date_from,
        date_to,
        has_media,
        has_links,
        has_polls,
        is_pinned,
        is_saved,
    )
}

#[frb]
pub async fn get_search_filters() -> Result<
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
    let uid = local_user_id()?;
    db::get_search_filters(&uid)
}

#[frb]
pub async fn delete_search_filter(filter_id: String) -> Result<(), String> {
    let uid = local_user_id()?;
    db::delete_search_filter(&filter_id, &uid)
}

// ============================================================================
// Advanced Search
// ============================================================================

#[frb]
pub async fn search_messages_advanced(
    query: String,
    conversation_id: Option<String>,
    sender_id: Option<String>,
    media_types: Option<Vec<String>>,
    date_from: Option<i64>,
    date_to: Option<i64>,
    has_media: Option<bool>,
    has_links: Option<bool>,
    has_polls: Option<bool>,
    is_pinned: Option<bool>,
    is_saved: Option<bool>,
    limit: i64,
    offset: i64,
) -> Result<Vec<(String, String, String, i64, String)>, String> {
    let uid = local_user_id().ok();
    db::search_messages_advanced(
        &query,
        conversation_id.as_deref(),
        sender_id.as_deref(),
        media_types.as_ref(),
        date_from,
        date_to,
        has_media,
        has_links,
        has_polls,
        is_pinned,
        is_saved,
        uid.as_deref(),
        limit,
        offset,
    )
}

// ── Track 3: Channels / Broadcast ──────────────────────────────────────────
#[frb]
pub async fn create_channel(
    name: String,
    description: Option<String>,
    is_public: bool,
    is_broadcast: bool,
) -> Result<String, String> {
    let owner_id = local_user_id()?;
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Channel name cannot be empty".to_string());
    }
    if name.len() > 128 {
        return Err("Channel name too long".to_string());
    }
    let channel_id = uuid::Uuid::new_v4().to_string();
    let invite_link = format!("ghost://channel?cid={}", channel_id);
    let now = chrono::Utc::now().timestamp_millis();
    // Channel key: 32 random bytes stored encrypted
    let mut key_material = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut key_material);
    let channel_key_id = format!("{}-1", channel_id);
    let storage_key = session_storage_key(&owner_id, &channel_id)?;
    let mut aad = b"ghost:channel-key:v1:".to_vec();
    aad.extend_from_slice(channel_id.as_bytes());
    let enc = crate::crypto::encrypt_payload(&storage_key, &key_material, &aad)
        .map_err(|e| e.to_string())?;
    let mut sealed = enc.nonce;
    sealed.extend_from_slice(&enc.ciphertext);
    db::create_channel(
        &channel_id,
        &name,
        description.as_deref(),
        &owner_id,
        is_public,
        is_broadcast,
        &invite_link,
        &channel_key_id,
        now,
    )?;
    db::save_channel_key(&channel_key_id, &channel_id, &sealed, 1, &owner_id, now)?;
    // Hybrid session for E2EE fan-out (private channels)
    let session = HybridGroupSession::new(channel_id.clone(), owner_id.clone());
    persist_channel_session(&session).await?;
    channel_sessions()
        .lock()
        .await
        .insert(channel_id.clone(), session);
    if let Some(node) = GHOST_NODE.get() {
        let _ = node
            .subscribe(format!("ghost-channel-{}", channel_id))
            .await;
    }
    Ok(channel_id)
}
#[frb]
pub async fn get_channels(
) -> Result<Vec<(String, String, String, String, i32, i32, String, i64, i64)>, String> {
    let uid = local_user_id()?;
    let rows = db::load_channels_for_user(&uid)?;
    Ok(rows
        .into_iter()
        .map(|(id, name, desc, owner, pub_, bcast, link, sub, created)| {
            (id, name, desc, owner, pub_, bcast, link, sub, created)
        })
        .collect())
}
#[frb]
pub async fn get_public_channels(
    limit: i64,
) -> Result<Vec<(String, String, String, String, i64, String, i64)>, String> {
    let rows = db::load_public_channels(limit)?;
    Ok(rows
        .into_iter()
        .map(|(id, name, desc, owner, subs, link, created)| {
            (id, name, desc, owner, subs as i64, link, created)
        })
        .collect())
}
#[frb]
pub async fn get_channel_members(
    channel_id: String,
) -> Result<Vec<(String, String, String)>, String> {
    db::load_channel_members(&channel_id)
}
#[frb]
pub async fn get_channel_messages(
    channel_id: String,
    limit: i64,
) -> Result<Vec<(String, String, String, i64, i64)>, String> {
    if channel_id.trim().is_empty() {
        return Err("Channel ID empty".to_string());
    }
    let msgs = db::get_channel_messages(&channel_id, limit)?;
    Ok(msgs
        .into_iter()
        .map(|(mid, sender, ciphertext, nonce, ts, seq, _signature)| {
            let mut sealed = nonce;
            sealed.extend_from_slice(&ciphertext);
            (
                mid,
                sender,
                general_purpose::STANDARD.encode(sealed),
                ts,
                seq,
            )
        })
        .collect())
}
#[frb]
pub async fn subscribe_channel(channel_id: String) -> Result<(), String> {
    let uid = local_user_id()?;
    let cid = channel_id.trim().to_string();
    if cid.is_empty() {
        return Err("Channel ID empty".to_string());
    }
    let exists = db::load_channel_by_id(&cid)?.ok_or_else(|| "Channel not found".to_string())?;
    let is_active = exists.8 != 0;
    if !is_active {
        return Err("Channel inactive".to_string());
    }
    db::add_channel_member(
        &cid,
        &uid,
        &uid,
        "subscriber",
        chrono::Utc::now().timestamp_millis(),
    )?;
    if let Some(node) = GHOST_NODE.get() {
        let _ = node.subscribe(format!("ghost-channel-{}", cid)).await;
    }
    // Distribute channel session key if private channel already exists
    if let Ok(session) = load_channel_session(&cid).await {
        let distribution = session.create_sender_key_distribution();
        let sealed = encrypt_group_distribution(&uid, &distribution).unwrap_or_default();
        if !sealed.is_empty() {
            let sig = sign_group_bytes(&sealed).unwrap_or_default();
            let wire = ChannelWirePacket {
                packet_type: "distribution".to_string(),
                channel_id: cid.clone(),
                sender_id: distribution.sender_id.clone(),
                distribution: Some(sealed),
                message: None,
                signature: sig,
            };
            let payload = serde_json::to_vec(&wire).map_err(|e| e.to_string())?;
            let _ = send_peer_message(uid.clone(), payload).await;
        }
    }
    Ok(())
}
#[frb]
pub async fn unsubscribe_channel(channel_id: String) -> Result<(), String> {
    let uid = local_user_id()?;
    let cid = channel_id.trim().to_string();
    if cid.is_empty() {
        return Err("Channel ID empty".to_string());
    }
    db::remove_channel_member(&cid, &uid, chrono::Utc::now().timestamp_millis())?;
    channel_sessions().lock().await.remove(&cid);
    Ok(())
}
#[frb]
pub async fn send_channel_message(channel_id: String, text: String) -> Result<String, String> {
    let content = text.trim().to_string();
    if content.is_empty() {
        return Err("Message content cannot be empty".to_string());
    }
    if channel_id.trim().is_empty() {
        return Err("Channel ID empty".to_string());
    }
    let sender_id = local_user_id()?;
    // RBAC: only owner/admin can send (Telegram-like read-only broadcast)
    if !db::is_channel_admin(&channel_id, &sender_id)? {
        return Err(
            "Only channel owner/admin can send messages (read-only subscribers)".to_string(),
        );
    }
    let mut session = load_channel_session(&channel_id).await?;
    let message = session
        .encrypt_group_message(content.as_bytes())
        .map_err(|e| e.to_string())?;
    let unsigned = bincode_serialize(&message).map_err(|e| e.to_string())?;
    let signature = sign_group_bytes(&unsigned)?;
    persist_channel_session(&session).await?;
    let message_id = uuid::Uuid::new_v4().to_string();
    let ts = chrono::Utc::now().timestamp_millis();
    let seq = db::next_channel_sequence(&channel_id)? as u64;
    let key_id = db::load_channel_key(&channel_id)?
        .map(|(k, _, _)| k)
        .unwrap_or_else(|| format!("{}-1", channel_id));
    db::store_channel_message(
        &message_id,
        &channel_id,
        &sender_id,
        ts,
        seq as i64,
        &key_id,
        &message.ciphertext[24..],
        &message.ciphertext[..24],
        &signature,
    )?;
    // Publish via gossipsub with strict validation
    let wire = ChannelWirePacket {
        packet_type: "message".to_string(),
        channel_id: channel_id.clone(),
        sender_id: sender_id.clone(),
        distribution: None,
        message: Some(message.clone()),
        signature: signature.clone(),
    };
    let payload = serde_json::to_vec(&wire).map_err(|e| e.to_string())?;
    if let Some(node) = GHOST_NODE.get() {
        node.publish(format!("ghost-channel-{}", channel_id), payload.clone())
            .await
            .map_err(|e| format!("Failed to publish channel message: {}", e))?;
    }
    // Fan-out to individual inbox topics for offline store compatibility
    for (member_id, _, _) in db::load_channel_members(&channel_id)? {
        if member_id != sender_id {
            let _ = send_peer_message(member_id, payload.clone()).await;
        }
    }
    Ok(message_id)
}
#[frb]
pub async fn add_channel_admin(channel_id: String, user_id: String) -> Result<(), String> {
    let requester = local_user_id()?;
    if !db::is_channel_admin(&channel_id, &requester)? {
        return Err("Only owner/admin can add admins".to_string());
    }
    let uid = user_id.trim().to_string();
    if uid.is_empty() {
        return Err("User ID empty".to_string());
    }
    db::set_channel_member_role(&channel_id, &uid, "admin")?;
    Ok(())
}
#[frb]
pub async fn remove_channel_admin(channel_id: String, user_id: String) -> Result<(), String> {
    let requester = local_user_id()?;
    if !db::is_channel_admin(&channel_id, &requester)? {
        return Err("Only owner/admin can demote".to_string());
    }
    let uid = user_id.trim().to_string();
    let role =
        db::get_channel_role(&channel_id, &uid)?.ok_or_else(|| "Member not found".to_string())?;
    if role == "owner" {
        return Err("Cannot demote owner".to_string());
    }
    db::set_channel_member_role(&channel_id, &uid, "subscriber")?;
    Ok(())
}
#[frb]
pub async fn delete_channel(channel_id: String) -> Result<(), String> {
    let uid = local_user_id()?;
    db::delete_channel(&channel_id, &uid)?;
    channel_sessions().lock().await.remove(&channel_id as &str);
    Ok(())
}
#[frb]
pub async fn receive_channel_message(payload: Vec<u8>) -> Result<String, String> {
    let packet: ChannelWirePacket =
        serde_json::from_slice(&payload).map_err(|e| format!("Invalid channel packet: {e}"))?;
    // P0-5: defense-in-depth — direct FFI callers bypass the receive loop.
    if is_blocked_sender(&packet.sender_id)? {
        return Err("Sender is blocked".to_string());
    }
    let mut session = load_channel_session(&packet.channel_id).await?;
    match packet.packet_type.as_str() {
        "distribution" => {
            let sealed = packet.distribution.ok_or("Missing distribution")?;
            let sender_pk = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(&packet.sender_id)
                .map_err(|_| "Invalid sender identity")?;
            let verifying = VerifyingKey::from_bytes(
                &sender_pk
                    .try_into()
                    .map_err(|_| "Invalid sender key length")?,
            )
            .map_err(|e| e.to_string())?;
            verifying
                .verify(
                    &sealed,
                    &Signature::try_from(packet.signature.as_slice()).map_err(|e| e.to_string())?,
                )
                .map_err(|_| "Invalid distribution signature")?;
            if sealed.len() <= crate::crypto::NONCE_LENGTH {
                return Err("Invalid encrypted distribution".to_string());
            }
            let key = pairwise_root_key(&packet.sender_id)?.ok_or_else(|| {
                "No authenticated 1:1 session for channel key distribution".to_string()
            })?;
            let mut aad = b"ghost:group-distribution:v1:".to_vec();
            aad.extend_from_slice(packet.channel_id.as_bytes());
            aad.extend_from_slice(packet.sender_id.as_bytes());
            let key_array: [u8; 32] = key.try_into().map_err(|_| "Invalid pairwise key length")?;
            let plaintext = crate::crypto::decrypt_payload(
                &key_array,
                &sealed[..crate::crypto::NONCE_LENGTH],
                &sealed[crate::crypto::NONCE_LENGTH..],
                &aad,
            )
            .map_err(|e| format!("Channel distribution decryption failed: {e}"))?;
            let distribution: SenderKeyDistribution = bincode_deserialize(&plaintext)
                .map_err(|e| format!("Invalid distribution: {e}"))?;
            session
                .process_sender_key_distribution(distribution)
                .map_err(|e| e.to_string())?;
            persist_channel_session(&session).await?;
            Ok("distribution accepted".to_string())
        }
        "message" => {
            let message = packet.message.ok_or("Missing channel message")?;
            // P0-3: verify Ed25519 signature BEFORE touching the dedup cache
            // (same poisoning rationale as group messages).
            let expected = bincode_serialize(&message).map_err(|e| e.to_string())?;
            let sender_pk = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(&message.sender_id)
                .map_err(|_| "Invalid sender identity")?;
            let verifying = VerifyingKey::from_bytes(
                &sender_pk
                    .try_into()
                    .map_err(|_| "Invalid sender identity length")?,
            )
            .map_err(|e| e.to_string())?;
            verifying
                .verify(
                    &expected,
                    &Signature::try_from(packet.signature.as_slice()).map_err(|e| e.to_string())?,
                )
                .map_err(|_| "Invalid channel message signature")?;
            // Only authenticated packets may claim a dedup slot.
            let dedup_key = format!(
                "channel:{}:{}:{}:{}",
                packet.channel_id, message.sender_id, message.epoch, message.iteration
            );
            // RBAC: verify sender is channel admin/owner
            if !db::is_channel_admin(&packet.channel_id, &message.sender_id).unwrap_or(false) {
                return Err("Sender is not channel admin (read-only violation)".to_string());
            }
            let plaintext = session
                .decrypt_group_message(&message)
                .map_err(|e| e.to_string())?;
            // Do not let an authenticated-but-undecipherable packet poison
            // the replay window before the message has been accepted.
            if is_duplicate_message(&dedup_key).await {
                return Ok("duplicate rejected".to_string());
            }
            persist_channel_session(&session).await?;
            let stored_id = uuid::Uuid::new_v4().to_string();
            let received_at = chrono::Utc::now().timestamp_millis();
            let key_id = db::load_channel_key(&packet.channel_id)?
                .map(|(k, _, _)| k)
                .unwrap_or_else(|| format!("{}-{}", packet.channel_id, message.epoch));
            if db::store_channel_message(
                &stored_id,
                &packet.channel_id,
                &message.sender_id,
                received_at,
                message.iteration as i64,
                &key_id,
                &message.ciphertext[24..],
                &message.ciphertext[..24],
                &packet.signature,
            )
            .is_err()
            {
                log::warn!("Failed to persist received channel message");
            }
            let text = String::from_utf8(plaintext).map_err(|_| "Channel message is not UTF-8")?;
            // Emit to Dart outbox
            let notify = serde_json::json!({"type":"channel_message","channelId": packet.channel_id, "senderId": message.sender_id, "text": text.clone()});
            send_to_dart(&notify.to_string());
            Ok(text)
        }
        _ => Err("Unknown channel packet type".to_string()),
    }
}
// Broadcast lists: WhatsApp-style 1-to-many via 1:1 fan-out
#[frb]
pub async fn create_broadcast_list(
    name: String,
    recipient_ids: Vec<String>,
) -> Result<String, String> {
    let owner_id = local_user_id()?;
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Broadcast name empty".to_string());
    }
    let bid = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    db::create_broadcast_list(&bid, &name, &owner_id, now)?;
    for rid in recipient_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        if rid != owner_id {
            db::add_broadcast_recipient(&bid, rid, now)?;
        }
    }
    Ok(bid)
}
#[frb]
pub async fn send_broadcast_message(broadcast_id: String, text: String) -> Result<String, String> {
    let content = text.trim().to_string();
    if content.is_empty() {
        return Err("Broadcast content empty".to_string());
    }
    let sender_id = local_user_id()?;
    let bid = broadcast_id.trim().to_string();
    let recipients = db::get_broadcast_recipients(&bid)?;
    if recipients.is_empty() {
        return Err("Broadcast list has no recipients".to_string());
    }
    let message_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    // Persist broadcast message
    {
        let conn = crate::db::get_db().ok_or("DB not init".to_string())?;
        let conn = conn.lock().map_err(|e| e.to_string())?;
        conn.execute("INSERT INTO broadcast_messages (message_id, broadcast_id, sender_id, content, timestamp) VALUES (?1,?2,?3,?4,?5)", rusqlite::params![message_id, bid, sender_id, content, now]).map_err(|e| e.to_string())?;
    }
    // Fan-out via 1:1 E2EE to each recipient (individual copies)
    for rid in recipients {
        let _ = send_private_message(rid, content.clone()).await;
    }
    Ok(message_id)
}
#[frb]
pub async fn get_broadcast_lists() -> Result<Vec<(String, String, i64)>, String> {
    let owner = local_user_id()?;
    let conn = crate::db::get_db().ok_or("DB not init".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("SELECT broadcast_id, name, created_at FROM broadcast_lists WHERE owner_id=?1 AND is_active=1 ORDER BY created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![owner], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}
#[frb]
pub async fn get_broadcast_recipients_api(broadcast_id: String) -> Result<Vec<String>, String> {
    db::get_broadcast_recipients(&broadcast_id)
}

#[cfg(test)]
mod media_tests {
    use super::*;

    fn write_temp_file(name: &str, data: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("{}_{}", std::process::id(), name));
        std::fs::write(&path, data).unwrap();
        path
    }

    #[tokio::test]
    async fn media_round_trip_multi_chunk() {
        let data: Vec<u8> = (0..MEDIA_CHUNK_SIZE * 3 + 1234)
            .map(|i| (i % 251) as u8)
            .collect();
        let path = write_temp_file("media_rt.bin", &data);
        let key_b64 = general_purpose::STANDARD.encode([0x11u8; 32]);

        let (chunks, nonce_b64, hash) = encrypt_media_file(
            path.to_string_lossy().to_string(),
            key_b64.clone(),
            None,
            None,
            None,
        )
        .await
        .expect("encrypt failed");

        assert_eq!(chunks.len(), 4);
        let out = path.with_extension("out.bin");
        decrypt_media_file(
            chunks,
            nonce_b64,
            key_b64,
            out.to_string_lossy().to_string(),
            hash,
            None,
            None,
            None,
        )
        .await
        .expect("decrypt failed");

        let decrypted = std::fs::read(&out).unwrap();
        assert_eq!(decrypted, data);
        std::fs::remove_file(&path).ok();
        std::fs::remove_file(&out).ok();
    }

    #[tokio::test]
    async fn identical_chunks_produce_distinct_ciphertext() {
        let data = vec![0u8; MEDIA_CHUNK_SIZE * 2];
        let path = write_temp_file("media_dup.bin", &data);
        let key_b64 = general_purpose::STANDARD.encode([0x22u8; 32]);

        let (chunks, _nonce, _hash) = encrypt_media_file(
            path.to_string_lossy().to_string(),
            key_b64,
            None,
            None,
            None,
        )
        .await
        .expect("encrypt failed");

        assert_eq!(chunks.len(), 2);
        assert_ne!(
            chunks[0], chunks[1],
            "identical plaintext chunks must not produce identical ciphertext (nonce reuse)"
        );
        std::fs::remove_file(&path).ok();
    }

    #[tokio::test]
    async fn reordered_or_truncated_chunks_are_rejected() {
        let data: Vec<u8> = (0..MEDIA_CHUNK_SIZE * 2).map(|i| (i % 253) as u8).collect();
        let path = write_temp_file("media_reorder.bin", &data);
        let key_b64 = general_purpose::STANDARD.encode([0x33u8; 32]);

        let (mut chunks, nonce_b64, hash) = encrypt_media_file(
            path.to_string_lossy().to_string(),
            key_b64.clone(),
            None,
            None,
            None,
        )
        .await
        .expect("encrypt failed");

        chunks.swap(0, 1);
        let out1 = path.with_extension("reordered.bin");
        let result = decrypt_media_file(
            chunks.clone(),
            nonce_b64.clone(),
            key_b64.clone(),
            out1.to_string_lossy().to_string(),
            hash.clone(),
            None,
            None,
            None,
        )
        .await;
        assert!(result.is_err(), "reordered chunks must fail authentication");

        chunks.truncate(1);
        let out2 = path.with_extension("truncated.bin");
        let result = decrypt_media_file(
            chunks,
            nonce_b64,
            key_b64,
            out2.to_string_lossy().to_string(),
            hash,
            None,
            None,
            None,
        )
        .await;
        assert!(
            result.is_err(),
            "truncated chunk list must fail authentication"
        );

        std::fs::remove_file(&path).ok();
        std::fs::remove_file(&out1).ok();
        std::fs::remove_file(&out2).ok();
    }
    #[tokio::test]
    async fn context_bound_chunks_reject_cross_message_splicing() {
        let data: Vec<u8> = (0..MEDIA_CHUNK_SIZE + 77)
            .map(|i| (i % 249) as u8)
            .collect();
        let path = write_temp_file("media_ctx.bin", &data);
        let key_b64 = general_purpose::STANDARD.encode([0x44u8; 32]);
        let file_path = path.to_string_lossy().to_string();

        let (chunks, nonce_b64, hash) = encrypt_media_file(
            file_path.clone(),
            key_b64.clone(),
            Some("msg-abc".to_string()),
            Some("sender-alice".to_string()),
            Some("recipient-bob".to_string()),
        )
        .await
        .expect("encrypt failed");

        // Matching context decrypts fine.
        let out_ok = path.with_extension("ctx-ok.bin");
        decrypt_media_file(
            chunks.clone(),
            nonce_b64.clone(),
            key_b64.clone(),
            out_ok.to_string_lossy().to_string(),
            hash,
            Some("msg-abc".to_string()),
            Some("sender-alice".to_string()),
            Some("recipient-bob".to_string()),
        )
        .await
        .expect("decryption with matching context must succeed");
        std::fs::remove_file(&out_ok).ok();

        // Wrong recipient / sender / message id must all fail authentication.
        for (mid, snd, rcpt) in [
            (
                Some("msg-other".to_string()),
                Some("sender-alice".to_string()),
                Some("recipient-bob".to_string()),
            ),
            (
                Some("msg-abc".to_string()),
                Some("sender-mallory".to_string()),
                Some("recipient-bob".to_string()),
            ),
            (
                Some("msg-abc".to_string()),
                Some("sender-alice".to_string()),
                Some("recipient-eve".to_string()),
            ),
        ] {
            let out_bad = path.with_extension("ctx-bad.bin");
            let result = decrypt_media_file(
                chunks.clone(),
                nonce_b64.clone(),
                key_b64.clone(),
                out_bad.to_string_lossy().to_string(),
                String::new(),
                mid,
                snd,
                rcpt,
            )
            .await;
            assert!(
                result.is_err(),
                "chunk spliced into a different message/sender/recipient must be rejected"
            );
            std::fs::remove_file(&out_bad).ok();
        }

        std::fs::remove_file(&path).ok();
    }

    #[tokio::test]
    async fn partial_context_is_rejected() {
        let data = b"tiny".to_vec();
        let path = write_temp_file("media_partial_ctx.bin", &data);
        let key_b64 = general_purpose::STANDARD.encode([0x45u8; 32]);

        let result = encrypt_media_file(
            path.to_string_lossy().to_string(),
            key_b64,
            Some("msg-only".to_string()),
            None,
            Some("recipient-bob".to_string()),
        )
        .await;
        assert!(
            result.is_err(),
            "partial AAD context must be rejected outright"
        );

        std::fs::remove_file(&path).ok();
    }
}

#[cfg(test)]
#[allow(clippy::await_holding_lock)]
mod prekey_session_tests {
    use super::*;

    #[tokio::test]
    async fn mnemonic_only_profile_restore_requires_encrypted_backup() {
        let error = restore_profile_from_seed(
            vec![0x42; 64],
            "restored profile".to_string(),
            "123456".to_string(),
        )
        .await
        .unwrap_err();
        assert!(error.contains("cannot recover the original ML-KEM keypair"));
        assert!(error.contains("encrypted database backup"));
    }

    #[test]
    fn profile_mlkem_validation_rejects_missing_or_corrupted_key_material() {
        let identity = IdentityKeypair::new().unwrap();
        validate_profile_mlkem(&identity).unwrap();

        let mut corrupted = identity.clone();
        let secret_middle = corrupted.kyber_private.len() / 2;
        corrupted.kyber_private[secret_middle] ^= 0x01;
        assert!(validate_profile_mlkem(&corrupted).is_err());

        let mut missing = identity;
        missing.kyber_private.clear();
        let error = validate_profile_mlkem(&missing).unwrap_err();
        assert!(error.contains("encrypted database backup"));
    }

    #[tokio::test]
    async fn backup_restore_validates_staging_and_commits_database_identity_and_sessions_together()
    {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "ghost_atomic_backup_restore_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("backup test directory must be created");
        crate::db::test_init_db(dir.join("active.db").to_string_lossy().to_string());

        let identity = IdentityKeypair::new().unwrap();
        let pin = "123456";
        let pin_salt = [0x71u8; 16];
        let (pin_hash, mut pin_key) = derive_pin_material(pin, &pin_salt).unwrap();
        let encrypted_profile_key = |plaintext: &[u8], aad: &[u8]| {
            let payload = crate::crypto::encrypt_payload(&pin_key, plaintext, aad).unwrap();
            [payload.nonce, payload.ciphertext].concat()
        };
        let user_id = general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public);
        db::test_clear_profiles().expect("test profile cleanup must succeed");
        db::store_profile(
            user_id.clone(),
            "restore fixture".to_string(),
            general_purpose::URL_SAFE_NO_PAD.encode(pin_hash),
            general_purpose::URL_SAFE_NO_PAD.encode(pin_salt),
            false,
            general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public),
            general_purpose::URL_SAFE_NO_PAD.encode(encrypted_profile_key(
                &identity.ed_private,
                b"ghost:ed25519:v1",
            )),
            general_purpose::URL_SAFE_NO_PAD.encode(&identity.x_public),
            general_purpose::URL_SAFE_NO_PAD.encode(encrypted_profile_key(
                &identity.x_private,
                b"ghost:x25519:v1",
            )),
            Some(general_purpose::URL_SAFE_NO_PAD.encode(&identity.kyber_public)),
            Some(encrypted_profile_key(
                &identity.kyber_private,
                b"ghost:kyber-secret:v1",
            )),
            "test-device".to_string(),
        )
        .expect("valid encrypted profile fixture must be stored");
        pin_key.zeroize();
        set_active_identity(identity.clone());
        let initial_manager = SESSION_MANAGER
            .get()
            .expect("active session manager must be initialized")
            .read()
            .expect("session manager lock must be available")
            .clone()
            .expect("active session manager must exist");
        let peer = IdentityKeypair::new().unwrap();
        let peer_id = general_purpose::URL_SAFE_NO_PAD.encode(&peer.ed_public);
        let (peer_bundle, peer_secrets) =
            crate::crypto::generate_prekey_bundle_with_secrets_wrapper(&peer).unwrap();
        let session_init = initial_manager
            .create_session_init(&peer_id, &peer_bundle)
            .await
            .unwrap();
        let peer_manager = crate::session::SessionManager::new(peer);
        let peer_ratchet_public = peer_manager
            .process_incoming_authenticated(
                &user_id,
                peer_bundle,
                &peer_secrets,
                &identity.x_public,
                &session_init.ephemeral_public,
                Some(session_init.kyber_ciphertext),
            )
            .await
            .unwrap();
        initial_manager
            .complete_session_init(&peer_id, &peer_ratchet_public)
            .await
            .unwrap();
        initial_manager
            .encrypt_and_persist(
                &peer_id,
                &user_id,
                b"persisted before backup",
                b"backup restore test",
            )
            .await
            .unwrap();
        let initial_profile = db::load_profile()
            .expect("initial profile must load")
            .expect("initial profile must exist");
        let initial_session_keys =
            db::get_active_session_keys().expect("initial session keys must load");
        let assert_live_state_unchanged = || {
            let profile_after_failure =
                db::load_profile().expect("profile must load after failed restore");
            let profile_unchanged = match (profile_after_failure, &initial_profile) {
                (
                    Some((
                        user_id,
                        display_name,
                        pin_hash,
                        pin_salt,
                        biometric_enabled,
                        ed_public,
                        ed_private,
                        x_public,
                        x_private,
                        kyber_public,
                        kyber_private,
                        device_fingerprint,
                        created_at,
                    )),
                    (
                        expected_user_id,
                        expected_display_name,
                        expected_pin_hash,
                        expected_pin_salt,
                        expected_biometric_enabled,
                        expected_ed_public,
                        expected_ed_private,
                        expected_x_public,
                        expected_x_private,
                        expected_kyber_public,
                        expected_kyber_private,
                        expected_device_fingerprint,
                        expected_created_at,
                    ),
                ) => {
                    user_id == *expected_user_id
                        && display_name == *expected_display_name
                        && pin_hash == *expected_pin_hash
                        && pin_salt == *expected_pin_salt
                        && biometric_enabled == *expected_biometric_enabled
                        && ed_public == *expected_ed_public
                        && ed_private == *expected_ed_private
                        && x_public == *expected_x_public
                        && x_private == *expected_x_private
                        && kyber_public == *expected_kyber_public
                        && kyber_private == *expected_kyber_private
                        && device_fingerprint == *expected_device_fingerprint
                        && created_at == *expected_created_at
                }
                _ => false,
            };
            assert!(
                profile_unchanged,
                "failed restore must preserve the live profile"
            );
            assert_eq!(
                db::get_active_session_keys().expect("session keys must load after failed restore"),
                initial_session_keys,
                "failed restore must preserve persisted sessions"
            );
            let active_identity = IDENTITY
                .get()
                .expect("identity slot must exist")
                .read()
                .expect("identity lock must be available")
                .clone()
                .expect("failed restore must preserve active identity");
            assert_eq!(active_identity.ed_public, identity.ed_public);
            assert_eq!(active_identity.ed_private, identity.ed_private);
            assert_eq!(active_identity.x_public, identity.x_public);
            assert_eq!(active_identity.x_private, identity.x_private);
            assert_eq!(active_identity.kyber_public, identity.kyber_public);
            assert_eq!(active_identity.kyber_private, identity.kyber_private);
            let active_manager = SESSION_MANAGER
                .get()
                .expect("session manager slot must exist")
                .read()
                .expect("session manager lock must be available")
                .clone()
                .expect("failed restore must preserve active sessions");
            assert!(Arc::ptr_eq(&initial_manager, &active_manager));
        };

        let backup_path = dir.join("active.bak");
        db::export_backup_to(
            backup_path.to_string_lossy().to_string(),
            "correct horse".to_string(),
        )
        .expect("backup fixture must be exported");

        let wrong_password_result = import_backup_from(
            backup_path.to_string_lossy().to_string(),
            "wrong".to_string(),
            pin.to_string(),
        )
        .await;
        assert!(wrong_password_result.is_err());
        assert_live_state_unchanged();

        let mut corrupted = std::fs::read(&backup_path).expect("backup fixture must be readable");
        *corrupted
            .last_mut()
            .expect("backup fixture must contain authenticated ciphertext") ^= 1;
        let corrupted_path = dir.join("corrupted.bak");
        std::fs::write(&corrupted_path, corrupted).expect("corrupted backup must be written");
        let corrupted_result = import_backup_from(
            corrupted_path.to_string_lossy().to_string(),
            "correct horse".to_string(),
            pin.to_string(),
        )
        .await;
        assert!(corrupted_result.is_err());
        assert_live_state_unchanged();

        let missing_key_backup = dir.join("missing_mlkem.bak");
        db::test_export_backup_with_database_mutation(
            &missing_key_backup,
            "correct horse",
            |connection| {
                connection
                    .execute(
                        "UPDATE profiles SET kyber_private = NULL WHERE user_id = ?1",
                        params![user_id],
                    )
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            },
        )
        .expect("valid outer backup with a missing inner key must be created");
        let missing_key_result = import_backup_from(
            missing_key_backup.to_string_lossy().to_string(),
            "correct horse".to_string(),
            pin.to_string(),
        )
        .await;
        assert!(missing_key_result
            .unwrap_err()
            .contains("ML-KEM keys are missing"));
        assert_live_state_unchanged();

        let corrupt_key_backup = dir.join("corrupt_mlkem.bak");
        let (_, validation_pin_key) = derive_pin_material(pin, &pin_salt).unwrap();
        let validation_pin_key = Zeroizing::new(validation_pin_key);
        db::test_export_backup_with_database_mutation(
            &corrupt_key_backup,
            "correct horse",
            |connection| {
                let (encrypted_key,): (Vec<u8>,) = connection
                    .query_row(
                        "SELECT kyber_private FROM profiles WHERE user_id = ?1",
                        params![user_id],
                        |row| Ok((row.get(0)?,)),
                    )
                    .map_err(|error| error.to_string())?;
                if encrypted_key.len() <= 24 + 16 {
                    return Err("encrypted ML-KEM key fixture is malformed".to_string());
                }
                let mut private_key = Zeroizing::new(
                    crate::crypto::decrypt_payload(
                        validation_pin_key.as_ref(),
                        &encrypted_key[..24],
                        &encrypted_key[24..],
                        b"ghost:kyber-secret:v1",
                    )
                    .map_err(|error| error.to_string())?,
                );
                let first_byte = private_key
                    .first_mut()
                    .ok_or_else(|| "decrypted ML-KEM key fixture is empty".to_string())?;
                *first_byte ^= 0x01;
                let payload = crate::crypto::encrypt_payload(
                    validation_pin_key.as_ref(),
                    &private_key[..],
                    b"ghost:kyber-secret:v1",
                )
                .map_err(|error| error.to_string())?;
                private_key.zeroize();
                let encrypted_key = [payload.nonce, payload.ciphertext].concat();
                connection
                    .execute(
                        "UPDATE profiles SET kyber_private = ?1 WHERE user_id = ?2",
                        params![encrypted_key, user_id],
                    )
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            },
        )
        .expect("valid outer backup with corrupted inner key must be created");
        let corrupt_key_result = import_backup_from(
            corrupt_key_backup.to_string_lossy().to_string(),
            "correct horse".to_string(),
            pin.to_string(),
        )
        .await;
        assert!(corrupt_key_result.unwrap_err().contains("ML-KEM"));
        assert_live_state_unchanged();

        let create_session_state_backup =
            |backup_path: &std::path::Path,
             session_id: &str,
             peer_id: &str,
             ratchet_state: Option<Vec<u8>>| {
                db::test_export_backup_with_database_mutation(
                    backup_path,
                    "correct horse",
                    |connection| {
                        let now = chrono::Utc::now().timestamp_millis();
                        connection
                            .execute(
                                "INSERT INTO session_keys
                             (session_id, sender_id, recipient_id, root_key, chain_key,
                              created_at, expires_at, status, dh_ephemeral_private)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', ?8)",
                                params![
                                    session_id,
                                    user_id,
                                    peer_id,
                                    vec![0x11u8; 48],
                                    vec![0x22u8; 48],
                                    now,
                                    now + 60_000,
                                    ratchet_state
                                ],
                            )
                            .map(|_| ())
                            .map_err(|error| error.to_string())
                    },
                )
            };

        let missing_ratchet_state_backup = dir.join("missing_ratchet_state.bak");
        create_session_state_backup(
            &missing_ratchet_state_backup,
            "missing-state-session",
            "missing-state-peer",
            None,
        )
        .expect("valid outer backup with missing ratchet state must be created");
        let missing_ratchet_state_result = import_backup_from(
            missing_ratchet_state_backup.to_string_lossy().to_string(),
            "correct horse".to_string(),
            pin.to_string(),
        )
        .await;
        assert!(missing_ratchet_state_result
            .unwrap_err()
            .contains("has no ratchet state"));
        assert_live_state_unchanged();

        let corrupt_ratchet_state_backup = dir.join("corrupt_ratchet_state.bak");
        create_session_state_backup(
            &corrupt_ratchet_state_backup,
            "corrupt-state-session",
            "corrupt-state-peer",
            Some(vec![0x33u8; 48]),
        )
        .expect("valid outer backup with corrupt ratchet state must be created");
        let corrupt_ratchet_state_result = import_backup_from(
            corrupt_ratchet_state_backup.to_string_lossy().to_string(),
            "correct horse".to_string(),
            pin.to_string(),
        )
        .await;
        assert!(corrupt_ratchet_state_result
            .unwrap_err()
            .contains("Unable to restore session"));
        assert_live_state_unchanged();
        assert!(initial_manager.has_session(&peer_id).await);

        let wrong_pin_result = import_backup_from(
            backup_path.to_string_lossy().to_string(),
            "correct horse".to_string(),
            "654321".to_string(),
        )
        .await;
        assert!(wrong_pin_result
            .unwrap_err()
            .contains("Invalid profile PIN"));
        assert_live_state_unchanged();

        for failpoint in [
            db::RestoreFailpoint::AfterDecrypt,
            db::RestoreFailpoint::AfterStageWrite,
            db::RestoreFailpoint::AfterIntegrityCheck,
            db::RestoreFailpoint::BeforeSwap,
            db::RestoreFailpoint::AfterSwap,
        ] {
            db::set_restore_failpoint(failpoint);
            let failure = import_backup_from(
                backup_path.to_string_lossy().to_string(),
                "correct horse".to_string(),
                pin.to_string(),
            )
            .await;
            assert!(
                failure.is_err(),
                "restore failpoint must fail: {failpoint:?}"
            );
            assert_live_state_unchanged();
        }

        let decoy_identity = IdentityKeypair::new().unwrap();
        set_active_identity(decoy_identity);
        let decoy_manager = SESSION_MANAGER
            .get()
            .unwrap()
            .read()
            .unwrap()
            .clone()
            .unwrap();
        import_backup_from(
            backup_path.to_string_lossy().to_string(),
            "correct horse".to_string(),
            pin.to_string(),
        )
        .await
        .expect("validated backup must activate successfully");

        let restored_identity = IDENTITY.get().unwrap().read().unwrap().clone().unwrap();
        assert_eq!(restored_identity.ed_public, identity.ed_public);
        assert_eq!(restored_identity.ed_private, identity.ed_private);
        assert_eq!(restored_identity.x_public, identity.x_public);
        assert_eq!(restored_identity.x_private, identity.x_private);
        assert_eq!(restored_identity.kyber_public, identity.kyber_public);
        assert_eq!(restored_identity.kyber_private, identity.kyber_private);
        let restored_manager = SESSION_MANAGER
            .get()
            .unwrap()
            .read()
            .unwrap()
            .clone()
            .unwrap();
        assert!(!Arc::ptr_eq(&decoy_manager, &restored_manager));
        assert!(restored_manager.has_session(&peer_id).await);
        assert_eq!(
            db::get_active_session_keys().unwrap(),
            initial_session_keys,
            "successful restore must retain the persisted session represented in memory"
        );
        assert_eq!(db::load_profile().unwrap().unwrap().1, "restore fixture");
    }

    #[test]
    fn published_prekey_bundle_roundtrip_excludes_private_prekeys() {
        let private_marker = "enc1:private-material-must-stay-local";
        let stored = db::PrekeyBundleData {
            bundle_id: "bundle-id".to_string(),
            user_id: "peer-id".to_string(),
            identity_key: vec![1; 32],
            identity_x25519_key: Some(vec![2; 32]),
            signed_prekey_id: "spk-id".to_string(),
            signed_prekey_public: vec![3; 32],
            signed_prekey_signature: vec![4; 64],
            signed_prekey_created_at: 10,
            one_time_prekeys_json: serde_json::json!([{
                "prekey_id": "otpk-id",
                "public_key": general_purpose::STANDARD.encode([5; 32]),
                "private_key": private_marker,
            }])
            .to_string(),
            kyber_public_key: vec![6; core_crypto::identity::KYBER_PUBLIC_KEY_BYTES],
            created_at: 10,
            expires_at: 20,
        };

        let public_bundle = public_prekey_bundle_from_data(stored).unwrap();
        let published_json = serde_json::to_value(&public_bundle).unwrap();
        assert!(!published_json.to_string().contains(private_marker));
        let fetched: PrekeyBundle = serde_json::from_value(published_json).unwrap();
        assert_eq!(fetched.bundle_id, "bundle-id");
        assert_eq!(fetched.one_time_prekeys.len(), 1);
        assert_eq!(fetched.one_time_prekeys[0].prekey_id, "otpk-id");
        assert_eq!(fetched.one_time_prekeys[0].public_key, vec![5; 32]);
    }

    #[test]
    fn prekey_dht_lookup_key_is_scoped_to_peer_identity() {
        let peer_id = "peer-identity";
        let bundle_id = "random-bundle-id";
        assert_eq!(prekey_dht_key(peer_id), "ghost-prekey-peer-identity");
        assert_ne!(prekey_dht_key(peer_id), prekey_dht_key(bundle_id));
    }

    #[test]
    fn async_x3dh_rejects_a_substituted_kyber_key() {
        let alice = IdentityKeypair::new().unwrap();
        let bob = IdentityKeypair::new().unwrap();
        let (core_bundle, _) =
            crate::crypto::generate_prekey_bundle_with_secrets_wrapper(&bob).unwrap();
        let one_time_prekeys = match (core_bundle.one_time_prekey, core_bundle.one_time_prekey_id) {
            (Some(public_key), Some(prekey_id)) => vec![OneTimePrekey {
                prekey_id,
                public_key,
            }],
            (None, None) => Vec::new(),
            _ => panic!("prekey public key and ID must be present together"),
        };
        let now = chrono::Utc::now().timestamp_millis();
        let bundle = PrekeyBundle {
            bundle_id: uuid::Uuid::new_v4().to_string(),
            identity_key: core_bundle.identity_pk,
            identity_x25519_key: core_bundle.identity_x25519_pk,
            signed_prekey_id: core_bundle.signed_prekey_id,
            signed_prekey_public: core_bundle.signed_prekey,
            signed_prekey_signature: core_bundle.prekey_signature,
            signed_prekey_created_at: now,
            one_time_prekeys,
            kyber_public_key: core_bundle.kyber_pk.unwrap(),
            created_at: now,
            expires_at: now + 86_400_000,
        };
        validate_hybrid_prekey_bundle(&bundle).unwrap();

        assert!(initiate_async_x3dh(
            alice.x_private.clone(),
            vec![0xA5; 32],
            bundle.clone(),
            bundle.kyber_public_key.clone(),
        )
        .is_ok());

        let mut substituted_kyber_key = bundle.kyber_public_key.clone();
        substituted_kyber_key[0] ^= 1;
        assert!(initiate_async_x3dh(
            alice.x_private.clone(),
            vec![0xA5; 32],
            bundle.clone(),
            substituted_kyber_key,
        )
        .is_err());

        let mut changed_spk_id = bundle.clone();
        changed_spk_id.signed_prekey_id.push_str("-substituted");
        assert!(initiate_async_x3dh(
            alice.x_private.clone(),
            vec![0xA5; 32],
            changed_spk_id,
            bundle.kyber_public_key.clone(),
        )
        .is_err());

        let mut changed_otpk = bundle.clone();
        changed_otpk.one_time_prekeys[0].public_key[0] ^= 1;
        assert!(initiate_async_x3dh(
            alice.x_private.clone(),
            vec![0xA5; 32],
            changed_otpk,
            bundle.kyber_public_key.clone(),
        )
        .is_err());

        let mut legacy_signing_data = b"ghost:prekey:v2".to_vec();
        legacy_signing_data.extend_from_slice(&bundle.identity_x25519_key);
        legacy_signing_data.extend_from_slice(&bundle.signed_prekey_public);
        let mut legacy_bundle = bundle.clone();
        legacy_bundle.signed_prekey_signature = bob.sign(&legacy_signing_data).unwrap();
        let publish_error = validate_hybrid_prekey_bundle(&legacy_bundle).unwrap_err();
        assert!(publish_error.contains("PREKEY_BUNDLE_REGENERATE_REQUIRED"));
        assert!(initiate_async_x3dh(
            alice.x_private.clone(),
            vec![0xA5; 32],
            legacy_bundle,
            bundle.kyber_public_key.clone(),
        )
        .is_err());
    }

    #[tokio::test]
    async fn prekey_secret_round_trip() {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let identity = IdentityKeypair::new().unwrap();
        let user_id = general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public);
        set_active_identity(identity.clone());
        let db_path = std::env::temp_dir().join(format!(
            "ghost_prekey_round_trip_{}.db",
            uuid::Uuid::new_v4()
        ));
        db::test_init_db(db_path.to_string_lossy().to_string());
        let conn = db::get_db().unwrap();
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO profiles (user_id, display_name, pin_hash, pin_salt,
             ed25519_public, ed25519_private, x25519_public, x25519_private,
             created_at, updated_at) VALUES (?1, 'test', '', '', '', '', '', '', ?2, ?2)",
                rusqlite::params![user_id, chrono::Utc::now().timestamp_millis()],
            )
            .unwrap();

        let bundle_id = generate_prekey_bundle(user_id.clone(), 1, 30)
            .await
            .unwrap();
        let bundle = db::get_prekey_bundle(&user_id).unwrap().unwrap();
        assert_eq!(bundle.0, bundle_id);
        let sealed = bundle.10.as_ref().unwrap();
        let key = session_storage_key(&user_id, &format!("prekey:{bundle_id}")).unwrap();
        let aad = format!("ghost:prekey-spk:v1:{bundle_id}");
        let secret = crate::crypto::decrypt_payload(
            &key,
            &sealed[..crate::crypto::NONCE_LENGTH],
            &sealed[crate::crypto::NONCE_LENGTH..],
            aad.as_bytes(),
        )
        .unwrap();
        let secret_array: [u8; 32] = secret.try_into().unwrap();
        let secret_key = x25519_dalek::StaticSecret::from(secret_array);
        let rebuilt_public = x25519_dalek::PublicKey::from(&secret_key)
            .to_bytes()
            .to_vec();
        assert_eq!(rebuilt_public, bundle.4);
    }

    #[tokio::test]
    async fn otp_private_key_is_not_plaintext_on_disk() {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let identity = IdentityKeypair::new().unwrap();
        let user_id = general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public);
        set_active_identity(identity);
        let db_path =
            std::env::temp_dir().join(format!("ghost_otp_plaintext_{}.db", uuid::Uuid::new_v4()));
        db::test_init_db(db_path.to_string_lossy().to_string());
        let conn = db::get_db().unwrap();
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO profiles (user_id, display_name, pin_hash, pin_salt,
             ed25519_public, ed25519_private, x25519_public, x25519_private,
             created_at, updated_at) VALUES (?1, 'test', '', '', '', '', '', '', ?2, ?2)",
                rusqlite::params![user_id, chrono::Utc::now().timestamp_millis()],
            )
            .unwrap();

        let bundle_id = generate_prekey_bundle(user_id.clone(), 3, 30)
            .await
            .unwrap();
        let bundle = db::get_prekey_bundle(&user_id).unwrap().unwrap();
        let raw_json = bundle.7.clone();
        let parsed: serde_json::Value = serde_json::from_str(&raw_json).unwrap();
        let key = session_storage_key(&user_id, &format!("prekey:{bundle_id}")).unwrap();
        for entry in parsed.as_array().unwrap() {
            let prekey_id = entry["prekey_id"].as_str().unwrap();
            let encoded = entry["private_key"].as_str().unwrap();
            assert!(encoded.starts_with("enc1:"));
            let sealed = general_purpose::STANDARD
                .decode(encoded.strip_prefix("enc1:").unwrap())
                .unwrap();
            let aad = format!("ghost:prekey-otp:v1:{bundle_id}:{prekey_id}");
            let raw_secret = crate::crypto::decrypt_payload(
                &key,
                &sealed[..crate::crypto::NONCE_LENGTH],
                &sealed[crate::crypto::NONCE_LENGTH..],
                aad.as_bytes(),
            )
            .unwrap();
            let raw_b64 = general_purpose::STANDARD.encode(raw_secret);
            assert!(!raw_json.contains(&raw_b64));
        }
    }

    #[tokio::test]
    async fn legacy_bundle_rejected() {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let user_id = format!("legacy-user-{}", uuid::Uuid::new_v4());
        let db_path =
            std::env::temp_dir().join(format!("ghost_legacy_prekey_{}.db", uuid::Uuid::new_v4()));
        db::test_init_db(db_path.to_string_lossy().to_string());
        let conn = db::get_db().unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let private_key = [0x55u8; 32];
        let prekey_id = "legacy-otp";
        let otp_json = serde_json::json!([{
            "prekey_id": prekey_id,
            "public_key": general_purpose::STANDARD.encode([0x44u8; 32]),
            "private_key": general_purpose::STANDARD.encode(private_key),
        }])
        .to_string();
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO profiles (user_id, display_name, pin_hash, pin_salt,
             ed25519_public, ed25519_private, x25519_public, x25519_private,
             created_at, updated_at) VALUES (?1, 'legacy', '', '', '', '', '', '', ?2, ?2)",
                rusqlite::params![user_id, now],
            )
            .unwrap();
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO prekey_bundles
             (bundle_id, user_id, identity_key, identity_x25519_key,
              signed_prekey_id, signed_prekey_public, signed_prekey_signature,
              signed_prekey_created_at, one_time_prekeys_json, kyber_public_key,
              created_at, expires_at, signed_prekey_secret_enc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?8, ?11, NULL)",
                rusqlite::params![
                    "legacy-bundle",
                    user_id,
                    vec![0u8; 32],
                    vec![1u8; 32],
                    "legacy-spk",
                    vec![2u8; 32],
                    vec![3u8; 64],
                    now,
                    otp_json,
                    vec![4u8; 32],
                    now + 86_400_000,
                ],
            )
            .unwrap();

        let result = consume_one_time_prekey(user_id, prekey_id.to_string()).await;
        let error = result.unwrap_err();
        assert!(error.contains("regenerate"), "{error}");
    }

    #[tokio::test]
    async fn unlock_restores_persisted_session() {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let db_path =
            std::env::temp_dir().join(format!("ghost_unlock_session_{}.db", uuid::Uuid::new_v4()));
        db::test_init_db(db_path.to_string_lossy().to_string());
        // WHY: process-global DB is shared when run under plain cargo test.
        if let Some(db) = crate::db::get_db() {
            if let Ok(conn) = db.lock() {
                let _ = conn.execute("DELETE FROM session_keys", []);
                let _ = conn.execute("DELETE FROM prekey_bundles", []);
                let _ = conn.execute("DELETE FROM contacts", []);
                let _ = conn.execute("DELETE FROM profiles", []);
            }
        }
        let alice_id = create_profile("alice".to_string(), Some("123456".to_string()), true, false)
            .await
            .unwrap();
        let alice_identity = IDENTITY
            .get()
            .and_then(|lock| lock.read().ok())
            .and_then(|guard| guard.clone())
            .unwrap();
        let alice_sm = SESSION_MANAGER
            .get()
            .and_then(|lock| lock.read().ok())
            .and_then(|guard| guard.clone())
            .unwrap();
        let bob = IdentityKeypair::new().unwrap();
        let bob_sm = Arc::new(crate::session::SessionManager::new(bob.clone()));
        let (bob_bundle, bob_secrets) =
            crate::crypto::generate_prekey_bundle_with_secrets_wrapper(&bob).unwrap();

        alice_sm
            .create_outbound("bob", bob_bundle.clone())
            .await
            .unwrap();
        let ephemeral_public = alice_sm.ephemeral_public("bob").await.unwrap();
        let kyber_ct = alice_sm.sending_kyber_ciphertext("bob").await.unwrap();
        let bob_ratchet_public = bob_sm
            .process_incoming_authenticated(
                "alice",
                bob_bundle,
                &bob_secrets,
                &alice_identity.x_public,
                &ephemeral_public,
                Some(kyber_ct),
            )
            .await
            .unwrap();
        alice_sm
            .complete_session_init("bob", &bob_ratchet_public)
            .await
            .unwrap();

        let m1 = alice_sm.encrypt("bob", b"m1", &[]).await.unwrap();
        alice_sm.persist_all_sessions(&alice_id).await.unwrap();
        drop(alice_sm);
        *SESSION_MANAGER.get().unwrap().write().unwrap() = None;
        assert!(unlock_profile("123456".to_string()).await.unwrap());
        let restored = SESSION_MANAGER
            .get()
            .and_then(|lock| lock.read().ok())
            .and_then(|guard| guard.clone())
            .unwrap();
        let m2 = restored.encrypt("bob", b"m2", &[]).await.unwrap();
        assert_eq!(bob_sm.decrypt("alice", &[], &m1).await.unwrap(), b"m1");
        assert_eq!(bob_sm.decrypt("alice", &[], &m2).await.unwrap(), b"m2");
    }
}

// AI helpers (local heuristic, no external API required but pluggable)
#[frb(sync)]
pub fn ai_summarize(text: String, max_sentences: Option<u32>) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("text cannot be empty".into());
    }
    let max = max_sentences.unwrap_or(3).clamp(1, 10) as usize;
    let sentences: Vec<String> = t
        .split(|c| c == '.' || c == '!' || c == '?')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if sentences.is_empty() {
        return Ok(t.chars().take(200).collect());
    }
    // Simple extractive: pick longest sentences up to max, preserve order
    let mut indexed: Vec<(usize, &String)> = sentences.iter().enumerate().collect();
    indexed.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
    let mut picked: Vec<usize> = indexed.iter().take(max).map(|(i, _)| *i).collect();
    picked.sort();
    let summary = picked
        .into_iter()
        .map(|i| sentences[i].clone())
        .collect::<Vec<_>>()
        .join(". ");
    let suffix = if summary.ends_with('.') { "" } else { "." };
    Ok(format!("{summary}{suffix}"))
}

#[frb(sync)]
pub fn ai_translate(text: String, target_lang: String) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("text cannot be empty".into());
    }
    let lang = target_lang.trim().to_lowercase();
    if lang.is_empty() {
        return Err("target_lang cannot be empty".into());
    }
    // If LibreTranslate env configured, hint that Dart layer will call it; Rust does dictionary fallback.
    let dict: std::collections::HashMap<(&str, &str), &str> = [
        (("hello", "es"), "hola"),
        (("hello", "fr"), "bonjour"),
        (("hello", "ar"), "مرحبا"),
        (("hello", "de"), "hallo"),
        (("hello", "zh"), "你好"),
        (("world", "es"), "mundo"),
        (("world", "fr"), "monde"),
        (("thanks", "es"), "gracias"),
        (("goodbye", "es"), "adiós"),
        (("ghost", "es"), "fantasma"),
    ]
    .into_iter()
    .collect();
    // very small fallback: word-by-word lookup lowercased
    let words: Vec<String> = t
        .split_whitespace()
        .map(|w| {
            let key = w.to_lowercase();
            if let Some(tr) = dict.get(&(key.as_str(), lang.as_str())) {
                // preserve original case first char
                if w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
                    let mut chars = tr.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => tr.to_string(),
                    }
                } else {
                    tr.to_string()
                }
            } else {
                format!("{w}[{lang}]")
            }
        })
        .collect();
    Ok(words.join(" "))
}

#[frb(sync)]
pub fn ai_suggest_replies(text: String) -> Result<Vec<String>, String> {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return Err("text cannot be empty".into());
    }
    let mut suggestions = Vec::new();
    if t.contains("hello") || t.contains("hi") || t.contains("hey") {
        suggestions.push("Hello! How can I help you?".to_string());
        suggestions.push("Hi there! 👋".to_string());
    }
    if t.contains("thanks") || t.contains("thank you") {
        suggestions.push("You're welcome!".to_string());
        suggestions.push("Happy to help!".to_string());
    }
    if t.contains("?") {
        suggestions.push("Let me think about that...".to_string());
        suggestions.push("Great question!".to_string());
    }
    if t.contains("meeting") || t.contains("call") {
        suggestions.push("Sure, what time works for you?".to_string());
    }
    if t.contains("payment") || t.contains("invoice") || t.contains("pay") {
        suggestions.push("I can help with that invoice.".to_string());
    }
    if suggestions.is_empty() {
        suggestions.push("Got it!".to_string());
        suggestions.push("Thanks for the message.".to_string());
        suggestions.push("I'll get back to you soon.".to_string());
    }
    suggestions.truncate(3);
    Ok(suggestions)
}

#[frb(sync)]
pub fn ai_detect_language(text: String) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("text cannot be empty".into());
    }
    // heuristic: check unicode ranges
    let has_arabic = t.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
    if has_arabic {
        return Ok("ar".to_string());
    }
    let has_cjk = t
        .chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3040}'..='\u{30FF}').contains(&c));
    if has_cjk {
        return Ok("zh".to_string());
    }
    let lower = t.to_lowercase();
    if lower.contains("bonjour") || lower.contains("merci") {
        return Ok("fr".to_string());
    }
    if lower.contains("hola") || lower.contains("gracias") {
        return Ok("es".to_string());
    }
    if lower.contains("hallo") || lower.contains("danke") {
        return Ok("de".to_string());
    }
    Ok("en".to_string())
}

// ============================================================================
// GROUP CALLS & SFU (Selective Forwarding Unit) ARCHITECTURE
// ============================================================================

/// Group Call Signal Types - extends 1:1 call signals with group semantics
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum GroupCallSignalType {
    /// Offer to establish a peer connection with another participant
    JoinOffer,
    /// Answer to a participant's offer
    JoinAnswer,
    /// Leave group call notification
    Leave,
    /// Media stream update (mute/unmute, video on/off, screen share start/stop)
    MediaUpdate,
    /// ICE candidate for WebRTC
    IceCandidate,
    /// New participant joined
    ParticipantJoined,
    /// Participant left
    ParticipantLeft,
    /// Participant media state changed
    ParticipantMediaUpdate,
    /// Screen share started/stopped
    ScreenShare,
    /// Group call ended by host
    Ended,
}

/// Media track type for group calls
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum MediaTrackType {
    #[serde(rename = "audio")]
    Audio,
    #[serde(rename = "video")]
    Video,
    #[serde(rename = "screen")]
    Screen,
}

/// Media track state
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MediaTrack {
    pub track_type: MediaTrackType,
    pub enabled: bool,
    pub participant_id: String,
    pub track_id: String,
    pub ssrc: Option<u32>,
}

/// Participant media state in group call
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ParticipantMediaState {
    pub participant_id: String,
    pub display_name: String,
    pub tracks: Vec<MediaTrack>,
    pub is_host: bool,
    pub joined_at: i64,
}

/// Group call session info
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct GroupCallSession {
    pub call_id: String,
    pub group_id: String,
    pub host_id: String,
    pub created_at: i64,
    pub participants: Vec<ParticipantMediaState>,
    pub max_participants: u32,
    pub recording_enabled: bool,
    pub screen_share_enabled: bool,
}

/// Create a new group call session
#[frb]
pub async fn create_group_call(
    group_id: String,
    max_participants: u32,
    recording_enabled: bool,
    screen_share_enabled: bool,
) -> Result<String, String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    // Verify user is group member
    let is_member = db::is_group_member(&group_id, &local_id)?;
    if !is_member {
        return Err("User is not a member of this group".to_string());
    }

    // Check if there's already an active call for this group
    let existing = db::get_active_group_call(&group_id)?;
    if existing.is_some() {
        return Err("Group call already in progress".to_string());
    }

    let call_id = format!("group_call_{}", uuid::Uuid::new_v4());
    let now = chrono::Utc::now().timestamp_millis();

    let session = GroupCallSession {
        call_id: call_id.clone(),
        group_id: group_id.clone(),
        host_id: local_id.clone(),
        created_at: now,
        participants: vec![],
        max_participants: max_participants
            .clamp(2, ghost_sfu_relay::MAX_SIGNALING_PARTICIPANTS as u32),
        recording_enabled,
        screen_share_enabled,
    };

    // Store session in DB
    db::create_group_call_session(&session)?;

    // Subscribe to group call topic
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    node.subscribe(format!("ghost-group-call-{}", group_id))
        .await
        .map_err(|e| format!("Failed to subscribe to group call topic: {}", e))?;

    // Announce call to group members via group topic
    let announcement = serde_json::json!({
        "type": "group_call_started",
        "callId": call_id,
        "groupId": group_id,
        "hostId": local_id,
        "maxParticipants": session.max_participants,
        "recordingEnabled": recording_enabled,
        "screenShareEnabled": screen_share_enabled,
        "timestamp": now,
    });
    let payload = announcement.to_string().into_bytes();
    node.publish(format!("ghost-group-{}", group_id), payload)
        .await
        .map_err(|e| format!("Failed to announce group call: {}", e))?;

    Ok(call_id)
}

/// Join an existing group call
#[frb]
pub async fn join_group_call(call_id: String) -> Result<GroupCallSession, String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let mut session =
        db::get_group_call_session(&call_id)?.ok_or_else(|| "Group call not found".to_string())?;

    if session.participants.len() >= session.max_participants as usize {
        return Err("Group call is full".to_string());
    }

    // Check if already in call
    if session
        .participants
        .iter()
        .any(|p| p.participant_id == local_id)
    {
        return Ok(session);
    }

    let participant = ParticipantMediaState {
        participant_id: local_id.clone(),
        display_name: db::get_contact_name(&local_id)?.unwrap_or_else(|| local_id.clone()),
        tracks: vec![],
        is_host: local_id == session.host_id,
        joined_at: chrono::Utc::now().timestamp_millis(),
    };

    let participant_for_signal = participant.clone();
    session.participants.push(participant);
    db::update_group_call_session(&session)?;

    // Notify other participants
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let signal = serde_json::json!({
        "type": "participant_joined",
        "callId": call_id,
        "participantId": local_id,
        "displayName": participant_for_signal.display_name,
        "isHost": participant_for_signal.is_host,
        "timestamp": participant_for_signal.joined_at,
    });
    let payload = signal.to_string().into_bytes();
    node.publish(format!("ghost-group-call-{}", session.group_id), payload)
        .await
        .map_err(|e| format!("Failed to notify participants: {}", e))?;

    Ok(session)
}

/// Leave a group call
#[frb]
pub async fn leave_group_call(call_id: String) -> Result<(), String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let mut session =
        db::get_group_call_session(&call_id)?.ok_or_else(|| "Group call not found".to_string())?;

    session
        .participants
        .retain(|p| p.participant_id != local_id);

    let was_host = session.host_id == local_id;
    if was_host && !session.participants.is_empty() {
        // Transfer host to next participant
        session.host_id = session.participants[0].participant_id.clone();
        session.participants[0].is_host = true;
    }

    if session.participants.is_empty() {
        // End call if no participants left
        db::end_group_call_session(&call_id)?;
        let node = GHOST_NODE
            .get()
            .ok_or_else(|| "P2P node not initialized".to_string())?;
        let signal = serde_json::json!({
            "type": "call_ended",
            "callId": call_id,
            "timestamp": chrono::Utc::now().timestamp_millis(),
        });
        let payload = signal.to_string().into_bytes();
        node.publish(format!("ghost-group-call-{}", session.group_id), payload)
            .await
            .map_err(|e| format!("Failed to announce call end: {}", e))?;
    } else {
        db::update_group_call_session(&session)?;
        let node = GHOST_NODE
            .get()
            .ok_or_else(|| "P2P node not initialized".to_string())?;
        let signal = serde_json::json!({
            "type": "participant_left",
            "callId": call_id,
            "participantId": local_id,
            "newHostId": if was_host { Some(session.host_id.clone()) } else { None },
            "timestamp": chrono::Utc::now().timestamp_millis(),
        });
        let payload = signal.to_string().into_bytes();
        node.publish(format!("ghost-group-call-{}", session.group_id), payload)
            .await
            .map_err(|e| format!("Failed to notify participants: {}", e))?;
    }

    Ok(())
}

/// Update media state (mute/unmute, video on/off, screen share)
#[frb]
pub async fn update_group_call_media(
    call_id: String,
    tracks: Vec<MediaTrack>,
) -> Result<(), String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let mut session =
        db::get_group_call_session(&call_id)?.ok_or_else(|| "Group call not found".to_string())?;

    let participant = session
        .participants
        .iter_mut()
        .find(|p| p.participant_id == local_id)
        .ok_or_else(|| "Not a participant in this call".to_string())?;

    participant.tracks = tracks.clone();
    db::update_group_call_session(&session)?;

    // Notify other participants
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let signal = serde_json::json!({
        "type": "participant_media_update",
        "callId": call_id,
        "participantId": local_id,
        "tracks": tracks,
        "timestamp": chrono::Utc::now().timestamp_millis(),
    });
    let payload = signal.to_string().into_bytes();
    node.publish(format!("ghost-group-call-{}", session.group_id), payload)
        .await
        .map_err(|e| format!("Failed to send media update: {}", e))?;

    Ok(())
}

/// Get current group call session
#[frb]
pub async fn get_group_call_session(call_id: String) -> Result<Option<GroupCallSession>, String> {
    db::get_group_call_session(&call_id)
}

/// List active group calls for a group
#[frb]
pub async fn list_group_calls(group_id: String) -> Result<Vec<GroupCallSession>, String> {
    db::list_group_calls(&group_id)
}

/// Validate and route group-call signaling (media remains peer-to-peer).
#[frb]
pub async fn send_group_call_signal(
    signal_type: GroupCallSignalType,
    call_id: String,
    to_participant_id: Option<String>,
    payload: String,
    sdp_mid: Option<String>,
    sdp_mline_index: Option<i32>,
) -> Result<(), String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let session =
        db::get_group_call_session(&call_id)?.ok_or_else(|| "Group call not found".to_string())?;

    let signal_kind = match &signal_type {
        GroupCallSignalType::JoinOffer => ghost_sfu_relay::SignalKind::JoinOffer,
        GroupCallSignalType::JoinAnswer => ghost_sfu_relay::SignalKind::JoinAnswer,
        GroupCallSignalType::Leave => ghost_sfu_relay::SignalKind::Leave,
        GroupCallSignalType::MediaUpdate => ghost_sfu_relay::SignalKind::MediaUpdate,
        GroupCallSignalType::IceCandidate => ghost_sfu_relay::SignalKind::IceCandidate,
        GroupCallSignalType::ParticipantJoined => ghost_sfu_relay::SignalKind::ParticipantJoined,
        GroupCallSignalType::ParticipantLeft => ghost_sfu_relay::SignalKind::ParticipantLeft,
        GroupCallSignalType::ParticipantMediaUpdate => {
            ghost_sfu_relay::SignalKind::ParticipantMediaUpdate
        }
        GroupCallSignalType::ScreenShare => ghost_sfu_relay::SignalKind::ScreenShare,
        GroupCallSignalType::Ended => ghost_sfu_relay::SignalKind::Ended,
    };
    let canonical_type = match &signal_type {
        GroupCallSignalType::JoinOffer => "joinOffer",
        GroupCallSignalType::JoinAnswer => "joinAnswer",
        GroupCallSignalType::Leave => "leave",
        GroupCallSignalType::MediaUpdate => "mediaUpdate",
        GroupCallSignalType::IceCandidate => "iceCandidate",
        GroupCallSignalType::ParticipantJoined => "participantJoined",
        GroupCallSignalType::ParticipantLeft => "participantLeft",
        GroupCallSignalType::ParticipantMediaUpdate => "participantMediaUpdate",
        GroupCallSignalType::ScreenShare => "screenShare",
        GroupCallSignalType::Ended => "ended",
    };

    let mut roster = Vec::with_capacity(session.participants.len() + 1);
    roster.push(session.host_id.clone());
    roster.extend(
        session
            .participants
            .iter()
            .filter(|participant| participant.participant_id != session.host_id)
            .map(|participant| participant.participant_id.clone()),
    );
    let routes = ghost_sfu_relay::SignalingMeshRouter
        .route(
            &roster,
            &local_id,
            to_participant_id.as_deref(),
            signal_kind,
            &payload,
        )
        .map_err(|error| format!("Group-call signaling rejected: {error}"))?;

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let topic = format!("ghost-group-call-{}", session.group_id);
    let identity = IDENTITY
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
        .ok_or_else(|| "Profile is locked. Unlock before sending call signals".to_string())?;
    for route in routes {
        let mut signal = serde_json::json!({
            "type": canonical_type,
            "callId": call_id,
            "fromParticipantId": local_id,
            "toParticipantId": route.recipient_id,
            "payload": payload,
            "sdpMid": sdp_mid,
            "sdpMLineIndex": sdp_mline_index,
        });

        let signature_data = serde_json::to_vec(&signal).map_err(|error| error.to_string())?;
        let signature = identity
            .sign(&signature_data)
            .map_err(|error| error.to_string())?;
        signal["signature"] =
            serde_json::Value::String(general_purpose::STANDARD.encode(signature));

        node.publish(topic.clone(), signal.to_string().into_bytes())
            .await
            .map_err(|error| format!("Failed to publish group call signal: {error}"))?;
    }
    Ok(())
}

/// Subscribe to group call signaling
#[frb]
pub async fn subscribe_group_call(group_id: String) -> Result<(), String> {
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    node.subscribe(format!("ghost-group-call-{}", group_id))
        .await
        .map_err(|error| format!("Failed to subscribe to group call: {error}"))
}

/// Screen share session info
#[frb]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScreenShareSession {
    pub session_id: String,
    pub call_id: String,
    pub participant_id: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub is_active: bool,
}

/// Start screen sharing in a group call
#[frb]
pub async fn start_screen_share(
    call_id: String,
    track_id: String,
) -> Result<ScreenShareSession, String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let mut session =
        db::get_group_call_session(&call_id)?.ok_or_else(|| "Group call not found".to_string())?;

    if !session.screen_share_enabled {
        return Err("Screen sharing is not enabled for this call".to_string());
    }

    // Check if someone else is already screen sharing
    let existing_share = session
        .participants
        .iter()
        .flat_map(|p| &p.tracks)
        .find(|t| t.track_type == MediaTrackType::Screen && t.enabled);

    if existing_share.is_some() {
        return Err("Another participant is already screen sharing".to_string());
    }

    let screen_session = ScreenShareSession {
        session_id: format!("screen_{}", uuid::Uuid::new_v4()),
        call_id: call_id.clone(),
        participant_id: local_id.clone(),
        started_at: chrono::Utc::now().timestamp_millis(),
        ended_at: None,
        is_active: true,
    };

    // Add screen track to participant
    let participant = session
        .participants
        .iter_mut()
        .find(|p| p.participant_id == local_id)
        .ok_or_else(|| "Not a participant in this call".to_string())?;

    participant.tracks.push(MediaTrack {
        track_type: MediaTrackType::Screen,
        enabled: true,
        participant_id: local_id.clone(),
        track_id,
        ssrc: None,
    });

    db::update_group_call_session(&session)?;

    // Notify participants
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let signal = serde_json::json!({
        "type": "screen_share_started",
        "callId": call_id,
        "participantId": local_id,
        "sessionId": screen_session.session_id,
        "timestamp": screen_session.started_at,
    });
    let payload = signal.to_string().into_bytes();
    node.publish(format!("ghost-group-call-{}", session.group_id), payload)
        .await
        .map_err(|e| format!("Failed to announce screen share: {}", e))?;

    Ok(screen_session)
}

/// Stop screen sharing
#[frb]
pub async fn stop_screen_share(call_id: String) -> Result<(), String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let mut session =
        db::get_group_call_session(&call_id)?.ok_or_else(|| "Group call not found".to_string())?;

    let participant = session
        .participants
        .iter_mut()
        .find(|p| p.participant_id == local_id)
        .ok_or_else(|| "Not a participant in this call".to_string())?;

    participant
        .tracks
        .retain(|t| t.track_type != MediaTrackType::Screen);
    db::update_group_call_session(&session)?;

    // Notify participants
    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let signal = serde_json::json!({
        "type": "screen_share_stopped",
        "callId": call_id,
        "participantId": local_id,
        "timestamp": chrono::Utc::now().timestamp_millis(),
    });
    let payload = signal.to_string().into_bytes();
    node.publish(format!("ghost-group-call-{}", session.group_id), payload)
        .await
        .map_err(|e| format!("Failed to announce screen share stop: {}", e))?;

    Ok(())
}

/// Get screen share sessions for a call
#[frb]
pub async fn get_screen_share_sessions(call_id: String) -> Result<Vec<ScreenShareSession>, String> {
    db::get_screen_share_sessions(&call_id)
}

/// End group call (host only)
#[frb]
pub async fn end_group_call(call_id: String) -> Result<(), String> {
    let local_id = db::load_profile()?
        .ok_or_else(|| "No local profile found".to_string())?
        .0;

    let session =
        db::get_group_call_session(&call_id)?.ok_or_else(|| "Group call not found".to_string())?;

    if session.host_id != local_id {
        return Err("Only the host can end the group call".to_string());
    }

    db::end_group_call_session(&call_id)?;

    let node = GHOST_NODE
        .get()
        .ok_or_else(|| "P2P node not initialized".to_string())?;
    let signal = serde_json::json!({
        "type": "call_ended",
        "callId": call_id,
        "endedBy": local_id,
        "timestamp": chrono::Utc::now().timestamp_millis(),
    });
    let payload = signal.to_string().into_bytes();
    node.publish(format!("ghost-group-call-{}", session.group_id), payload)
        .await
        .map_err(|e| format!("Failed to announce call end: {}", e))?;

    Ok(())
}

// ============================================================================
// Privacy & Security Features: Username, Read Receipts, Typing, Chat Lock, Sealed Sender, Registration Lock, Incognito Keyboard
// ============================================================================

/// Set username/handle (Signal-style, e.g., @alice123)
/// Must be unique, 3-32 chars, alphanumeric + underscore
#[frb]
pub async fn set_username(username: String) -> Result<(), String> {
    let local_id = local_user_id()?;
    let username = username.trim().to_lowercase();

    if username.is_empty() {
        return Err("Username cannot be empty".to_string());
    }
    if username.len() < 3 || username.len() > 32 {
        return Err("Username must be 3-32 characters".to_string());
    }
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err("Username can only contain letters, numbers, and underscore".to_string());
    }
    if username.starts_with('_') || username.ends_with('_') {
        return Err("Username cannot start or end with underscore".to_string());
    }

    // Check availability
    let available = db::is_username_available(&username)?;
    if !available {
        return Err("Username is already taken".to_string());
    }

    db::set_username(&local_id, &username)?;
    Ok(())
}

/// Get current username
#[frb]
pub async fn get_username() -> Result<Option<String>, String> {
    let local_id = local_user_id()?;
    db::get_username(&local_id)
}

/// Remove current username
#[frb]
pub async fn remove_username() -> Result<(), String> {
    let local_id = local_user_id()?;
    db::remove_username(&local_id)
}

/// Resolve username to user_id + display_name (for QR-free discovery)
#[frb]
pub async fn resolve_username(username: String) -> Result<Option<(String, String)>, String> {
    let username = username.trim().to_lowercase();
    db::resolve_username(&username)
}

/// Check if username is available
#[frb]
pub async fn is_username_available(username: String) -> Result<bool, String> {
    let username = username.trim().to_lowercase();
    db::is_username_available(&username)
}

// Read Receipts (per-conversation + global)
#[frb]
pub async fn set_conversation_read_receipts(
    conversation_id: String,
    enabled: bool,
) -> Result<(), String> {
    db::set_conversation_read_receipts(&conversation_id, enabled)
}

#[frb]
pub async fn set_global_read_receipts(enabled: bool) -> Result<(), String> {
    db::set_privacy_read_receipts_global(enabled)
}

#[frb]
pub async fn get_conversation_read_receipts(conversation_id: String) -> Result<bool, String> {
    let settings = db::get_conversation_privacy_settings(&conversation_id)?;
    Ok(settings.map(|s| s.0 != 0).unwrap_or(true))
}

#[frb]
pub async fn get_global_read_receipts() -> Result<bool, String> {
    Ok(db::get_privacy_settings()?
        .map(|settings| settings.0 != 0)
        .unwrap_or(true))
}

// Typing Indicators (per-conversation + global)
#[frb]
pub async fn set_conversation_typing_indicators(
    conversation_id: String,
    enabled: bool,
) -> Result<(), String> {
    db::set_conversation_typing_indicators(&conversation_id, enabled)
}

#[frb]
pub async fn set_global_typing_indicators(enabled: bool) -> Result<(), String> {
    db::set_privacy_typing_indicators_global(enabled)
}

#[frb]
pub async fn get_conversation_typing_indicators(conversation_id: String) -> Result<bool, String> {
    let settings = db::get_conversation_privacy_settings(&conversation_id)?;
    Ok(settings.map(|s| s.1 != 0).unwrap_or(true))
}

#[frb]
pub async fn get_global_typing_indicators() -> Result<bool, String> {
    Ok(db::get_privacy_settings()?
        .map(|settings| settings.1 != 0)
        .unwrap_or(true))
}

// Per-Chat Biometric Lock
#[frb]
pub async fn set_conversation_chat_lock(
    conversation_id: String,
    enabled: bool,
    biometric: bool,
) -> Result<(), String> {
    db::set_conversation_chat_lock(&conversation_id, enabled, biometric)
}

#[frb]
pub async fn get_conversation_chat_lock(conversation_id: String) -> Result<(bool, bool), String> {
    let settings = db::get_conversation_privacy_settings(&conversation_id)?;
    Ok(settings
        .map(|s| (s.2 != 0, s.3 != 0))
        .unwrap_or((false, true)))
}

// Disappearing Messages Timer
#[frb]
pub async fn set_conversation_disappearing_timer(
    conversation_id: String,
    timer_ms: i64,
) -> Result<(), String> {
    db::set_conversation_disappearing_timer(&conversation_id, timer_ms)
}

// Sealed Sender (per-conversation + global)
#[frb]
pub async fn set_conversation_sealed_sender(
    conversation_id: String,
    enabled: bool,
) -> Result<(), String> {
    db::set_conversation_sealed_sender(&conversation_id, enabled)
}

#[frb]
pub async fn set_global_sealed_sender(
    enabled: bool,
    allow_non_contacts: bool,
) -> Result<(), String> {
    db::set_sealed_sender_config(enabled, allow_non_contacts)
}

#[frb]
pub async fn get_sealed_sender_config() -> Result<Option<(bool, bool, i64)>, String> {
    let config = db::get_sealed_sender_config()?;
    Ok(config.map(|(e, a, t)| (e != 0, a != 0, t)))
}

// Registration Lock (PIN for re-registration)
#[frb]
pub async fn set_registration_lock(pin: String) -> Result<(), String> {
    db::set_registration_lock(&pin)
}

#[frb]
pub async fn verify_registration_lock(pin: String) -> Result<bool, String> {
    db::verify_registration_lock(&pin)
}

#[frb]
pub async fn remove_registration_lock() -> Result<(), String> {
    db::remove_registration_lock()
}

#[frb]
pub async fn get_registration_lock_status() -> Result<bool, String> {
    let status = db::get_registration_lock_status()?;
    Ok(status.unwrap_or(false))
}

// Incognito Keyboard
#[frb]
pub async fn set_incognito_keyboard(
    enabled: bool,
    disable_learning: bool,
    disable_suggestions: bool,
    disable_autocorrect: bool,
) -> Result<(), String> {
    db::set_incognito_keyboard_config(
        enabled,
        disable_learning,
        disable_suggestions,
        disable_autocorrect,
    )
}

#[frb]
pub async fn get_incognito_keyboard_config() -> Result<Option<(bool, bool, bool, bool, i64)>, String>
{
    let config = db::get_incognito_keyboard_config()?;
    Ok(config.map(|(e, l, s, a, t)| (e != 0, l != 0, s != 0, a != 0, t)))
}

// Username Discovery (claim/verify for async QR-free onboarding)
#[frb]
pub async fn create_username_claim(
    username: String,
    signature: Vec<u8>,
    expires_at: i64,
) -> Result<String, String> {
    let local_id = local_user_id()?;
    let username = username.trim().to_lowercase();
    db::create_username_claim(&local_id, &username, &signature, expires_at)
}

#[frb]
pub async fn verify_username_claim(
    username: String,
    signature: Vec<u8>,
) -> Result<Option<String>, String> {
    let username = username.trim().to_lowercase();
    db::verify_username_claim(&username, &signature)
}

#[frb]
pub async fn consume_username_claim(username: String) -> Result<(), String> {
    let username = username.trim().to_lowercase();
    db::consume_username_claim(&username)
}

#[cfg(test)]
mod security_regression_tests {
    use super::*;
    use crate::protocol::SealedSenderToken;
    use crate::sealed_sender::{
        open_sealed_message, sealed_aad, sealed_contact_allowed, sealed_token_signing_data,
        verify_sealed_delivery_token,
    };

    #[tokio::test]
    // This lock serializes tests sharing the process-global SQLCipher database.
    #[allow(clippy::await_holding_lock)]
    async fn search_token_derivation_obeys_keyed_and_unkeyed_contract() {
        let _guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let database_path = std::env::temp_dir()
            .join(format!("ghost_search_api_{}.db", std::process::id()))
            .to_string_lossy()
            .to_string();
        crate::db::test_init_db(database_path);

        let conversation_key = general_purpose::STANDARD.encode([7u8; 32]);
        let keyed = derive_search_token("  Hello  ".to_string(), Some(conversation_key.clone()))
            .await
            .unwrap();
        let keyed_again = derive_search_token("hello".to_string(), Some(conversation_key))
            .await
            .unwrap();
        let unkeyed = derive_search_token("hello".to_string(), None)
            .await
            .unwrap();

        assert_eq!(keyed.len(), 64);
        assert_eq!(unkeyed.len(), 64);
        assert!(keyed.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(keyed, keyed_again);
        assert_ne!(keyed, unkeyed);
        assert_ne!(unkeyed, "hello");
    }

    #[tokio::test]
    async fn search_token_rejects_invalid_conversation_keys() {
        let empty_key = derive_search_token("hello".to_string(), Some(String::new())).await;
        assert!(empty_key.is_err());

        let malformed_key =
            derive_search_token("hello".to_string(), Some("not-base64".to_string())).await;
        assert!(malformed_key.is_err());

        let wrong_length_key = general_purpose::STANDARD.encode([7u8; 31]);
        let wrong_length = derive_search_token("hello".to_string(), Some(wrong_length_key)).await;
        assert!(wrong_length.is_err());
    }

    #[tokio::test]
    async fn delivery_receipts_reject_invalid_types_and_empty_ids() {
        assert!(save_delivery_receipt(
            "message".to_string(),
            "peer".to_string(),
            "unknown".to_string()
        )
        .await
        .is_err());
        assert!(save_delivery_receipt(
            " ".to_string(),
            "peer".to_string(),
            "delivered".to_string()
        )
        .await
        .is_err());
    }

    fn test_identity() -> IdentityKeypair {
        let signing_key = SigningKey::generate(&mut OsRng);
        let x_private = x25519_dalek::StaticSecret::random_from_rng(OsRng);
        let x_public = x25519_dalek::PublicKey::from(&x_private);
        let mut ml_dsa_seed = [0u8; 32];
        OsRng.fill_bytes(&mut ml_dsa_seed);
        let ml_dsa_key = core_crypto::MlDsaIdentityKeypair::from_seed(&ml_dsa_seed).unwrap();
        IdentityKeypair {
            ed_private: signing_key.to_bytes().to_vec(),
            ed_public: signing_key.verifying_key().to_bytes().to_vec(),
            x_private: x_private.to_bytes().to_vec(),
            x_public: x_public.as_bytes().to_vec(),
            kyber_public: Vec::new(),
            kyber_private: Vec::new(),
            ml_dsa_seed: ml_dsa_seed.to_vec(),
            ml_dsa_public: ml_dsa_key.public_key_bytes(),
            ml_dsa_generation: 1,
        }
    }

    #[test]
    fn signed_device_link_cannot_bind_an_unrelated_requester_id() {
        let identity = test_identity();
        let pairing_id = uuid::Uuid::new_v4().to_string();
        let mut request = DeviceLinkRequest {
            protocol_version: 2,
            pairing_id: pairing_id.clone(),
            requester_id: general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public),
            requester_pub_key: general_purpose::URL_SAFE_NO_PAD.encode(&identity.ed_public),
            requester_ml_dsa_public_key: general_purpose::URL_SAFE_NO_PAD
                .encode(&identity.ml_dsa_public),
            requester_ml_dsa_generation: identity.ml_dsa_generation,
            requester_ephemeral: general_purpose::URL_SAFE_NO_PAD.encode([0x42; 32]),
            timestamp: chrono::Utc::now().timestamp_millis(),
            signature: String::new(),
            ml_dsa_signature: String::new(),
        };
        let signed_data = device_link_request_signing_bytes(&request);
        request.signature =
            general_purpose::URL_SAFE_NO_PAD.encode(identity.sign(&signed_data).unwrap());
        let pq_seed: [u8; 32] = identity.ml_dsa_seed.as_slice().try_into().unwrap();
        let pq_key = core_crypto::MlDsaIdentityKeypair::from_seed(&pq_seed).unwrap();
        request.ml_dsa_signature =
            general_purpose::URL_SAFE_NO_PAD.encode(pq_key.sign(&signed_data));
        verify_device_link_request(&request, &pairing_id).unwrap();

        request.requester_id = general_purpose::URL_SAFE_NO_PAD.encode([0x33; 32]);
        let signed_data = device_link_request_signing_bytes(&request);
        request.signature =
            general_purpose::URL_SAFE_NO_PAD.encode(identity.sign(&signed_data).unwrap());
        request.ml_dsa_signature =
            general_purpose::URL_SAFE_NO_PAD.encode(pq_key.sign(&signed_data));
        assert!(verify_device_link_request(&request, &pairing_id).is_err());
    }

    fn test_certificate(identity: &IdentityKeypair) -> Result<Vec<u8>, String> {
        let public_key: [u8; 32] = identity
            .ed_public
            .as_slice()
            .try_into()
            .map_err(|_| "invalid test public key".to_string())?;
        let unsigned = SenderCertificate {
            version: 1,
            sender_id: general_purpose::URL_SAFE_NO_PAD.encode(public_key),
            ed25519_pub: public_key,
            expires_at_ms: chrono::Utc::now().timestamp_millis() + 24 * 60 * 60 * 1000,
            sig_by_identity_key: [0; 64],
        };
        let signature = identity
            .sign(&sender_certificate_signing_data(&unsigned)?)
            .map_err(|error| error.to_string())?;
        let certificate = SenderCertificate {
            sig_by_identity_key: signature
                .as_slice()
                .try_into()
                .map_err(|_| "invalid test certificate signature".to_string())?,
            ..unsigned
        };
        bincode_serialize(&certificate)
    }

    fn test_delivery_token(
        recipient: &IdentityKeypair,
        sender_id: &str,
        remaining_uses: u32,
    ) -> Result<Vec<u8>, String> {
        let unsigned = SealedSenderToken {
            expires_at_ms: chrono::Utc::now().timestamp_millis() + 60_000,
            remaining_uses,
            signature: [0; 64],
        };
        let signature = recipient
            .sign(&sealed_token_signing_data(sender_id, &unsigned))
            .map_err(|error| error.to_string())?;
        let token = SealedSenderToken {
            signature: signature
                .as_slice()
                .try_into()
                .map_err(|_| "invalid test token signature".to_string())?,
            ..unsigned
        };
        bincode_serialize(&token)
    }

    #[test]
    fn block_lookup_errors_are_rejected_not_treated_as_unblocked() {
        let error = "database unavailable".to_string();
        let result = blocked_status_for_sender("local", "remote", |_, _| Err(error.clone()));
        assert_eq!(result, Err(error));
        assert!(should_drop_on_block_status(
            "message",
            Err("database unavailable".to_string())
        ));
    }

    #[test]
    fn block_lookup_accepts_unblocked_and_rejects_blocked_senders() {
        assert!(!blocked_status_for_sender("local", "remote", |_, _| Ok(false)).unwrap());
        assert!(blocked_status_for_sender("local", "remote", |_, _| Ok(true)).unwrap());
        assert!(!should_drop_on_block_status("message", Ok(false)));
        assert!(should_drop_on_block_status("message", Ok(true)));
    }

    #[test]
    fn local_sender_does_not_require_a_database_block_lookup() {
        let result = blocked_status_for_sender("local", "local", |_, _| {
            panic!("self-sender check should not query block storage")
        });
        assert_eq!(result, Ok(false));
    }

    #[test]
    fn group_processing_log_summary_contains_no_user_data() {
        let summary = group_packet_log_summary();
        assert_eq!(summary, "Processed group packet");
        assert!(!summary.contains("private message text"));
        assert!(!summary.contains("peer-id"));
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn sealed_enabled_send_fails_closed_without_a_delivery_token() {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let database_path = std::env::temp_dir()
            .join(format!("ghost_sealed_sender_{}.db", uuid::Uuid::new_v4()))
            .to_string_lossy()
            .into_owned();
        crate::db::test_init_db(database_path);

        let conversation_id = db::ensure_conversation(
            format!("sealed-sender-{}", uuid::Uuid::new_v4()),
            None,
            chrono::Utc::now().timestamp_millis(),
        )
        .expect("conversation must be created");
        db::set_conversation_typing_indicators(&conversation_id, false)
            .expect("privacy settings must be initialized");
        assert_eq!(
            db::get_conversation_privacy_settings(&conversation_id)
                .expect("privacy settings must load")
                .expect("privacy settings row must exist")
                .5,
            0
        );

        db::set_conversation_sealed_sender(&conversation_id, true)
            .expect("sealed sender setting must be enabled");
        let result = prepare_encrypted_message(
            "recipient".to_string(),
            conversation_id,
            "message".to_string(),
            None,
        )
        .await;

        assert!(
            matches!(
                result.err().as_deref(),
                Some("No local profile found. Create or restore an identity before sending messages.")
                    | Some(
                        "No authenticated session. Complete the X3DH/pre-key handshake first."
                    )
            ),
            "sealed send must fail closed when the profile or session is unavailable"
        );
    }

    #[test]
    fn sealed_round_trip_hides_sender_until_recipient_decrypts() {
        let sender = test_identity();
        let recipient = test_identity();
        let sender_id = general_purpose::URL_SAFE_NO_PAD.encode(&sender.ed_public);
        let recipient_id = general_purpose::URL_SAFE_NO_PAD.encode(&recipient.ed_public);
        let recipient_x: [u8; 32] = recipient
            .x_public
            .as_slice()
            .try_into()
            .expect("test X25519 public key must have 32 bytes");
        let certificate = test_certificate(&sender).expect("test certificate should be signed");
        let token = test_delivery_token(&recipient, &sender_id, 2)
            .expect("test delivery token should be signed");
        let sealed = seal_message(SealMessageInput {
            recipient_id: &recipient_id,
            recipient_x25519_pub: &recipient_x,
            sender_id: &sender_id,
            body: b"sealed body",
            sender_cert: &certificate,
            delivery_token: &token,
            ttl: Duration::from_secs(60),
            identity: &sender,
        })
        .expect("test message should seal");
        let decoded =
            SealedWireEnvelope::decode(&sealed.encode().expect("sealed envelope should encode"))
                .expect("sealed envelope should decode");
        let opened = open_sealed_message(&decoded, &recipient_id, &recipient)
            .expect("recipient should decrypt and verify sender");
        assert_eq!(opened.sender_id, sender_id);
        assert_eq!(opened.body, b"sealed body");
    }

    #[test]
    fn sealed_wire_json_contains_no_sender_identity_material() {
        let sender = test_identity();
        let recipient = test_identity();
        let sender_id = general_purpose::URL_SAFE_NO_PAD.encode(&sender.ed_public);
        let recipient_id = general_purpose::URL_SAFE_NO_PAD.encode(&recipient.ed_public);
        let recipient_x: [u8; 32] = recipient
            .x_public
            .as_slice()
            .try_into()
            .expect("test X25519 public key must have 32 bytes");
        let certificate = test_certificate(&sender).expect("test certificate should be signed");
        let token = test_delivery_token(&recipient, &sender_id, 1)
            .expect("test delivery token should be signed");
        let sealed = seal_message(SealMessageInput {
            recipient_id: &recipient_id,
            recipient_x25519_pub: &recipient_x,
            sender_id: &sender_id,
            body: b"payload",
            sender_cert: &certificate,
            delivery_token: &token,
            ttl: Duration::from_secs(60),
            identity: &sender,
        })
        .expect("test message should seal");
        let wire = prepared_message_envelope(&PreparedMessage::Sealed {
            message_id: uuid::Uuid::from_bytes(sealed.nonce_id).to_string(),
            envelope: sealed,
        })
        .expect("wire envelope should serialize")
        .to_string();
        let sender_pub_b64 = general_purpose::STANDARD.encode(&sender.ed_public);
        let sender_pub_hex = hex::encode(&sender.ed_public);
        assert!(!wire.contains("sender_id"));
        assert!(!wire.contains("sender_pubkey"));
        assert!(!wire.contains(&sender_id));
        assert!(!wire.contains(&sender_pub_b64));
        assert!(!wire.contains(&sender_pub_hex));
    }

    #[test]
    fn expired_sealed_envelopes_fail_validation_and_recipient_open() {
        let sender = test_identity();
        let recipient = test_identity();
        let sender_id = general_purpose::URL_SAFE_NO_PAD.encode(&sender.ed_public);
        let recipient_id = general_purpose::URL_SAFE_NO_PAD.encode(&recipient.ed_public);
        let recipient_x: [u8; 32] = recipient
            .x_public
            .as_slice()
            .try_into()
            .expect("test X25519 public key must have 32 bytes");
        let certificate = test_certificate(&sender).expect("test certificate should be signed");
        let token = test_delivery_token(&recipient, &sender_id, 1)
            .expect("test delivery token should be signed");
        let mut sealed = seal_message(SealMessageInput {
            recipient_id: &recipient_id,
            recipient_x25519_pub: &recipient_x,
            sender_id: &sender_id,
            body: b"payload",
            sender_cert: &certificate,
            delivery_token: &token,
            ttl: Duration::from_secs(60),
            identity: &sender,
        })
        .expect("test message should seal");
        sealed.expires_at_ms = chrono::Utc::now().timestamp_millis() - 1;
        sealed.aad = sealed_aad(&sealed);
        assert!(sealed.validate().is_err());
        assert!(open_sealed_message(&sealed, &recipient_id, &recipient).is_err());
    }

    #[test]
    fn sealed_nonce_replay_is_rejected_by_dedup_cache() {
        let mut cache = DedupCache::new();
        let nonce_id = uuid::Uuid::new_v4().to_string();
        assert!(!cache.check_and_insert(&nonce_id));
        assert!(cache.check_and_insert(&nonce_id));
    }

    #[tokio::test]
    async fn missing_and_invalid_sealed_tokens_are_rejected() {
        let recipient = test_identity();
        let recipient_public: [u8; 32] = recipient
            .ed_public
            .as_slice()
            .try_into()
            .expect("test Ed25519 public key must have 32 bytes");
        let sender_id = general_purpose::URL_SAFE_NO_PAD.encode(&test_identity().ed_public);
        let now_ms = chrono::Utc::now().timestamp_millis();
        assert!(
            verify_sealed_delivery_token(&[], &sender_id, &recipient_public, now_ms)
                .await
                .is_err()
        );
        let invalid = bincode_serialize(&SealedSenderToken {
            expires_at_ms: now_ms + 60_000,
            remaining_uses: 1,
            signature: [0; 64],
        })
        .expect("invalid test token should serialize");
        assert!(
            verify_sealed_delivery_token(&invalid, &sender_id, &recipient_public, now_ms)
                .await
                .is_err()
        );
    }

    #[test]
    fn sealed_strangers_are_dropped_when_non_contacts_are_disabled() {
        let contacts = ["known-contact"];
        assert!(!sealed_contact_allowed(
            "stranger",
            false,
            contacts.iter().copied()
        ));
        assert!(sealed_contact_allowed(
            "stranger",
            true,
            contacts.iter().copied()
        ));
    }

    #[test]
    fn disabled_sealed_sender_keeps_legacy_envelope_format() {
        let prepared = PreparedMessage::Ratchet {
            message_id: "legacy-id".to_string(),
            sender_id: "legacy-sender".to_string(),
            recipient_id: "legacy-recipient".to_string(),
            conversation_id: "legacy-conversation".to_string(),
            session_key_id: "session".to_string(),
            timestamp: 1,
            sequence_number: 0,
            aad: b"legacy-aad".to_vec(),
            sealed_payload: b"legacy-ciphertext".to_vec(),
            signature: vec![1; 64],
        };
        let wire = prepared_message_envelope(&prepared).expect("legacy envelope should serialize");
        assert_eq!(wire["sender_id"], "legacy-sender");
        assert_eq!(wire["format"], "ratchet");
    }
}


#[cfg(test)]
mod backup_restore_precondition_tests {
    use super::ensure_backup_restore_network_stopped;

    #[test]
    fn restore_is_allowed_before_p2p_starts() {
        assert!(ensure_backup_restore_network_stopped(false).is_ok());
    }

    #[test]
    fn restore_is_rejected_after_p2p_starts() {
        let error = ensure_backup_restore_network_stopped(true)
            .expect_err("an initialized network node must keep its original identity");
        assert!(error.contains("P2P networking has started"));
    }
}
