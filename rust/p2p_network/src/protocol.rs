use serde::{Deserialize, Serialize};

pub const MAX_MESSAGE_ENVELOPE_BYTES: usize = 512 * 1024;
pub const MAX_MESSAGE_PAYLOAD_BYTES: usize = crate::mailbox::MAX_ENVELOPE_BYTES;
const MAX_MESSAGE_ID_BYTES: usize = 128;
const MAX_SENDER_ID_BYTES: usize = 128;
const ED25519_SIGNATURE_BYTES: usize = 64;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MessageEnvelope {
    pub message_id: String,
    pub sender_id: String,
    pub sequence_number: u32,
    pub previous_chain_length: u32,
    pub ephemeral_dh_pub: [u8; 32],
    pub payload: Vec<u8>,
    pub signature: Vec<u8>,
}

impl MessageEnvelope {
    pub fn new(
        message_id: String,
        sender_id: String,
        sequence_number: u32,
        previous_chain_length: u32,
        ephemeral_dh_pub: [u8; 32],
        payload: Vec<u8>,
        signature: Vec<u8>,
    ) -> Self {
        Self {
            message_id,
            sender_id,
            sequence_number,
            previous_chain_length,
            ephemeral_dh_pub,
            payload,
            signature,
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.message_id.is_empty() || self.message_id.len() > MAX_MESSAGE_ID_BYTES {
            return Err("invalid message ID length");
        }
        if self.sender_id.is_empty() || self.sender_id.len() > MAX_SENDER_ID_BYTES {
            return Err("invalid sender ID length");
        }
        if self.payload.len() > MAX_MESSAGE_PAYLOAD_BYTES {
            return Err("payload exceeds payload size limit");
        }
        if self.signature.len() != ED25519_SIGNATURE_BYTES {
            return Err("invalid Ed25519 signature length");
        }
        Ok(())
    }
}

pub fn decode_message_envelope(bytes: &[u8]) -> Result<MessageEnvelope, String> {
    if bytes.len() > MAX_MESSAGE_ENVELOPE_BYTES {
        return Err("serialized message envelope exceeds size limit".to_string());
    }
    let envelope: MessageEnvelope =
        serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    envelope.validate().map_err(str::to_string)?;
    Ok(envelope)
}

/// KT gossip frame ceiling: the control-plane limit (scope §1).
pub const MAX_KT_STH_FRAME_BYTES: usize = 256 * 1024;
/// Maximum gossip `mirror_id` length in bytes (scope §2).
pub const MAX_MIRROR_ID_BYTES: usize = 64;
/// Ed25519 signature length in bytes.
pub const STH_SIGNATURE_BYTES: usize = 64;

/// Wire form of a signed tree head: mirrors `core_crypto::kt::sth::Sth`
/// field-for-field. The signature is a `Vec<u8>` (length-checked on decode)
/// because serde has no `Serialize` impl for `[u8; 64]`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct StoredSth {
    pub tree_size: u64,
    pub root: [u8; 32],
    pub timestamp_ms: u64,
    pub signature: Vec<u8>,
}

/// Gossip envelope for one mirror STH (scope §2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct KtSthEnvelope {
    pub mirror_id: Vec<u8>,
    pub sth: StoredSth,
}

impl StoredSth {
    /// Convert from the domain type.
    #[must_use]
    pub fn from_core(sth: &core_crypto::kt::sth::Sth) -> Self {
        Self {
            tree_size: sth.tree_size,
            root: sth.root,
            timestamp_ms: sth.timestamp_ms,
            signature: sth.signature.to_vec(),
        }
    }

    /// Convert to the domain type, enforcing field lengths.
    pub fn to_core(&self) -> Result<core_crypto::kt::sth::Sth, String> {
        if self.signature.len() != STH_SIGNATURE_BYTES {
            return Err("KT STH signature must be 64 bytes".to_string());
        }
        let mut signature = [0u8; STH_SIGNATURE_BYTES];
        signature.copy_from_slice(&self.signature);
        Ok(core_crypto::kt::sth::Sth {
            tree_size: self.tree_size,
            root: self.root,
            timestamp_ms: self.timestamp_ms,
            signature,
        })
    }
}

/// Encode an envelope with the bincode 2.x control codec.
pub fn encode_kt_envelope(envelope: &KtSthEnvelope) -> Result<Vec<u8>, String> {
    if envelope.mirror_id.is_empty() || envelope.mirror_id.len() > MAX_MIRROR_ID_BYTES {
        return Err("KT mirror id length out of range".to_string());
    }
    // Apply the same domain validation on encode and decode. Without this,
    // locally generated gossip frames could carry malformed signatures that
    // every peer would reject after decoding.
    envelope.sth.to_core()?;
    let bytes = bincode::serde::encode_to_vec(envelope, bincode::config::standard())
        .map_err(|error| error.to_string())?;
    if bytes.is_empty() || bytes.len() > MAX_KT_STH_FRAME_BYTES {
        return Err("KT gossip frame size out of range".to_string());
    }
    Ok(bytes)
}

/// Decode an envelope: size gate first, then codec, then field validation.
/// Trailing bytes are rejected so framing is unambiguous.
pub fn decode_kt_envelope(bytes: &[u8]) -> Result<KtSthEnvelope, String> {
    if bytes.is_empty() || bytes.len() > MAX_KT_STH_FRAME_BYTES {
        return Err("KT gossip frame size out of range".to_string());
    }
    let (envelope, read): (KtSthEnvelope, usize) =
        bincode::serde::decode_from_slice(bytes, bincode::config::standard())
            .map_err(|error| error.to_string())?;
    if read != bytes.len() {
        return Err("KT gossip frame has trailing bytes".to_string());
    }
    if envelope.mirror_id.is_empty() || envelope.mirror_id.len() > MAX_MIRROR_ID_BYTES {
        return Err("KT mirror id length out of range".to_string());
    }
    envelope.sth.to_core()?;
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use super::{
        decode_kt_envelope, decode_message_envelope, encode_kt_envelope, KtSthEnvelope,
        MessageEnvelope, StoredSth, MAX_MESSAGE_ENVELOPE_BYTES, MAX_MESSAGE_PAYLOAD_BYTES,
        MAX_MIRROR_ID_BYTES, STH_SIGNATURE_BYTES,
    };

    fn valid_envelope(payload: Vec<u8>) -> MessageEnvelope {
        MessageEnvelope::new(
            "message-id".to_string(),
            "sender-id".to_string(),
            1,
            0,
            [0; 32],
            payload,
            vec![0; 64],
        )
    }

    fn valid_kt_envelope() -> KtSthEnvelope {
        KtSthEnvelope {
            mirror_id: vec![1, 2, 3],
            sth: StoredSth {
                tree_size: 1,
                root: [7; 32],
                timestamp_ms: 123,
                signature: vec![0; STH_SIGNATURE_BYTES],
            },
        }
    }

    #[test]
    fn kt_envelope_round_trips_with_valid_signature() {
        let envelope = valid_kt_envelope();
        let encoded = encode_kt_envelope(&envelope).unwrap();
        assert!(encoded.len() <= super::MAX_KT_STH_FRAME_BYTES);
        assert_eq!(decode_kt_envelope(&encoded).unwrap(), envelope);
    }

    #[test]
    fn kt_encoder_rejects_invalid_signature_length() {
        let mut envelope = valid_kt_envelope();
        envelope.sth.signature.pop();
        assert_eq!(
            encode_kt_envelope(&envelope).unwrap_err(),
            "KT STH signature must be 64 bytes"
        );
    }

    #[test]
    fn kt_encoder_rejects_invalid_mirror_id_length() {
        let mut envelope = valid_kt_envelope();
        envelope.mirror_id = vec![1; MAX_MIRROR_ID_BYTES + 1];
        assert_eq!(
            encode_kt_envelope(&envelope).unwrap_err(),
            "KT mirror id length out of range"
        );
    }

    #[test]
    fn accepts_payload_at_size_limit_and_wire_json_fits() {
        let envelope = valid_envelope(vec![255; MAX_MESSAGE_PAYLOAD_BYTES]);
        assert!(envelope.validate().is_ok());
        let encoded = serde_json::to_vec(&envelope).unwrap();
        assert!(encoded.len() <= MAX_MESSAGE_ENVELOPE_BYTES);
        assert!(decode_message_envelope(&encoded).is_ok());
    }

    #[test]
    fn rejects_payload_above_size_limit() {
        let envelope = valid_envelope(vec![0; MAX_MESSAGE_PAYLOAD_BYTES + 1]);
        assert_eq!(
            envelope.validate(),
            Err("payload exceeds payload size limit")
        );
    }

    #[test]
    fn rejects_invalid_signature_length() {
        let mut envelope = valid_envelope(Vec::new());
        envelope.signature.pop();
        assert_eq!(envelope.validate(), Err("invalid Ed25519 signature length"));
    }

    #[test]
    fn rejects_oversized_wire_frame_before_json_decode() {
        let bytes = vec![b' '; MAX_MESSAGE_ENVELOPE_BYTES + 1];
        assert_eq!(
            decode_message_envelope(&bytes).unwrap_err(),
            "serialized message envelope exceeds size limit"
        );
    }
}
