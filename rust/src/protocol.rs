use anyhow::{anyhow, Result};
use bincode::config::{self, Config};
use bincode_compat::Options as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::Read as _;
use uuid::Uuid;

pub const PROTOCOL_VERSION: u8 = 1;
/// Wire codec version. Every bincode frame carries this byte before the codec
/// payload; v1 frames are rejected on the live path.
pub const WIRE_CODEC_VERSION: u8 = 2;
pub const MAX_PACKET_BYTES: usize = 1024 * 1024;
/// Tiered payload size separation for cryptographic control vs media.
/// Control frames (handshakes, commits, ratchets, text messages) are strictly
/// capped at 256 KiB to prevent OOM on untrusted P2P payloads. Media chunks
/// use a separate 8 MiB ceiling and must be handled via `bincode_deserialize_media`.
pub const MAX_CONTROL_FRAME_SIZE: u64 = 256 * 1024;
pub const MAX_MEDIA_CHUNK_SIZE: u64 = 8 * 1024 * 1024;
/// Deprecated single limit – retained for backwards compatibility, prefer tiered limits.
pub const MAX_NETWORK_FRAME_SIZE: u64 = MAX_CONTROL_FRAME_SIZE;
pub const MESSAGE_NONCE_BYTES: usize = 24;
pub const ED25519_SIGNATURE_BYTES: usize = 64;

/// bincode 2.x configuration for control-plane frames: fixed-int encoding
/// (byte-compatible with the legacy bincode 1.3 `with_fixint_encoding` writer
/// for all types used on the wire) with a compile-time 256 KiB output ceiling.
fn control_config() -> impl Config {
    config::standard()
        .with_fixed_int_encoding()
        .with_limit::<{ 256 * 1024 }>()
}

/// bincode 2.x configuration for media/file transport streams (8 MiB ceiling).
fn media_config() -> impl Config {
    config::standard()
        .with_fixed_int_encoding()
        .with_limit::<{ 8 * 1024 * 1024 }>()
}

/// Serialize a control-plane value with bincode 2.x (fixint, 256 KiB ceiling).
/// All new writes use this codec; see `WIRE_CODEC_VERSION`.
///
/// NOTE: bincode 2.x only enforces `Limit` on fixed-size writers, not on the
/// growable `Vec` writer used here, so the ceiling is enforced explicitly
/// after encoding (same bound the legacy v1 writer enforced inline).
pub fn bincode_serialize<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let payload = bincode::serde::encode_to_vec(value, control_config())
        .map_err(|e| format!("bincode serialization failed: {e}"))?;
    if payload.len() as u64 + 1 > MAX_CONTROL_FRAME_SIZE {
        return Err(format!(
            "payload {} bytes exceeds frame limit {}",
            payload.len() + 1,
            MAX_CONTROL_FRAME_SIZE
        ));
    }
    let mut bytes = Vec::with_capacity(payload.len() + 1);
    bytes.push(WIRE_CODEC_VERSION);
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

/// Serialize a media/file-transport value with bincode 2.x (8 MiB ceiling).
pub fn bincode_serialize_media<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let payload = bincode::serde::encode_to_vec(value, media_config())
        .map_err(|e| format!("bincode serialization failed: {e}"))?;
    if payload.len() as u64 + 1 > MAX_MEDIA_CHUNK_SIZE {
        return Err(format!(
            "payload {} bytes exceeds frame limit {}",
            payload.len() + 1,
            MAX_MEDIA_CHUNK_SIZE
        ));
    }
    let mut bytes = Vec::with_capacity(payload.len() + 1);
    bytes.push(WIRE_CODEC_VERSION);
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

fn bincode2_deserialize_control<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let (value, consumed) = bincode::serde::decode_from_slice(bytes, control_config())
        .map_err(|e| anyhow!("bincode deserialization failed: {e}"))?;
    if consumed != bytes.len() {
        return Err(anyhow!("bincode deserialization failed: trailing bytes"));
    }
    Ok(value)
}

fn bincode2_deserialize_media<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let (value, consumed) = bincode::serde::decode_from_slice(bytes, media_config())
        .map_err(|e| anyhow!("bincode deserialization failed: {e}"))?;
    if consumed != bytes.len() {
        return Err(anyhow!(
            "bincode media deserialization failed: trailing bytes"
        ));
    }
    Ok(value)
}

/// Core deserializer with explicit ceiling. All untrusted bincode paths must go
/// through this helper which rejects oversized frames *before* heap allocation
/// and enforces the same ceiling inside the codec.
///
/// Primary codec is bincode 2.x (fixint). Payloads written by app versions
/// < 7.8 fall back to the bounded bincode 1.3 reader so upgrades preserve
/// stored group/channel state.
pub fn bincode_deserialize_with_limit<T: DeserializeOwned>(bytes: &[u8], limit: u64) -> Result<T> {
    if bytes.first().copied() != Some(WIRE_CODEC_VERSION) {
        return Err(anyhow!("unsupported bincode wire codec version"));
    }
    if bytes.len() as u64 > limit {
        return Err(anyhow!(
            "payload {} bytes exceeds frame limit {}",
            bytes.len(),
            limit
        ));
    }
    let payload = &bytes[1..];
    if limit <= MAX_CONTROL_FRAME_SIZE {
        bincode2_deserialize_control(payload)
    } else {
        bincode2_deserialize_media(payload)
    }
}

/// Read locally persisted group/channel state written by either codec version.
/// This must not be used for network frames: legacy wire packets remain rejected.
pub fn bincode_deserialize_persisted<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.len() as u64 > MAX_CONTROL_FRAME_SIZE {
        return Err(anyhow!(
            "persisted state {} bytes exceeds frame limit {}",
            bytes.len(),
            MAX_CONTROL_FRAME_SIZE
        ));
    }

    if let Some(payload) = bytes.strip_prefix(&[WIRE_CODEC_VERSION]) {
        if let Ok((value, consumed)) =
            bincode::serde::decode_from_slice::<T, _>(payload, control_config())
        {
            if consumed == payload.len() {
                return Ok(value);
            }
        }
    }

    // Legacy fixed-int strings begin with their 64-bit length; a short string
    // can therefore start with the same byte as the v2 marker.
    bincode_compat::DefaultOptions::new()
        .with_fixint_encoding()
        .with_limit(MAX_CONTROL_FRAME_SIZE)
        .allow_trailing_bytes()
        .deserialize(bytes)
        .map_err(|error| anyhow!("persisted state deserialization failed: {error}"))
}

pub fn bincode_deserialize_from_with_limit<R: std::io::Read, T: DeserializeOwned>(
    reader: R,
    limit: u64,
) -> Result<T> {
    // Read only up to the configured ceiling before passing the frame to the
    // strict versioned network/state decoder.
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| anyhow!("bincode read failed: {e}"))?;
    bincode_deserialize_with_limit(&bytes, limit)
}

/// Deserialize control-plane frames (GroupCommit, Handshake, SessionRatchet,
/// text messages) – strict 256 KiB ceiling.
pub fn bincode_deserialize<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    bincode_deserialize_with_limit(bytes, MAX_CONTROL_FRAME_SIZE)
}

/// Convenience wrapper explicitly for control frames.
pub fn bincode_deserialize_control<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    bincode_deserialize_with_limit(bytes, MAX_CONTROL_FRAME_SIZE)
}

/// Deserialize media/file transport streams – 8 MiB ceiling exclusively for media.
pub fn bincode_deserialize_media<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    bincode_deserialize_with_limit(bytes, MAX_MEDIA_CHUNK_SIZE)
}

/// Reader variant for control frames.
pub fn bincode_deserialize_from<R: std::io::Read, T: DeserializeOwned>(mut reader: R) -> Result<T> {
    bincode_deserialize_from_with_limit(&mut reader, MAX_CONTROL_FRAME_SIZE)
}

/// Reader variant for media frames.
pub fn bincode_deserialize_from_media<R: std::io::Read, T: DeserializeOwned>(
    mut reader: R,
) -> Result<T> {
    bincode_deserialize_from_with_limit(&mut reader, MAX_MEDIA_CHUNK_SIZE)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum PacketType {
    Message = 1,
    DeliveryAck = 2,
    ReadReceipt = 3,
    SessionInit = 4,
    SessionAck = 5,
    GroupCommit = 6,
    // explicitly commit; unilateral rekey is rejected.
    RotationPropose = 7,
    RotationAck = 8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagePacket {
    pub version: u8,
    pub packet_type: PacketType,
    pub message_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub conversation_id: String,
    pub session_key_id: String,
    pub timestamp: i64,
    pub sequence_number: u64,
    pub aad: Vec<u8>,
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
    pub signature: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedWireEnvelope {
    pub version: u8,
    pub recipient_id: String,
    pub epoch_bucket: u64,
    pub ephemeral_x25519: [u8; 32],
    pub expires_at_ms: i64,
    pub nonce_id: [u8; 16],
    pub delivery_token: Vec<u8>,
    pub aad: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedPlaintext {
    pub sender_id: String,
    pub sender_ed25519_pub: [u8; 32],
    pub sender_cert: Vec<u8>,
    #[serde(with = "serde_array_64")]
    pub sender_sig: [u8; 64],
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenderCertificate {
    pub version: u8,
    pub sender_id: String,
    pub ed25519_pub: [u8; 32],
    pub expires_at_ms: i64,
    #[serde(with = "serde_array_64")]
    pub sig_by_identity_key: [u8; 64],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedSenderToken {
    pub expires_at_ms: i64,
    pub remaining_uses: u32,
    #[serde(with = "serde_array_64")]
    pub signature: [u8; 64],
}

mod serde_array_64 {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S>(value: &[u8; 64], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        value.as_slice().serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<[u8; 64], D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Vec::<u8>::deserialize(deserializer)?;
        value
            .try_into()
            .map_err(|_| serde::de::Error::custom("expected a 64-byte signature"))
    }
}

impl SealedWireEnvelope {
    pub const VERSION: u8 = 1;
    pub const MAX_CIPHERTEXT_BYTES: usize = MAX_CONTROL_FRAME_SIZE as usize;
    pub const MAX_TOKEN_BYTES: usize = 256;
    pub const MAX_AAD_BYTES: usize = 4096;
    pub const MAX_TTL_MS: i64 = 5 * 60 * 1000;

    pub fn validate(&self) -> Result<(), String> {
        let now = chrono::Utc::now().timestamp_millis();
        if self.version != Self::VERSION {
            return Err("Unsupported sealed envelope version".to_string());
        }
        validate_id("recipient_id", &self.recipient_id, false)
            .map_err(|error| error.to_string())?;
        if self.expires_at_ms <= now || self.expires_at_ms > now + Self::MAX_TTL_MS {
            return Err("Sealed envelope expired or exceeds maximum TTL".to_string());
        }
        if self.nonce_id[6] & 0xf0 != 0x40 || self.nonce_id[8] & 0xc0 != 0x80 {
            return Err("Sealed envelope nonce_id must be UUIDv4".to_string());
        }
        if self.delivery_token.is_empty() || self.delivery_token.len() > Self::MAX_TOKEN_BYTES {
            return Err("Invalid sealed delivery token size".to_string());
        }
        if self.aad.is_empty() || self.aad.len() > Self::MAX_AAD_BYTES {
            return Err("Invalid sealed envelope AAD size".to_string());
        }
        if self.ciphertext.is_empty() || self.ciphertext.len() > Self::MAX_CIPHERTEXT_BYTES {
            return Err("Invalid sealed ciphertext size".to_string());
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let bytes = bincode_serialize(self)?;
        if bytes.len() > Self::MAX_CIPHERTEXT_BYTES {
            return Err("Sealed envelope exceeds maximum size".to_string());
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > Self::MAX_CIPHERTEXT_BYTES {
            return Err("Invalid sealed envelope size".to_string());
        }
        // Reject unknown codec versions before handing attacker-controlled
        // bytes to the deserializer.
        if bytes[0] != WIRE_CODEC_VERSION {
            return Err("Invalid sealed envelope wire encoding".to_string());
        }
        let (envelope, consumed): (Self, usize) =
            bincode::serde::decode_from_slice(&bytes[1..], control_config())
                .map_err(|error| format!("Invalid sealed envelope: {error}"))?;
        if consumed + 1 != bytes.len() {
            return Err("Invalid sealed envelope wire encoding".to_string());
        }
        envelope.validate()?;
        Ok(envelope)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInitPacket {
    pub version: u8,
    pub packet_type: PacketType,
    pub session_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub identity_public: Vec<u8>,
    pub identity_x25519_public: Vec<u8>,
    pub signed_prekey_public: Vec<u8>,
    pub ephemeral_public: Vec<u8>,
    pub signed_prekey_id: String,
    pub one_time_prekey_id: Option<String>,
    pub kyber_ciphertext: Vec<u8>,
    pub timestamp: i64,
    pub signature: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionAckPacket {
    pub version: u8,
    pub packet_type: PacketType,
    pub session_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub timestamp: i64,
    pub accepted: bool,
    pub ratchet_public: Option<Vec<u8>>,
    pub signature: Vec<u8>,
}

/// with the peer's static X25519 identity is mixed with the old root, so the
/// new root has forward secrecy and both sides derive it without transmitting
/// secrets. `rotation_id` is a UUID that binds the HKDF transcript and makes
/// replays/overwrites explicit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotationProposePacket {
    pub version: u8,
    pub packet_type: PacketType,
    pub rotation_id: String,
    pub session_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub ephemeral_public: Vec<u8>,
    pub timestamp: i64,
    pub signature: Vec<u8>,
}

/// both sides keep the old root. `accepted=true` means the responder derived
/// and staged the new root and the initiator may commit on receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotationAckPacket {
    pub version: u8,
    pub packet_type: PacketType,
    pub rotation_id: String,
    pub session_id: String,
    pub sender_id: String,
    pub recipient_id: String,
    pub timestamp: i64,
    pub accepted: bool,
    pub signature: Vec<u8>,
}

fn validate_wire_packet_size(size: usize, field: &str) -> Result<()> {
    if size == 0 || size > MAX_PACKET_BYTES {
        return Err(anyhow!("Invalid {field} size"));
    }
    Ok(())
}

impl SessionInitPacket {
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        let mut unsigned = self.clone();
        unsigned.signature.clear();
        bincode_serialize(&unsigned)
            .map_err(|error| anyhow!("Session init signing serialization failed: {error}"))
    }

    pub fn verify_signature(&self, identity_public: &[u8]) -> Result<()> {
        self.validate()?;
        let public_key: [u8; 32] = identity_public
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 identity public key length"))?;
        let verifying_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|error| anyhow!("Invalid Ed25519 identity public key: {error}"))?;
        let signature_bytes: [u8; ED25519_SIGNATURE_BYTES] =
            self.signature
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("Invalid session init signature length"))?;
        verifying_key
            .verify(
                &self.signing_bytes()?,
                &Signature::from_bytes(&signature_bytes),
            )
            .map_err(|_| anyhow!("Session init signature verification failed"))
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != PROTOCOL_VERSION || self.packet_type != PacketType::SessionInit {
            return Err(anyhow!("Invalid session init packet header"));
        }
        validate_session_id(&self.session_id)?;
        validate_id("sender_id", &self.sender_id, false)?;
        validate_id("recipient_id", &self.recipient_id, false)?;
        validate_id("signed_prekey_id", &self.signed_prekey_id, false)?;
        if let Some(id) = &self.one_time_prekey_id {
            validate_id("one_time_prekey_id", id, false)?;
        }
        if self.identity_public.len() != 32
            || self.identity_x25519_public.len() != 32
            || self.signed_prekey_public.len() != 32
            || self.ephemeral_public.len() != 32
        {
            return Err(anyhow!("Session public keys must be 32 bytes"));
        }
        if self.kyber_ciphertext.len() != crate::crypto::kyber::KYBER768_CIPHERTEXT_BYTES {
            return Err(anyhow!("Invalid Kyber768 ciphertext length"));
        }
        if self.timestamp <= 0 || self.signature.len() != ED25519_SIGNATURE_BYTES {
            return Err(anyhow!("Invalid session init timestamp or signature"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes =
            bincode_serialize(self).map_err(|error| anyhow!("Serialization failed: {error}"))?;
        validate_wire_packet_size(bytes.len(), "session init packet")?;
        Ok(bytes)
    }
}

impl SessionAckPacket {
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        let mut unsigned = self.clone();
        unsigned.signature.clear();
        bincode_serialize(&unsigned)
            .map_err(|error| anyhow!("Session ack signing serialization failed: {error}"))
    }

    pub fn verify_signature(&self, identity_public: &[u8]) -> Result<()> {
        self.validate()?;
        let public_key: [u8; 32] = identity_public
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 identity public key length"))?;
        let verifying_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|error| anyhow!("Invalid Ed25519 identity public key: {error}"))?;
        let signature_bytes: [u8; ED25519_SIGNATURE_BYTES] =
            self.signature
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("Invalid session ack signature length"))?;
        verifying_key
            .verify(
                &self.signing_bytes()?,
                &Signature::from_bytes(&signature_bytes),
            )
            .map_err(|_| anyhow!("Session ack signature verification failed"))
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != PROTOCOL_VERSION || self.packet_type != PacketType::SessionAck {
            return Err(anyhow!("Invalid session ack packet header"));
        }
        validate_session_id(&self.session_id)?;
        validate_id("sender_id", &self.sender_id, false)?;
        validate_id("recipient_id", &self.recipient_id, false)?;
        if self.timestamp <= 0 || self.signature.len() != ED25519_SIGNATURE_BYTES {
            return Err(anyhow!("Invalid session ack timestamp or signature"));
        }
        if let Some(ratchet_public) = &self.ratchet_public {
            if ratchet_public.len() != 32 {
                return Err(anyhow!("Invalid responder ratchet public key"));
            }
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes =
            bincode_serialize(self).map_err(|error| anyhow!("Serialization failed: {error}"))?;
        validate_wire_packet_size(bytes.len(), "session ack packet")?;
        Ok(bytes)
    }
}

impl RotationProposePacket {
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        let mut unsigned = self.clone();
        unsigned.signature.clear();
        bincode_serialize(&unsigned)
            .map_err(|error| anyhow!("Rotation propose signing serialization failed: {error}"))
    }

    pub fn verify_signature(&self, identity_public: &[u8]) -> Result<()> {
        self.validate()?;
        let public_key: [u8; 32] = identity_public
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 identity public key length"))?;
        let verifying_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|error| anyhow!("Invalid Ed25519 identity public key: {error}"))?;
        let signature_bytes: [u8; ED25519_SIGNATURE_BYTES] =
            self.signature
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("Invalid rotation propose signature length"))?;
        verifying_key
            .verify(
                &self.signing_bytes()?,
                &Signature::from_bytes(&signature_bytes),
            )
            .map_err(|_| anyhow!("Rotation propose signature verification failed"))
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != PROTOCOL_VERSION || self.packet_type != PacketType::RotationPropose {
            return Err(anyhow!("Invalid rotation propose packet header"));
        }
        validate_id("rotation_id", &self.rotation_id, true)?;
        validate_id("session_id", &self.session_id, false)?;
        validate_id("sender_id", &self.sender_id, false)?;
        validate_id("recipient_id", &self.recipient_id, false)?;
        if self.ephemeral_public.len() != 32 {
            return Err(anyhow!("Rotation ephemeral key must be 32 bytes"));
        }
        if self.timestamp <= 0 || self.signature.len() != ED25519_SIGNATURE_BYTES {
            return Err(anyhow!("Invalid rotation propose timestamp or signature"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes =
            bincode_serialize(self).map_err(|error| anyhow!("Serialization failed: {error}"))?;
        validate_wire_packet_size(bytes.len(), "rotation propose packet")?;
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Invalid packet size"));
        }
        let packet: Self = bincode_deserialize(bytes)
            .map_err(|error| anyhow!("Packet deserialization failed: {error}"))?;
        packet.validate()?;
        Ok(packet)
    }
}

impl RotationAckPacket {
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        let mut unsigned = self.clone();
        unsigned.signature.clear();
        bincode_serialize(&unsigned)
            .map_err(|error| anyhow!("Rotation ack signing serialization failed: {error}"))
    }

    pub fn verify_signature(&self, identity_public: &[u8]) -> Result<()> {
        self.validate()?;
        let public_key: [u8; 32] = identity_public
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 identity public key length"))?;
        let verifying_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|error| anyhow!("Invalid Ed25519 identity public key: {error}"))?;
        let signature_bytes: [u8; ED25519_SIGNATURE_BYTES] =
            self.signature
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("Invalid rotation ack signature length"))?;
        verifying_key
            .verify(
                &self.signing_bytes()?,
                &Signature::from_bytes(&signature_bytes),
            )
            .map_err(|_| anyhow!("Rotation ack signature verification failed"))
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != PROTOCOL_VERSION || self.packet_type != PacketType::RotationAck {
            return Err(anyhow!("Invalid rotation ack packet header"));
        }
        validate_id("rotation_id", &self.rotation_id, true)?;
        validate_id("session_id", &self.session_id, false)?;
        validate_id("sender_id", &self.sender_id, false)?;
        validate_id("recipient_id", &self.recipient_id, false)?;
        if self.timestamp <= 0 || self.signature.len() != ED25519_SIGNATURE_BYTES {
            return Err(anyhow!("Invalid rotation ack timestamp or signature"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes =
            bincode_serialize(self).map_err(|error| anyhow!("Serialization failed: {error}"))?;
        validate_wire_packet_size(bytes.len(), "rotation ack packet")?;
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Invalid packet size"));
        }
        let packet: Self = bincode_deserialize(bytes)
            .map_err(|error| anyhow!("Packet deserialization failed: {error}"))?;
        packet.validate()?;
        Ok(packet)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupCommitPacket {
    pub version: u8,
    pub packet_type: PacketType,
    pub group_id: String,
    pub sender_id: String,
    pub epoch: u64,
    pub commit: Vec<u8>,
    pub welcome: Option<Vec<u8>>,
    pub signature: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MlsWireKind {
    Proposal,
    Commit,
    Welcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MlsWirePacket {
    pub kind: MlsWireKind,
    pub payload: Vec<u8>,
}

impl GroupCommitPacket {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::decode_with_verification(bytes, None)
    }

    pub fn decode_with_verification(
        bytes: &[u8],
        sender_public_key: Option<&[u8]>,
    ) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Invalid packet size"));
        }
        let packet: Self = bincode_deserialize(bytes)
            .map_err(|error| anyhow!("Packet deserialization failed: {error}"))?;
        packet.validate()?;

        if let Some(pk) = sender_public_key {
            packet.verify_signature(pk)?;
        }

        Ok(packet)
    }

    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        let mut unsigned = self.clone();
        unsigned.signature.clear();
        bincode_serialize(&unsigned)
            .map_err(|error| anyhow!("Group commit signing serialization failed: {error}"))
    }

    pub fn verify_signature(&self, identity_public: &[u8]) -> Result<()> {
        self.validate()?;
        let public_key: [u8; 32] = identity_public
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 identity public key length"))?;
        let verifying_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|error| anyhow!("Invalid Ed25519 identity public key: {error}"))?;
        let signature_bytes: [u8; ED25519_SIGNATURE_BYTES] =
            self.signature
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("Invalid group commit signature length"))?;
        verifying_key
            .verify(
                &self.signing_bytes()?,
                &Signature::from_bytes(&signature_bytes),
            )
            .map_err(|_| anyhow!("Group commit signature verification failed"))
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != PROTOCOL_VERSION {
            return Err(anyhow!("Unsupported protocol version: {}", self.version));
        }
        if self.packet_type != PacketType::GroupCommit {
            return Err(anyhow!("Invalid packet type for group commit"));
        }
        validate_id("group_id", &self.group_id, false)?;
        validate_id("sender_id", &self.sender_id, false)?;
        if self.epoch == 0 {
            return Err(anyhow!("Group epoch must be greater than zero"));
        }
        if self.commit.is_empty() || self.commit.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Invalid group commit size"));
        }
        if self
            .welcome
            .as_ref()
            .is_some_and(|welcome| welcome.len() > MAX_PACKET_BYTES)
        {
            return Err(anyhow!("Invalid group welcome size"));
        }
        if self.signature.len() != ED25519_SIGNATURE_BYTES {
            return Err(anyhow!("Signature must be 64 bytes"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes =
            bincode_serialize(self).map_err(|error| anyhow!("Serialization failed: {error}"))?;
        if bytes.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Serialized packet exceeds the size limit"));
        }
        Ok(bytes)
    }
}

impl MessagePacket {
    pub fn validate(&self) -> Result<()> {
        if self.version != PROTOCOL_VERSION {
            return Err(anyhow!("Unsupported protocol version: {}", self.version));
        }
        if self.packet_type != PacketType::Message {
            return Err(anyhow!("MessagePacket must contain a message packet type"));
        }
        validate_id("message_id", &self.message_id, true)?;
        validate_id("sender_id", &self.sender_id, false)?;
        validate_id("recipient_id", &self.recipient_id, false)?;
        validate_id("conversation_id", &self.conversation_id, false)?;
        validate_id("session_key_id", &self.session_key_id, false)?;
        if self.timestamp <= 0 {
            return Err(anyhow!("Timestamp must be positive"));
        }
        if self.nonce.len() != MESSAGE_NONCE_BYTES {
            return Err(anyhow!("Nonce must be 24 bytes"));
        }
        if self.signature.len() != ED25519_SIGNATURE_BYTES {
            return Err(anyhow!("Signature must be 64 bytes"));
        }
        if self.ciphertext.is_empty() {
            return Err(anyhow!("Ciphertext cannot be empty"));
        }
        if self.ciphertext.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Ciphertext exceeds the packet size limit"));
        }
        if self.aad.is_empty() {
            return Err(anyhow!("Associated data cannot be empty"));
        }
        if self.aad.len() > 4096 {
            return Err(anyhow!("Associated data exceeds the packet size limit"));
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes = bincode_serialize(self)
            .map_err(|error| anyhow!("Packet serialization failed: {error}"))?;
        if bytes.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Serialized packet exceeds the size limit"));
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::decode_with_verification(bytes, None)
    }

    pub fn decode_with_verification(
        bytes: &[u8],
        sender_public_key: Option<&[u8]>,
    ) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Invalid packet size"));
        }
        let packet: Self = bincode_deserialize(bytes)
            .map_err(|error| anyhow!("Packet deserialization failed: {error}"))?;
        packet.validate()?;

        if let Some(pk) = sender_public_key {
            packet.verify_signature(pk)?;
        }

        Ok(packet)
    }

    pub fn decode_with_required_verification(
        bytes: &[u8],
        sender_public_key: Option<&[u8]>,
    ) -> Result<Self> {
        let sender_public_key =
            sender_public_key.ok_or_else(|| anyhow!("Trusted sender public key is required"))?;
        Self::decode_with_verification(bytes, Some(sender_public_key))
    }

    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        let mut unsigned = self.clone();
        unsigned.signature.clear();
        bincode_serialize(&unsigned)
            .map_err(|error| anyhow!("Message packet signing serialization failed: {error}"))
    }

    pub fn verify_signature(&self, identity_public: &[u8]) -> Result<()> {
        self.validate()?;
        let public_key: [u8; 32] = identity_public
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 identity public key length"))?;
        let verifying_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|error| anyhow!("Invalid Ed25519 identity public key: {error}"))?;
        let signature_bytes: [u8; ED25519_SIGNATURE_BYTES] =
            self.signature
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("Invalid message packet signature length"))?;
        verifying_key
            .verify(
                &self.signing_bytes()?,
                &Signature::from_bytes(&signature_bytes),
            )
            .map_err(|_| anyhow!("Message packet signature verification failed"))
    }
}

fn validate_session_id(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 256 {
        return Err(anyhow!("session_id is empty or too long"));
    }
    if value.chars().any(|character| character.is_control()) {
        return Err(anyhow!("session_id contains control characters"));
    }
    let candidate = value.strip_prefix("session_").unwrap_or(value);
    if candidate.is_empty() {
        return Err(anyhow!("session_id is empty after the session_ prefix"));
    }
    Uuid::parse_str(candidate).map_err(|error| anyhow!("Invalid session_id: {error}"))?;
    Ok(())
}

fn validate_id(field: &str, value: &str, require_uuid: bool) -> Result<()> {
    if value.is_empty() || value.len() > 256 {
        return Err(anyhow!("{field} is empty or too long"));
    }
    if value.chars().any(|character| character.is_control()) {
        return Err(anyhow!("{field} contains control characters"));
    }
    if require_uuid {
        Uuid::parse_str(value).map_err(|error| anyhow!("Invalid {field}: {error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_packet() -> MessagePacket {
        MessagePacket {
            version: PROTOCOL_VERSION,
            packet_type: PacketType::Message,
            message_id: Uuid::new_v4().to_string(),
            sender_id: "sender-key".to_string(),
            recipient_id: "recipient-key".to_string(),
            conversation_id: "conversation-key".to_string(),
            session_key_id: "session-key".to_string(),
            timestamp: 1,
            sequence_number: 0,
            aad: b"ghost:message:v1".to_vec(),
            nonce: vec![7; MESSAGE_NONCE_BYTES],
            ciphertext: vec![8; 32],
            signature: vec![9; ED25519_SIGNATURE_BYTES],
        }
    }

    #[test]
    fn packet_round_trip_preserves_authenticated_fields() {
        let packet = valid_packet();
        let encoded = packet.encode().expect("valid packet must encode");
        let decoded = MessagePacket::decode(&encoded).expect("encoded packet must decode");
        assert_eq!(decoded, packet);
    }

    #[test]
    fn packet_rejects_wrong_nonce_length() {
        let mut packet = valid_packet();
        packet.nonce.pop();
        assert!(packet.validate().is_err());
    }

    #[test]
    fn packet_rejects_empty_associated_data() {
        let mut packet = valid_packet();
        packet.aad.clear();
        assert!(packet.validate().is_err());
    }

    #[test]
    fn packet_rejects_unsupported_version() {
        let mut packet = valid_packet();
        packet.version = PROTOCOL_VERSION + 1;
        assert!(packet.validate().is_err());
    }

    #[test]
    fn packet_rejects_non_uuid_message_id() {
        let mut packet = valid_packet();
        packet.message_id = "message".to_string();
        assert!(packet.validate().is_err());
    }

    #[test]
    fn message_packet_signature_rejects_field_tampering() {
        use ed25519_dalek::{Signer, SigningKey};

        let signing_key = SigningKey::from_bytes(&[11u8; 32]);
        let mut packet = valid_packet();
        packet.timestamp = 1_700_000_000_000;
        packet.signature = signing_key
            .sign(&packet.signing_bytes().unwrap())
            .to_bytes()
            .to_vec();
        assert!(packet
            .verify_signature(signing_key.verifying_key().as_bytes())
            .is_ok());

        packet.ciphertext[0] ^= 1;
        assert!(packet
            .verify_signature(signing_key.verifying_key().as_bytes())
            .is_err());

        packet.ciphertext[0] ^= 1;
        packet.aad[0] ^= 1;
        assert!(packet
            .verify_signature(signing_key.verifying_key().as_bytes())
            .is_err());
    }

    #[test]
    fn network_decode_requires_a_trusted_key_and_valid_signature() {
        use ed25519_dalek::{Signer, SigningKey};

        let signing_key = SigningKey::from_bytes(&[12u8; 32]);
        let wrong_key = SigningKey::from_bytes(&[13u8; 32]);
        let mut packet = valid_packet();
        packet.timestamp = 1_700_000_000_000;
        packet.signature = signing_key
            .sign(&packet.signing_bytes().unwrap())
            .to_bytes()
            .to_vec();
        let encoded = packet.encode().unwrap();

        assert!(MessagePacket::decode_with_required_verification(&encoded, None).is_err());
        assert!(MessagePacket::decode_with_required_verification(
            &encoded,
            Some(wrong_key.verifying_key().as_bytes())
        )
        .is_err());
        assert_eq!(
            MessagePacket::decode_with_required_verification(
                &encoded,
                Some(signing_key.verifying_key().as_bytes())
            )
            .unwrap(),
            packet
        );
    }

    #[test]
    fn message_packet_rejects_truncated_and_oversized_payloads() {
        let packet = valid_packet();
        let encoded = packet.encode().unwrap();
        assert!(MessagePacket::decode(&encoded[..encoded.len() - 1]).is_err());

        let mut oversized = packet;
        oversized.ciphertext = vec![0; MAX_PACKET_BYTES + 1];
        assert!(oversized.validate().is_err());
    }

    #[test]
    fn session_init_rejects_invalid_public_key_length() {
        let packet = SessionInitPacket {
            version: PROTOCOL_VERSION,
            packet_type: PacketType::SessionInit,
            session_id: Uuid::new_v4().to_string(),
            sender_id: "sender".to_string(),
            recipient_id: "recipient".to_string(),
            identity_public: vec![1; 31],
            identity_x25519_public: vec![5; 32],
            signed_prekey_public: vec![6; 32],
            ephemeral_public: vec![2; 32],
            signed_prekey_id: "spk-1".to_string(),
            one_time_prekey_id: None,
            kyber_ciphertext: vec![3; 32],
            timestamp: 1,
            signature: vec![4; ED25519_SIGNATURE_BYTES],
        };
        assert!(packet.validate().is_err());
    }

    #[test]
    fn session_ack_round_trip_preserves_identity_fields() {
        let packet = SessionAckPacket {
            version: PROTOCOL_VERSION,
            packet_type: PacketType::SessionAck,
            session_id: Uuid::new_v4().to_string(),
            sender_id: "sender".to_string(),
            recipient_id: "recipient".to_string(),
            timestamp: 1,
            accepted: true,
            ratchet_public: Some(vec![4; 32]),
            signature: vec![4; ED25519_SIGNATURE_BYTES],
        };
        let encoded = packet.encode().unwrap();
        let decoded: SessionAckPacket = bincode_deserialize(&encoded).unwrap();
        assert_eq!(decoded, packet);
    }

    #[test]
    fn session_ack_signature_covers_all_fields() {
        use ed25519_dalek::{Signer, SigningKey};

        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let mut packet = SessionAckPacket {
            version: PROTOCOL_VERSION,
            packet_type: PacketType::SessionAck,
            session_id: Uuid::new_v4().to_string(),
            sender_id: "sender".to_string(),
            recipient_id: "recipient".to_string(),
            timestamp: 1,
            accepted: true,
            ratchet_public: Some(vec![4; 32]),
            signature: Vec::new(),
        };
        packet.signature = signing_key
            .sign(&packet.signing_bytes().unwrap())
            .to_bytes()
            .to_vec();
        assert!(packet
            .verify_signature(signing_key.verifying_key().as_bytes())
            .is_ok());
        packet.accepted = false;
        assert!(packet
            .verify_signature(signing_key.verifying_key().as_bytes())
            .is_err());
    }

    #[test]
    fn session_init_signature_covers_ephemeral_key() {
        use ed25519_dalek::{Signer, SigningKey};

        let signing_key = SigningKey::from_bytes(&[8u8; 32]);
        let mut packet = SessionInitPacket {
            version: PROTOCOL_VERSION,
            packet_type: PacketType::SessionInit,
            session_id: Uuid::new_v4().to_string(),
            sender_id: "sender".to_string(),
            recipient_id: "recipient".to_string(),
            identity_public: signing_key.verifying_key().as_bytes().to_vec(),
            identity_x25519_public: vec![5; 32],
            signed_prekey_public: vec![6; 32],
            ephemeral_public: vec![2; 32],
            signed_prekey_id: "spk-1".to_string(),
            one_time_prekey_id: Some("opk-1".to_string()),
            kyber_ciphertext: vec![3; crate::crypto::kyber::KYBER768_CIPHERTEXT_BYTES],
            timestamp: 1,
            signature: Vec::new(),
        };
        packet.signature = signing_key
            .sign(&packet.signing_bytes().unwrap())
            .to_bytes()
            .to_vec();
        assert!(packet
            .verify_signature(signing_key.verifying_key().as_bytes())
            .is_ok());
        packet.ephemeral_public[0] ^= 1;
        assert!(packet
            .verify_signature(signing_key.verifying_key().as_bytes())
            .is_err());
    }

    #[test]
    fn group_commit_rejects_zero_epoch() {
        let packet = GroupCommitPacket {
            version: PROTOCOL_VERSION,
            packet_type: PacketType::GroupCommit,
            group_id: "group-key".to_string(),
            sender_id: "sender-key".to_string(),
            epoch: 0,
            commit: vec![1],
            welcome: None,
            signature: vec![2; ED25519_SIGNATURE_BYTES],
        };
        assert!(packet.validate().is_err());
    }

    #[test]
    fn bincode_frame_has_mandatory_v2_prefix() {
        let packet = valid_packet();
        let encoded = bincode_serialize(&packet).expect("v2 serialize must succeed");
        assert_eq!(encoded[0], WIRE_CODEC_VERSION);
        let decoded: MessagePacket = bincode_deserialize(&encoded).expect("v2 frame must decode");
        assert_eq!(decoded, packet);
    }

    #[test]
    fn legacy_writer_is_rejected_by_live_reader() {
        let packet = valid_packet();
        let legacy_bytes =
            bincode_compat::serialize(&packet).expect("legacy serialize must succeed");
        assert!(bincode_deserialize::<MessagePacket>(&legacy_bytes).is_err());
    }

    #[test]
    fn sealed_envelope_rejects_unknown_wire_codec_before_deserialization() {
        let unsupported_version = WIRE_CODEC_VERSION.wrapping_add(1);
        let error = SealedWireEnvelope::decode(&[unsupported_version]).unwrap_err();
        assert_eq!(error, "Invalid sealed envelope wire encoding");
    }

    #[test]
    fn persisted_state_reader_accepts_bincode_v1_and_v2() {
        let packet = valid_packet();
        let current_bytes = bincode_serialize(&packet).expect("v2 serialize must succeed");
        let legacy_bytes = bincode_compat::serialize(&packet).expect("v1 serialize must succeed");
        let short_legacy_string =
            bincode_compat::serialize(&"hi").expect("legacy string serialize must succeed");

        assert_eq!(
            bincode_deserialize_persisted::<MessagePacket>(&current_bytes).unwrap(),
            packet
        );
        assert_eq!(
            bincode_deserialize_persisted::<MessagePacket>(&legacy_bytes).unwrap(),
            packet
        );
        assert_eq!(
            bincode_deserialize_persisted::<String>(&short_legacy_string).unwrap(),
            "hi"
        );
    }

    #[test]
    fn persisted_state_reader_rejects_oversized_input() {
        let bytes = vec![0; MAX_CONTROL_FRAME_SIZE as usize + 1];
        assert!(bincode_deserialize_persisted::<MessagePacket>(&bytes).is_err());
    }

    #[test]
    fn bincode_serialize_enforces_control_ceiling() {
        let mut packet = valid_packet();
        packet.ciphertext = vec![0u8; MAX_PACKET_BYTES + 1];
        assert!(bincode_serialize(&packet).is_err());
    }

    #[test]
    fn versioned_control_frames_reject_trailing_bytes() {
        let packet = valid_packet();
        let mut bytes = bincode_serialize(&packet).expect("control serialization must succeed");
        bytes.push(0);
        assert!(bincode_deserialize::<MessagePacket>(&bytes).is_err());
    }

    #[test]
    fn versioned_media_frames_reject_trailing_bytes() {
        let packet = valid_packet();
        let mut bytes = bincode_serialize_media(&packet).expect("media serialization must succeed");
        bytes.push(0);
        assert!(bincode_deserialize_media::<MessagePacket>(&bytes).is_err());
    }
}
