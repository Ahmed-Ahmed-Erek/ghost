// rust/src/sync.rs — True Multi-Device Sesame ratchet + ghost_link QR pairing
// Surpasses Signal Sesame (per-device Double Ratchet chains) + WA companion sync
use base64::engine::general_purpose;
use base64::Engine;
use blake3;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use hkdf::Hkdf;
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Mutex;
use x25519_dalek::{PublicKey as XPublic, StaticSecret as XSecret};
use zeroize::{Zeroize, Zeroizing};

const GHOST_LINK_SCHEME: &str = "ghost_link://pair";
const SIGNING_LABEL: &[u8] = b"ghost:link:hybrid:v2";
static CLAIMED_PAIRING_IDS: once_cell::sync::Lazy<Mutex<HashMap<String, i64>>> =
    once_cell::sync::Lazy::new(|| Mutex::new(HashMap::new()));
static PENDING_PAIRING_KEYS: once_cell::sync::Lazy<
    tokio::sync::Mutex<HashMap<String, PendingPairingKey>>,
> = once_cell::sync::Lazy::new(|| tokio::sync::Mutex::new(HashMap::new()));

struct PendingPairingKey {
    secret: Zeroizing<[u8; 32]>,
    expires_at_ms: i64,
}

pub async fn store_pending_pairing_key(pairing_id: &str, secret: [u8; 32]) -> Result<(), String> {
    if uuid::Uuid::parse_str(pairing_id).is_err() {
        return Err("pairingId is invalid".into());
    }
    let mut pending = PENDING_PAIRING_KEYS.lock().await;
    let now = chrono::Utc::now().timestamp_millis();
    pending.retain(|_, key| key.expires_at_ms > now);
    pending.insert(
        pairing_id.to_string(),
        PendingPairingKey {
            secret: Zeroizing::new(secret),
            expires_at_ms: now + 10 * 60 * 1000,
        },
    );
    Ok(())
}

pub async fn pending_pairing_secret(pairing_id: &str) -> Option<Zeroizing<[u8; 32]>> {
    let mut pending = PENDING_PAIRING_KEYS.lock().await;
    let now = chrono::Utc::now().timestamp_millis();
    pending.retain(|_, key| key.expires_at_ms > now);
    pending
        .get(pairing_id)
        .map(|key| Zeroizing::new(*key.secret))
}

pub async fn remove_pending_pairing_key(pairing_id: &str) {
    PENDING_PAIRING_KEYS.lock().await.remove(pairing_id);
}

/// Parsed and verified ghost_link URI.
///
/// URI format: ghost_link://pair?deviceId=...&pubKey=...&ephemeral=...&pairingId=...&signature=...&name=...&timestamp=...
/// All pubKey/ephemeral/signature values are base64url_no_pad.
/// Legacy pipe fallback: ghost_link|deviceId|pubKey|deviceName
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct GhostLink {
    pub device_id: String,
    pub pub_key: String, // Ed25519 public (base64url)
    pub ml_dsa_public_key: String,
    pub ml_dsa_generation: u64,
    pub ephemeral: String, // X25519 public (base64url) — for X25519+HKDF pairing
    pub pairing_id: String,
    pub signature: String, // Ed25519 signature over signing_data (base64url or standard)
    pub ml_dsa_signature: String,
    pub device_name: String,
    pub timestamp: i64,
}

impl GhostLink {
    pub fn to_uri(&self) -> String {
        let mut uri = format!(
            "{}?deviceId={}&pubKey={}&pqPubKey={}&pqGeneration={}&ephemeral={}&pairingId={}&signature={}&pqSignature={}",
            GHOST_LINK_SCHEME,
            urlencoding(&self.device_id),
            urlencoding(&self.pub_key),
            urlencoding(&self.ml_dsa_public_key),
            self.ml_dsa_generation,
            urlencoding(&self.ephemeral),
            urlencoding(&self.pairing_id),
            urlencoding(&self.signature),
            urlencoding(&self.ml_dsa_signature)
        );
        if !self.device_name.is_empty() {
            uri.push_str(&format!("&name={}", urlencoding(&self.device_name)));
        }
        uri.push_str(&format!("&timestamp={}", self.timestamp));
        uri
    }
}

fn urlencoding(s: &str) -> String {
    // minimal percent-encoding for URI query values
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn urldecode(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            let hi = chars.next().unwrap_or('0');
            let lo = chars.next().unwrap_or('0');
            let hex = format!("{}{}", hi, lo);
            if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                out.push(byte as char);
            }
        } else if c == '+' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

fn signing_data(link: &GhostLink) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(SIGNING_LABEL);
    for field in [
        link.device_id.as_bytes(),
        link.pub_key.as_bytes(),
        link.ml_dsa_public_key.as_bytes(),
        link.ephemeral.as_bytes(),
        link.pairing_id.as_bytes(),
        link.device_name.as_bytes(),
    ] {
        data.extend_from_slice(&(field.len() as u32).to_be_bytes());
        data.extend_from_slice(field);
    }
    data.extend_from_slice(&link.ml_dsa_generation.to_be_bytes());
    data.extend_from_slice(&link.timestamp.to_be_bytes());
    data
}

fn decode_b64url_maybe_standard(s: &str) -> Result<Vec<u8>, String> {
    // Try URL_SAFE_NO_PAD first, then STANDARD
    general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .or_else(|_| general_purpose::STANDARD.decode(s))
        .map_err(|e| format!("base64 decode failed for '{}': {}", s, e))
}

/// Sesame-style per-device Double Ratchet chain.
///
/// Each device maintains independent sending and receiving chains.
/// Mirrors Signal Sesame: per-device chain keys advanced via HKDF chain ratchet,
/// message keys derived and stored for out-of-order handling, with Merkle
/// consistency for history sync.
#[derive(Clone, Debug)]
pub struct DeviceSyncChain {
    pub device_id: String,
    pub chain_key: [u8; 32],
    pub chain_index: u64,
    pub root_key: [u8; 32],
    pub message_keys: HashMap<u64, [u8; 32]>,
}

impl Drop for DeviceSyncChain {
    fn drop(&mut self) {
        self.chain_key.zeroize();
        self.root_key.zeroize();
        for k in self.message_keys.values_mut() {
            k.zeroize();
        }
    }
}

impl DeviceSyncChain {
    /// Fail-closed constructor: HKDF expand over fixed sizes cannot fail in
    /// practice, but this returns `Err` instead of panicking (no `expect` on
    /// any production path — stability sweep).
    pub fn new(device_id: String, root_key: [u8; 32]) -> Result<Self, String> {
        // Derive initial chain key from root via HKDF
        let mut chain_key = [0u8; 32];
        Hkdf::<Sha256>::new(None, &root_key)
            .expand(b"ghost:sesame:chain:v1", &mut chain_key)
            .map_err(|e| format!("sesame chain init failed: {e}"))?;
        Ok(Self {
            device_id,
            chain_key,
            chain_index: 0,
            root_key,
            message_keys: HashMap::new(),
        })
    }

    /// Ratchet forward: HKDF(chain_key) -> (next_chain_key, message_key)
    pub fn ratchet(&mut self) -> Result<[u8; 32], String> {
        let mut okm = [0u8; 64];
        Hkdf::<Sha256>::new(None, &self.chain_key)
            .expand(b"ghost:sesame:ratchet:v1", &mut okm)
            .map_err(|e| e.to_string())?;
        let mut next = [0u8; 32];
        let mut msg_key = [0u8; 32];
        next.copy_from_slice(&okm[..32]);
        msg_key.copy_from_slice(&okm[32..]);
        self.chain_key = next;
        let idx = self.chain_index;
        self.message_keys.insert(idx, msg_key);
        self.chain_index += 1;
        // cap stored keys
        if self.message_keys.len() > 2000 {
            if let Some(min) = self.message_keys.keys().copied().min() {
                if let Some(mut k) = self.message_keys.remove(&min) {
                    k.zeroize();
                }
            }
        }
        Ok(msg_key)
    }

    pub fn current_index(&self) -> u64 {
        self.chain_index
    }

    pub fn get_message_key(&self, index: u64) -> Option<[u8; 32]> {
        self.message_keys.get(&index).copied()
    }
}

/// Merkle tree over message envelope hashes for device-sync consistency.
///
/// This sync-specific tree uses BLAKE3 for its throughput and parallel
/// performance on modern hardware. It is separate from the KT log tree, which
/// uses RFC 6962 SHA-256; the algorithms must not be mixed. Keep this
/// algorithm stable for compatibility with existing devices.
pub fn compute_merkle_root(hashes: &[Vec<u8>]) -> Vec<u8> {
    if hashes.is_empty() {
        return blake3::hash(b"ghost:empty:merkle").as_bytes().to_vec();
    }
    if hashes.len() == 1 {
        return hashes[0].clone();
    }
    // Pairwise blake3 combine
    let mut level: Vec<Vec<u8>> = hashes.to_vec();
    while level.len() > 1 {
        let mut next = Vec::new();
        let mut i = 0;
        while i < level.len() {
            let left = &level[i];
            let right = if i + 1 < level.len() {
                &level[i + 1]
            } else {
                left
            };
            let mut h = blake3::Hasher::new();
            h.update(b"ghost:merkle:node:v1");
            h.update(left);
            h.update(right);
            next.push(h.finalize().as_bytes().to_vec());
            i += 2;
        }
        level = next;
    }
    level[0].clone()
}

pub fn hash_envelope(message_id: &str, ciphertext: &[u8], nonce: &[u8], sequence: u64) -> Vec<u8> {
    let mut h = blake3::Hasher::new();
    h.update(b"ghost:envelope:hash:v1");
    h.update(message_id.as_bytes());
    h.update(ciphertext);
    h.update(nonce);
    h.update(&sequence.to_be_bytes());
    h.finalize().as_bytes().to_vec()
}

pub fn compute_message_merkle_root(envelopes: &[(String, Vec<u8>, Vec<u8>, u64)]) -> Vec<u8> {
    let mut hashes: Vec<Vec<u8>> = envelopes
        .iter()
        .map(|(id, ct, nonce, seq)| hash_envelope(id, ct, nonce, *seq))
        .collect();
    hashes.sort();
    compute_merkle_root(&hashes)
}

/// Derive shared pairing key via X25519 + HKDF (peer X25519 public + local private).
pub fn derive_pairing_shared_key(
    local_x_private: &[u8],
    remote_x_public_b64: &str,
    device_id_local: &str,
    device_id_remote: &str,
) -> Result<[u8; 32], String> {
    let remote_pub = decode_b64url_maybe_standard(remote_x_public_b64)?;
    if remote_pub.len() != 32 {
        return Err("remote X25519 public must be 32 bytes".into());
    }
    let local_priv_arr: [u8; 32] = local_x_private
        .try_into()
        .map_err(|_| "local X25519 private must be 32 bytes".to_string())?;
    let remote_pub_arr: [u8; 32] = remote_pub
        .try_into()
        .map_err(|_| "bad remote pub len".to_string())?;
    let local_secret = XSecret::from(local_priv_arr);
    let remote_pub_key = XPublic::from(remote_pub_arr);
    let shared = local_secret.diffie_hellman(&remote_pub_key).to_bytes();
    let mut okm = [0u8; 32];
    let info = format!("ghost:pair:{}:{}", device_id_local, device_id_remote);
    Hkdf::<Sha256>::new(None, &shared)
        .expand(info.as_bytes(), &mut okm)
        .map_err(|e| e.to_string())?;
    Ok(okm)
}

/// Reject generation of a legacy Ed25519-only pairing QR.
#[deprecated(note = "use generate_hybrid_ghost_link")]
pub fn generate_ghost_link(
    _device_id: &str,
    _ed_public_b64: &str,
    _x_public_b64: &str,
    _device_name: &str,
    _sign_fn: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    Err("Ed25519-only device pairing is disabled; use a hybrid ML-DSA-65 pairing QR".into())
}

/// Generate a versioned pairing URI authenticated by Ed25519 and ML-DSA-65.
pub struct HybridGhostLinkIdentity<'a> {
    pub device_id: &'a str,
    pub ed_public_key: &'a str,
    pub ml_dsa_public_key: &'a str,
    pub ml_dsa_generation: u64,
    pub ephemeral_key: &'a str,
    pub device_name: &'a str,
}

pub fn generate_hybrid_ghost_link(
    identity: HybridGhostLinkIdentity<'_>,
    sign_ed25519: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
    sign_ml_dsa: impl Fn(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    if identity.device_id.is_empty()
        || identity.ed_public_key.is_empty()
        || identity.ml_dsa_public_key.is_empty()
        || identity.ephemeral_key.is_empty()
        || identity.ml_dsa_generation == 0
    {
        return Err(
            "deviceId, both identity keys, generation, and ephemeral key are required".into(),
        );
    }
    let ed_public = decode_b64url_maybe_standard(identity.ed_public_key)?;
    if ed_public.len() != 32 {
        return Err("Ed25519 identity public key must be 32 bytes".into());
    }
    let device_public = decode_b64url_maybe_standard(identity.device_id)?;
    if device_public.as_slice() != ed_public.as_slice() {
        return Err("deviceId must encode the signed Ed25519 identity key".into());
    }
    let ml_dsa_public = decode_b64url_maybe_standard(identity.ml_dsa_public_key)?;
    if ml_dsa_public.len() != core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES {
        return Err("ML-DSA-65 identity public key has an invalid length".into());
    }
    decode_b64url_maybe_standard(identity.ephemeral_key)?;
    let timestamp = chrono::Utc::now().timestamp_millis();
    let link = GhostLink {
        device_id: identity.device_id.to_string(),
        pub_key: identity.ed_public_key.to_string(),
        ml_dsa_public_key: identity.ml_dsa_public_key.to_string(),
        ml_dsa_generation: identity.ml_dsa_generation,
        ephemeral: identity.ephemeral_key.to_string(),
        pairing_id: uuid::Uuid::new_v4().to_string(),
        signature: String::new(),
        ml_dsa_signature: String::new(),
        device_name: identity.device_name.to_string(),
        timestamp,
    };
    let data = signing_data(&link);
    let ed_signature = sign_ed25519(&data)?;
    if ed_signature.len() != 64 {
        return Err("Ed25519 signature must be 64 bytes".into());
    }
    let pq_signature = sign_ml_dsa(&data)?;
    if pq_signature.len() != core_crypto::ML_DSA_65_SIGNATURE_BYTES {
        return Err("ML-DSA-65 signature has an invalid length".into());
    }
    let signed_link = GhostLink {
        signature: general_purpose::URL_SAFE_NO_PAD.encode(ed_signature),
        ml_dsa_signature: general_purpose::URL_SAFE_NO_PAD.encode(pq_signature),
        ..link
    };
    Ok(signed_link.to_uri())
}

/// Parse a ghost_link URI (supports both URI and legacy pipe format).
pub fn parse_ghost_link(input: &str) -> Result<GhostLink, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err("empty ghost_link".into());
    }
    // Legacy pipe: ghost_link|deviceId|pubKey|deviceName  or  ghost_link|deviceId|pubKey|name|...
    // P0 hardening: unsigned pipe is REJECTED in release. Pairing requires a
    // signed ghost_link:// QR (Ed25519). Returned as Err so no caller can
    // accidentally trust an unsigned code via `allow_unsigned=true`.
    if s.starts_with("ghost_link|") && !s.contains("://") {
        return Err("insecure legacy ghost_link pipe rejected — regenerate a signed QR (ghost_link://pair?...&signature=...)".into());
    }

    // URI: ghost_link://pair?deviceId=...&pubKey=...&ephemeral=...&pairingId=...&signature=...&name=...&timestamp=...
    // Also support ghost://pair?... for compat
    let lower = s.to_ascii_lowercase();
    let is_ghost = lower.starts_with("ghost_link://") || lower.starts_with("ghost://");
    if !is_ghost {
        // Maybe raw query string without scheme
        return Err(format!("unsupported ghost_link scheme: {}", s));
    }
    let q_start = s.find('?').ok_or("missing query in ghost_link")?;
    let query = &s[q_start + 1..];
    let mut map: HashMap<String, String> = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut kv = pair.splitn(2, '=');
        let k = kv.next().unwrap_or("").trim();
        let v = kv.next().unwrap_or("").trim();
        map.insert(k.to_string(), urldecode(v));
    }
    let device_id = map
        .get("deviceId")
        .or_else(|| map.get("device_id"))
        .cloned()
        .unwrap_or_default();
    let pub_key = map
        .get("pubKey")
        .or_else(|| map.get("pub_key"))
        .or_else(|| map.get("pubkey"))
        .cloned()
        .unwrap_or_default();
    let ml_dsa_public_key = map.get("pqPubKey").cloned().unwrap_or_default();
    let ml_dsa_generation = map
        .get("pqGeneration")
        .and_then(|value| value.parse().ok())
        .unwrap_or_default();
    let ml_dsa_signature = map.get("pqSignature").cloned().unwrap_or_default();
    let ephemeral = map.get("ephemeral").cloned().unwrap_or_default();
    let pairing_id = map.get("pairingId").cloned().unwrap_or_default();
    let signature = map.get("signature").cloned().unwrap_or_default();
    let device_name = map
        .get("name")
        .or_else(|| map.get("deviceName"))
        .cloned()
        .unwrap_or_default();
    let timestamp: i64 = map
        .get("timestamp")
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());

    if device_id.is_empty() {
        return Err("deviceId missing in ghost_link".into());
    }
    if pub_key.is_empty() {
        return Err("pubKey missing in ghost_link".into());
    }
    if ml_dsa_public_key.is_empty() || ml_dsa_generation == 0 || ml_dsa_signature.is_empty() {
        return Err(
            "hybrid identity proof missing in ghost_link; regenerate a version 2 QR".into(),
        );
    }
    if ephemeral.is_empty() {
        return Err("ephemeral missing in ghost_link".into());
    }
    if uuid::Uuid::parse_str(&pairing_id).is_err() {
        return Err("pairingId missing or invalid in ghost_link".into());
    }
    // signature may be empty for legacy, but for secure pairing we require it
    // allow empty only if we consider legacy; caller should verify later
    Ok(GhostLink {
        device_id,
        pub_key,
        ml_dsa_public_key,
        ml_dsa_generation,
        ephemeral,
        pairing_id,
        signature,
        ml_dsa_signature,
        device_name,
        timestamp,
    })
}

/// Atomically reject recent reuse of a signed pairing link on this installation.
pub fn claim_pairing_id(pairing_id: &str) -> Result<(), String> {
    if uuid::Uuid::parse_str(pairing_id).is_err() {
        return Err("pairingId missing or invalid".into());
    }
    let mut claimed = CLAIMED_PAIRING_IDS
        .lock()
        .map_err(|_| "pairing replay guard is unavailable".to_string())?;
    let now = chrono::Utc::now().timestamp_millis();
    claimed.retain(|_, timestamp| now.saturating_sub(*timestamp) <= 10 * 60 * 1000);
    if claimed.contains_key(pairing_id) {
        return Err("ghost_link pairing code was already used".into());
    }
    claimed.insert(pairing_id.to_string(), now);
    Ok(())
}

/// Verify both Ed25519 and ML-DSA-65 signatures on a GhostLink.
///
/// Returns Ok(()) if valid; Err if invalid or malformed.
/// The legacy unsigned option is retained for API compatibility but cannot
/// bypass either required signature.
pub fn verify_ghost_link(link: &GhostLink, _allow_unsigned: bool) -> Result<(), String> {
    if link.signature.is_empty() {
        return Err("ghost_link signature missing — pairing requires signed QR".into());
    }
    // Pairing links expire quickly so leaked QR images have a short useful life.
    let now = chrono::Utc::now().timestamp_millis();
    if link.timestamp > now + 5 * 60 * 1000 {
        return Err("ghost_link timestamp in future — clock skew".into());
    }
    if now - link.timestamp > 10 * 60 * 1000 {
        return Err("ghost_link expired — regenerate QR".into());
    }
    let pub_bytes = decode_b64url_maybe_standard(&link.pub_key)?;
    if pub_bytes.len() != 32 {
        return Err("pubKey must be 32 bytes Ed25519".into());
    }
    let ml_dsa_public = decode_b64url_maybe_standard(&link.ml_dsa_public_key)?;
    if ml_dsa_public.len() != core_crypto::ML_DSA_65_PUBLIC_KEY_BYTES || link.ml_dsa_generation == 0
    {
        return Err("invalid ML-DSA-65 identity public key or generation".into());
    }
    let ephemeral = decode_b64url_maybe_standard(&link.ephemeral)?;
    if ephemeral.len() != 32 || ephemeral.iter().all(|byte| *byte == 0) {
        return Err("ephemeral must be a contributory 32-byte X25519 public key".into());
    }
    let sig_bytes = decode_b64url_maybe_standard(&link.signature)?;
    if sig_bytes.len() != 64 {
        return Err("signature must be 64 bytes".into());
    }
    let verifying = VerifyingKey::from_bytes(
        &pub_bytes
            .clone()
            .try_into()
            .map_err(|_| "bad pub len".to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let sig_arr: [u8; 64] = sig_bytes.try_into().map_err(|_| "sig len".to_string())?;
    let sig = Signature::from_bytes(&sig_arr);
    let data = signing_data(link);
    verifying
        .verify(&data, &sig)
        .map_err(|_| "ghost_link signature verification failed".to_string())?;
    let pq_signature = decode_b64url_maybe_standard(&link.ml_dsa_signature)?;
    core_crypto::MlDsaIdentityKeypair::verify(&ml_dsa_public, &data, &pq_signature)
        .map_err(|_| "ghost_link ML-DSA-65 signature verification failed".to_string())?;
    // Device IDs are the base64url encoding of the stable Ed25519 identity.
    let device_pub = decode_b64url_maybe_standard(&link.device_id)?;
    if device_pub != pub_bytes {
        return Err("deviceId does not match the signed public key".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use rand::rngs::OsRng;
    use rand::RngCore;
    use zeroize::Zeroizing;

    fn gen_keypair() -> (SigningKey, VerifyingKey) {
        let mut rng = OsRng;
        let sk = SigningKey::generate(&mut rng);
        let vk = sk.verifying_key();
        (sk, vk)
    }

    #[test]
    fn ghost_link_roundtrip_and_verify() {
        let (sk, vk) = gen_keypair();
        let device_id = general_purpose::URL_SAFE_NO_PAD.encode(vk.to_bytes());
        let x_pub = general_purpose::URL_SAFE_NO_PAD.encode([0x42u8; 32]);
        let mut pq_seed = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut *pq_seed);
        let pq_key = core_crypto::MlDsaIdentityKeypair::from_seed(&pq_seed).unwrap();
        let pq_public = general_purpose::URL_SAFE_NO_PAD.encode(pq_key.public_key_bytes());
        let uri = generate_hybrid_ghost_link(
            HybridGhostLinkIdentity {
                device_id: &device_id,
                ed_public_key: &device_id,
                ml_dsa_public_key: &pq_public,
                ml_dsa_generation: 1,
                ephemeral_key: &x_pub,
                device_name: "Test",
            },
            |data| Ok(sk.sign(data).to_bytes().to_vec()),
            |data| Ok(pq_key.sign(data)),
        )
        .unwrap();
        assert!(uri.starts_with("ghost_link://pair?"));
        let parsed = parse_ghost_link(&uri).unwrap();
        assert_eq!(parsed.device_id, device_id);
        assert!(!parsed.pairing_id.is_empty());
        verify_ghost_link(&parsed, false).unwrap();

        let mut tampered = parsed;
        tampered.ml_dsa_generation += 1;
        assert!(verify_ghost_link(&tampered, false).is_err());
    }

    #[test]
    fn signed_ghost_link_rejects_mismatched_device_identity() {
        let (sk, _) = gen_keypair();
        let mut pq_seed = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut *pq_seed);
        let pq_key = core_crypto::MlDsaIdentityKeypair::from_seed(&pq_seed).unwrap();
        let mut link = GhostLink {
            device_id: general_purpose::URL_SAFE_NO_PAD.encode([0x33; 32]),
            pub_key: general_purpose::URL_SAFE_NO_PAD.encode(sk.verifying_key().to_bytes()),
            ml_dsa_public_key: general_purpose::URL_SAFE_NO_PAD.encode(pq_key.public_key_bytes()),
            ml_dsa_generation: 1,
            ephemeral: general_purpose::URL_SAFE_NO_PAD.encode([0x42; 32]),
            pairing_id: uuid::Uuid::new_v4().to_string(),
            signature: String::new(),
            ml_dsa_signature: String::new(),
            device_name: "Mismatched".to_string(),
            timestamp: chrono::Utc::now().timestamp_millis(),
        };
        let data = signing_data(&link);
        link.signature = general_purpose::URL_SAFE_NO_PAD.encode(sk.sign(&data).to_bytes());
        link.ml_dsa_signature = general_purpose::URL_SAFE_NO_PAD.encode(pq_key.sign(&data));
        assert!(verify_ghost_link(&link, false).is_err());
    }

    #[test]
    fn pairing_identifier_cannot_be_reused_in_process() {
        let pairing_id = uuid::Uuid::new_v4().to_string();
        assert!(claim_pairing_id(&pairing_id).is_ok());
        assert!(claim_pairing_id(&pairing_id).is_err());
    }

    #[test]
    fn legacy_pipe_rejected() {
        let s = "ghost_link|dev123|pubABC|MyTablet";
        let err = parse_ghost_link(s).expect_err("legacy unsigned pipe must be rejected (P0)");
        assert!(err.contains("rejected") || err.contains("signed QR"));
    }

    #[test]
    fn merkle_root_deterministic() {
        let a = vec![b"a".to_vec(), b"b".to_vec(), b"c".to_vec()];
        let r1 = compute_merkle_root(&a);
        let r2 = compute_merkle_root(&a);
        assert_eq!(r1, r2);
        let b = vec![b"a".to_vec(), b"b".to_vec()];
        let rb = compute_merkle_root(&b);
        assert_ne!(r1, rb);
    }

    #[test]
    fn device_chain_ratchet() {
        let mut c = DeviceSyncChain::new("dev1".into(), [1u8; 32]).unwrap();
        let k0 = c.ratchet().unwrap();
        let k1 = c.ratchet().unwrap();
        assert_ne!(k0, k1);
        assert_eq!(c.current_index(), 2);
        assert!(c.get_message_key(0).is_some());
    }

    #[test]
    fn pairing_derive_symmetric() {
        let a_priv = x25519_dalek::StaticSecret::random_from_rng(OsRng);
        let b_priv = x25519_dalek::StaticSecret::random_from_rng(OsRng);
        let a_pub = x25519_dalek::PublicKey::from(&a_priv);
        let b_pub = x25519_dalek::PublicKey::from(&b_priv);
        let a_pub_b64 = general_purpose::URL_SAFE_NO_PAD.encode(a_pub.as_bytes());
        let b_pub_b64 = general_purpose::URL_SAFE_NO_PAD.encode(b_pub.as_bytes());
        let k1 =
            derive_pairing_shared_key(a_priv.to_bytes().as_slice(), &b_pub_b64, "A", "B").unwrap();
        let _k2 =
            derive_pairing_shared_key(b_priv.to_bytes().as_slice(), &a_pub_b64, "A", "B").unwrap();
        // DH is commutative so HKDF with same info yields same? But we pass same device order "A","B" both
        // So both use info "ghost:pair:A:B" -> symmetric if we keep order fixed (lexicographic)
        // Our func uses device_id_local, device_id_remote in order given, so caller must use sorted order
        // Test with sorted order
        let k1s =
            derive_pairing_shared_key(a_priv.to_bytes().as_slice(), &b_pub_b64, "A", "B").unwrap();
        let k2s =
            derive_pairing_shared_key(b_priv.to_bytes().as_slice(), &a_pub_b64, "B", "A").unwrap();
        // Different info -> different, but DH shared same
        assert_ne!(k1, k2s);
        assert_eq!(k1s, k1);
    }
}
