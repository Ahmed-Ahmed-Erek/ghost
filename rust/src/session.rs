use crate::crypto::IdentityKeypair;
use crate::protocol::{PacketType, SessionInitPacket, PROTOCOL_VERSION};
use anyhow::{anyhow, Result};
use base64::Engine;
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

// The legacy `crate::crypto::double_ratchet` module has been deleted.
use core_crypto::ratchet::DoubleRatchet;
use core_crypto::{validate_prekey_secrets, verify_prekey_bundle, PreKeyBundle, PreKeySecrets};
use x25519_dalek::{PublicKey as XPublic, StaticSecret as XSecret};

const SESSION_TIMEOUT: Duration = Duration::from_secs(3600);

#[derive(serde::Serialize, serde::Deserialize)]
struct TransferBundle {
    version: u8,
    sessions: Vec<TransferSession>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct TransferSession {
    peer_id: String,
    session_id: String,
    ratchet_state: Vec<u8>,
}

impl Drop for TransferSession {
    fn drop(&mut self) {
        self.ratchet_state.zeroize();
    }
}

/// `[0x43 'C'] [ratchet DH pub 32] [n BE 4] [pn BE 4] [aead blob (nonce24+ct)]`.
///
/// The aead blob is produced by `core_crypto::aead` (same primitive as every
pub const SEALED_FORMAT_CORE: u8 = 0x43;
const SEALED_FORMAT_SPQR: u8 = 0x45;

pub struct ActiveSession {
    pub ratchet: DoubleRatchet,
    pub session_id: String,
    pub sending_kyber_ct: Option<Vec<u8>>,
    pub ephemeral_public: Option<Vec<u8>>,
    pub created_at: Instant,
}

pub enum SessionState {
    PreKeyBundle {
        bundle: Box<PreKeyBundle>,
        our_ephemeral_sk: Option<Vec<u8>>,
    },
    Active(Box<ActiveSession>),
}

pub struct SessionManager {
    identity: IdentityKeypair,
    sessions: Arc<Mutex<HashMap<String, SessionState>>>,
    consumed_one_time_prekeys: Arc<Mutex<HashSet<Vec<u8>>>>,
    retired: AtomicBool,
}

fn to32(bytes: &[u8], field: &str) -> Result<[u8; 32]> {
    <[u8; 32]>::try_from(bytes).map_err(|_| anyhow!("{field} must be 32 bytes"))
}

const RATCHET_STATE_AAD: &[u8] = b"ghost:ratchet-state:v2";

fn derive_session_storage_key(
    identity_secret: &[u8],
    sender_id: &str,
    recipient_id: &str,
) -> Result<Zeroizing<[u8; 32]>> {
    let mut material = Zeroizing::new(Vec::with_capacity(
        identity_secret.len() + sender_id.len() + recipient_id.len(),
    ));
    material.extend_from_slice(identity_secret);
    material.extend_from_slice(sender_id.as_bytes());
    material.extend_from_slice(recipient_id.as_bytes());

    let mut storage_key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, &material)
        .expand(b"ghost:session-storage:v1", &mut *storage_key)
        .map_err(|error| anyhow!("Session key derivation failed: {error}"))?;
    Ok(storage_key)
}

fn seal_ratchet_state(ratchet: &DoubleRatchet, key: &[u8; 32]) -> Result<Vec<u8>> {
    let mut plaintext = Zeroizing::new(serde_json::to_vec(&ratchet.export_state()?)?);
    let encrypted = crate::crypto::encrypt_payload(key, &plaintext, RATCHET_STATE_AAD)?;
    plaintext.zeroize();

    let mut sealed = encrypted.nonce;
    sealed.extend_from_slice(&encrypted.ciphertext);
    Ok(sealed)
}

fn open_ratchet_state(sealed: &[u8], key: &[u8; 32]) -> Result<DoubleRatchet> {
    if sealed.len() <= crate::crypto::NONCE_LENGTH + 16 {
        return Err(anyhow!("Persisted ratchet state is truncated"));
    }
    let mut plaintext = Zeroizing::new(crate::crypto::decrypt_payload(
        key,
        &sealed[..crate::crypto::NONCE_LENGTH],
        &sealed[crate::crypto::NONCE_LENGTH..],
        RATCHET_STATE_AAD,
    )?);
    let state = serde_json::from_slice(&plaintext)
        .map_err(|error| anyhow!("Persisted ratchet state is invalid: {error}"))?;
    plaintext.zeroize();
    DoubleRatchet::from_state(state).map_err(Into::into)
}

struct EncodedRatchetState {
    root_key: Vec<u8>,
    chain_key: Vec<u8>,
    ratchet_state: Vec<u8>,
}

fn encode_active_session_state(
    identity_secret: &[u8],
    local_id: &str,
    peer_id: &str,
    active: &ActiveSession,
) -> Result<EncodedRatchetState> {
    let storage_key = derive_session_storage_key(identity_secret, local_id, peer_id)?;
    let root = crate::crypto::encrypt_payload(
        &*storage_key,
        &active.ratchet.root_key,
        b"ghost:session-root:v1",
    )
    .map_err(|error| anyhow!(error))?;
    let chain_key = Zeroizing::new(
        active
            .ratchet
            .send_chain
            .as_ref()
            .or(active.ratchet.recv_chain.as_ref())
            .ok_or_else(|| anyhow!("Ratchet has no initialized chain to persist"))?
            .key,
    );
    let chain_encrypted =
        crate::crypto::encrypt_payload(&*storage_key, &*chain_key, b"ghost:session-chain:v1")
            .map_err(|error| anyhow!(error))?;
    let mut root_sealed = root.nonce;
    root_sealed.extend_from_slice(&root.ciphertext);
    let mut chain_sealed = chain_encrypted.nonce;
    chain_sealed.extend_from_slice(&chain_encrypted.ciphertext);
    let ratchet_state = seal_ratchet_state(&active.ratchet, &storage_key)?;
    Ok(EncodedRatchetState {
        root_key: root_sealed,
        chain_key: chain_sealed,
        ratchet_state,
    })
}

fn persist_active_session_state(
    identity_secret: &[u8],
    local_id: &str,
    peer_id: &str,
    active: &ActiveSession,
) -> Result<()> {
    let encoded = encode_active_session_state(identity_secret, local_id, peer_id, active)?;
    crate::db::store_session_key_with_ratchet_state(
        active.session_id.clone(),
        local_id.to_string(),
        peer_id.to_string(),
        encoded.root_key,
        encoded.chain_key,
        encoded.ratchet_state,
        chrono::Utc::now().timestamp_millis(),
        chrono::Utc::now().timestamp_millis() + 30 * 24 * 3600 * 1000,
    )
    .map_err(|error| anyhow!(error))
}

fn encrypt_ratchet_frame(
    ratchet: &mut DoubleRatchet,
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    if plaintext.is_empty() {
        return Err(anyhow!("Plaintext cannot be empty"));
    }
    if ratchet.spqr_peer_key_ready() {
        return ratchet
            .encrypt_spqr(plaintext, aad)
            .map_err(|error| anyhow!("SPQR ratchet encrypt failed: {error}"));
    }
    let (blob, n, pn) = ratchet
        .encrypt(plaintext, aad)
        .map_err(|error| anyhow!("ratchet encrypt failed: {error}"))?;
    let dh_pub = ratchet.d_h_pub.to_bytes();
    let mut sealed = Vec::with_capacity(1 + 32 + 4 + 4 + blob.len());
    sealed.push(SEALED_FORMAT_CORE);
    sealed.extend_from_slice(&dh_pub);
    sealed.extend_from_slice(&n.to_be_bytes());
    sealed.extend_from_slice(&pn.to_be_bytes());
    sealed.extend_from_slice(&blob);
    Ok(sealed)
}

fn decrypt_ratchet_frame(
    ratchet: &mut DoubleRatchet,
    aad: &[u8],
    sealed_payload: &[u8],
) -> Result<Vec<u8>> {
    if sealed_payload.is_empty() {
        return Err(anyhow!("Payload too short"));
    }
    if sealed_payload[0] == SEALED_FORMAT_SPQR {
        return ratchet
            .decrypt_spqr(sealed_payload, aad)
            .map_err(|error| anyhow!("SPQR ratchet decrypt failed: {error}"));
    }
    if sealed_payload[0] != SEALED_FORMAT_CORE {
        return Err(anyhow!(
            "Unsupported sealed format: expected 0x43 core ratchet frame"
        ));
    }
    if sealed_payload.len() < 1 + 32 + 4 + 4 + 24 {
        return Err(anyhow!("Core sealed payload too short"));
    }
    let remote_arr: [u8; 32] = sealed_payload[1..33]
        .try_into()
        .map_err(|_| anyhow!("Invalid remote DH key"))?;
    let n = u32::from_be_bytes(
        sealed_payload[33..37]
            .try_into()
            .map_err(|_| anyhow!("Invalid sequence number"))?,
    );
    let pn = u32::from_be_bytes(
        sealed_payload[37..41]
            .try_into()
            .map_err(|_| anyhow!("Invalid previous-chain length"))?,
    );
    ratchet
        .decrypt(&sealed_payload[41..], &remote_arr, n, pn, aad)
        .map_err(|error| anyhow!("ratchet decrypt failed: {error}"))
}

impl SessionManager {
    pub fn new(identity: IdentityKeypair) -> Self {
        Self {
            identity,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            consumed_one_time_prekeys: Arc::new(Mutex::new(HashSet::new())),
            retired: AtomicBool::new(false),
        }
    }

    fn ensure_active(&self) -> Result<()> {
        if self.retired.load(Ordering::Acquire) {
            return Err(anyhow!("Session manager was replaced by backup restore"));
        }
        Ok(())
    }

    pub async fn retire(&self) {
        self.retired.store(true, Ordering::Release);
        let _consumed = self.consumed_one_time_prekeys.lock().await;
        let _sessions = self.sessions.lock().await;
    }

    pub fn resume(&self) {
        self.retired.store(false, Ordering::Release);
    }

    pub async fn restore_all_sessions(&self) -> Result<()> {
        self.ensure_active()?;
        self.restore_sessions_from(
            crate::db::get_active_session_keys().map_err(|error| anyhow!(error))?,
        )
        .await
    }

    pub async fn restore_sessions_from(
        &self,
        rows: Vec<crate::db::ActiveSessionRow>,
    ) -> Result<()> {
        self.ensure_active()?;
        let local_id =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&self.identity.ed_public);
        let mut restored = HashMap::new();
        for (session_id, sender_id, recipient_id, _root, _chain, state) in rows {
            if sender_id != local_id && recipient_id != local_id {
                continue;
            }
            let state = state.ok_or_else(|| {
                anyhow!("Session {session_id} for the active identity has no ratchet state")
            })?;
            let storage_key =
                derive_session_storage_key(&self.identity.ed_private, &sender_id, &recipient_id)
                    .map_err(|error| {
                        anyhow!("Unable to derive storage key for session {session_id}: {error}")
                    })?;
            let ratchet = open_ratchet_state(&state, &storage_key)
                .map_err(|error| anyhow!("Unable to restore session {session_id}: {error}"))?;

            let primary_peer = if sender_id == local_id {
                recipient_id.clone()
            } else {
                sender_id.clone()
            };

            let make_active = |ratchet: DoubleRatchet| ActiveSession {
                ratchet,
                session_id: session_id.clone(),
                sending_kyber_ct: None,
                ephemeral_public: None,
                created_at: Instant::now(),
            };

            let snapshot = ratchet.export_state()?;
            let primary = make_active(ratchet);
            restored.insert(
                primary_peer.clone(),
                SessionState::Active(Box::new(primary)),
            );

            if sender_id != primary_peer {
                let duplicate = DoubleRatchet::from_state(snapshot.clone())?;
                restored.insert(
                    sender_id.clone(),
                    SessionState::Active(Box::new(make_active(duplicate))),
                );
            }
            if recipient_id != primary_peer && recipient_id != sender_id {
                let duplicate = DoubleRatchet::from_state(snapshot.clone())?;
                restored.insert(
                    recipient_id.clone(),
                    SessionState::Active(Box::new(make_active(duplicate))),
                );
            }
        }
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        sessions.extend(restored);
        Ok(())
    }

    pub async fn persist_all_sessions(&self, local_id: &str) -> Result<()> {
        self.ensure_active()?;
        let sessions = self.sessions.lock().await;
        self.ensure_active()?;
        for (peer_id, state) in sessions.iter() {
            let SessionState::Active(active) = state else {
                continue;
            };
            persist_active_session_state(&self.identity.ed_private, local_id, peer_id, active)?;
        }
        Ok(())
    }

    /// Serialize established ratchet states for an encrypted companion-device
    /// transfer. Callers must encrypt the returned bytes before transport.
    pub async fn export_transfer_state(&self) -> Result<Zeroizing<Vec<u8>>> {
        self.ensure_active()?;
        let sessions = self.sessions.lock().await;
        self.ensure_active()?;
        let mut exported = Vec::new();
        for (peer_id, state) in sessions.iter() {
            let SessionState::Active(active) = state else {
                continue;
            };
            let ratchet_state = serde_json::to_vec(&active.ratchet.export_state()?)?;
            exported.push(TransferSession {
                peer_id: peer_id.clone(),
                session_id: active.session_id.clone(),
                ratchet_state,
            });
        }
        let bundle = TransferBundle {
            version: 1,
            sessions: exported,
        };
        let encoded = serde_json::to_vec(&bundle)?;
        Ok(Zeroizing::new(encoded))
    }

    /// Import previously validated ratchet states into this device's local
    /// session manager and persist them encrypted under its own storage key.
    pub async fn import_transfer_state(&self, local_id: &str, encoded: &[u8]) -> Result<usize> {
        self.ensure_active()?;
        if local_id.trim().is_empty() || encoded.is_empty() || encoded.len() > 8 * 1024 * 1024 {
            return Err(anyhow!(
                "Device-link session transfer has invalid size or identity"
            ));
        }
        let bundle: TransferBundle = serde_json::from_slice(encoded)
            .map_err(|error| anyhow!("Device-link session transfer is invalid: {error}"))?;
        if bundle.version != 1 || bundle.sessions.len() > 1000 {
            return Err(anyhow!(
                "Unsupported or oversized device-link session bundle"
            ));
        }

        let mut restored = HashMap::with_capacity(bundle.sessions.len());
        for mut transfer in bundle.sessions {
            if transfer.peer_id.trim().is_empty()
                || transfer.session_id.trim().is_empty()
                || transfer.ratchet_state.is_empty()
            {
                return Err(anyhow!(
                    "Device-link transfer contains an incomplete session"
                ));
            }
            let state = serde_json::from_slice(&transfer.ratchet_state)
                .map_err(|error| anyhow!("Transferred ratchet state is invalid: {error}"))?;
            transfer.ratchet_state.zeroize();
            let ratchet = DoubleRatchet::from_state(state)?;
            let active = ActiveSession {
                ratchet,
                session_id: transfer.session_id.clone(),
                sending_kyber_ct: None,
                ephemeral_public: None,
                created_at: Instant::now(),
            };
            if restored
                .insert(
                    transfer.peer_id.clone(),
                    SessionState::Active(Box::new(active)),
                )
                .is_some()
            {
                return Err(anyhow!(
                    "Device-link transfer contains duplicate peer sessions"
                ));
            }
        }

        let imported_count = restored.len();
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        if restored
            .keys()
            .any(|peer_id| sessions.contains_key(peer_id))
        {
            return Err(anyhow!(
                "Device-link transfer conflicts with an existing ratchet session"
            ));
        }
        for (peer_id, state) in &restored {
            let SessionState::Active(active) = state else {
                continue;
            };
            persist_active_session_state(&self.identity.ed_private, local_id, peer_id, active)?;
        }
        sessions.extend(restored);
        Ok(imported_count)
    }

    async fn apply_and_persist<T>(
        &self,
        peer_id: &str,
        local_id: &str,
        operation: impl FnOnce(&mut DoubleRatchet) -> Result<T>,
    ) -> Result<T> {
        self.ensure_active()?;
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        let active = match sessions.get_mut(peer_id) {
            Some(SessionState::Active(active)) => active,
            _ => return Err(anyhow!("Session not active")),
        };
        if active.created_at.elapsed() > SESSION_TIMEOUT {
            return Err(anyhow!("Session expired"));
        }

        let previous_state = active.ratchet.export_state()?;
        let result = operation(&mut active.ratchet)?;
        if let Err(persist_error) =
            persist_active_session_state(&self.identity.ed_private, local_id, peer_id, active)
        {
            active.ratchet = DoubleRatchet::from_state(previous_state).map_err(|restore_error| {
                anyhow!(
                    "Session persistence failed ({persist_error}); ratchet rollback failed ({restore_error})"
                )
            })?;
            return Err(anyhow!("Session persistence failed: {persist_error}"));
        }
        Ok(result)
    }

    pub async fn encrypt_and_persist(
        &self,
        peer_id: &str,
        local_id: &str,
        plaintext: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>> {
        self.apply_and_persist(peer_id, local_id, |ratchet| {
            encrypt_ratchet_frame(ratchet, plaintext, aad)
        })
        .await
    }

    pub async fn decrypt_and_persist(
        &self,
        peer_id: &str,
        local_id: &str,
        aad: &[u8],
        sealed_payload: &[u8],
    ) -> Result<Vec<u8>> {
        self.apply_and_persist(peer_id, local_id, |ratchet| {
            decrypt_ratchet_frame(ratchet, aad, sealed_payload)
        })
        .await
    }

    /// Decrypt a ratchet frame and atomically persist the message, durable
    /// deduplication claim, and advanced ratchet state in SQLCipher.
    // This protocol boundary intentionally accepts the complete authenticated mailbox envelope.
    // Keeping the fields explicit avoids an extra conversion layer at every caller.
    #[allow(clippy::too_many_arguments)]
    pub async fn decrypt_and_store_mailbox_message(
        &self,
        peer_id: &str,
        local_id: &str,
        aad: &[u8],
        sealed_payload: &[u8],
        message_id: &str,
        sender_id: &str,
        recipient_id: &str,
        conversation_id: &str,
        timestamp: i64,
        sequence_number: u64,
        signature: &[u8],
        session_key_id: &str,
    ) -> Result<(Vec<u8>, bool)> {
        self.ensure_active()?;
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        let active = match sessions.get_mut(peer_id) {
            Some(SessionState::Active(active)) => active,
            _ => return Err(anyhow!("Session not active")),
        };
        if active.created_at.elapsed() > SESSION_TIMEOUT {
            return Err(anyhow!("Session expired"));
        }
        if active.session_id != session_key_id {
            return Err(anyhow!(
                "Mailbox message session ID does not match active session"
            ));
        }

        let previous_state = active.ratchet.export_state()?;
        let plaintext = match decrypt_ratchet_frame(&mut active.ratchet, aad, sealed_payload) {
            Ok(plaintext) => plaintext,
            Err(error) => {
                active.ratchet = DoubleRatchet::from_state(previous_state)?;
                return Err(error);
            }
        };
        let encoded =
            match encode_active_session_state(&self.identity.ed_private, local_id, peer_id, active)
            {
                Ok(encoded) => encoded,
                Err(error) => {
                    active.ratchet = DoubleRatchet::from_state(previous_state)?;
                    return Err(error);
                }
            };
        let stored = crate::db::store_received_message_envelope(
            message_id,
            sender_id,
            recipient_id,
            conversation_id,
            timestamp,
            sequence_number,
            sealed_payload,
            signature,
            session_key_id,
            &plaintext,
            local_id,
            peer_id,
            &encoded.root_key,
            &encoded.chain_key,
            &encoded.ratchet_state,
        );
        match stored {
            Ok(true) => Ok((plaintext, true)),
            Ok(false) => {
                active.ratchet = DoubleRatchet::from_state(previous_state)?;
                Ok((Vec::new(), false))
            }
            Err(error) => {
                active.ratchet = DoubleRatchet::from_state(previous_state).map_err(
                    |restore_error| {
                        anyhow!(
                            "Inbox transaction failed ({error}); ratchet rollback failed ({restore_error})"
                        )
                    },
                )?;
                Err(anyhow!("Inbox transaction failed: {error}"))
            }
        }
    }

    ///
    /// The X3DH root becomes the DoubleRatchet root. Alice's ratchet is
    /// initialized only from the X3DH root. The responder's fresh ratchet
    /// public key is exchanged in the authenticated session ACK.
    pub async fn create_outbound(&self, peer_id: &str, bundle: PreKeyBundle) -> Result<()> {
        self.ensure_active()?;
        if peer_id.is_empty() {
            return Err(anyhow!("Peer ID cannot be empty"));
        }
        verify_prekey_bundle(&bundle)?;

        let alice_x_sec = to32(&self.identity.x_private, "initiator identity secret")?;
        let bob_x_pub = to32(&bundle.identity_x25519_pk, "recipient identity public")?;
        let bob_spk_pub = to32(&bundle.signed_prekey, "recipient signed prekey")?;
        let bob_ot_pub: Option<[u8; 32]> = bundle
            .one_time_prekey
            .as_deref()
            .map(|b| to32(b, "recipient one-time prekey"))
            .transpose()?;
        let bob_kyber_pub = bundle
            .kyber_pk
            .as_deref()
            .ok_or_else(|| anyhow!("Kyber768 public key is required"))?;

        // Fresh X3DH ephemeral (one-time, zeroized after use by core caller).
        let mut eph_sec = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut eph_sec);
        let eph_pub = *XPublic::from(&XSecret::from(eph_sec)).as_bytes();

        let (keys, kyber_ct) = core_crypto::initiate_hybrid_x3dh(
            &alice_x_sec,
            &eph_sec,
            &bob_x_pub,
            &bob_spk_pub,
            bob_ot_pub.as_ref(),
            bob_kyber_pub,
        )
        .map_err(|e| anyhow!("hybrid X3DH initiate failed: {e}"))?;
        // Best-effort wipe of the one-time ephemeral secret.
        use zeroize::Zeroize;
        eph_sec.zeroize();

        self.create_outbound_from_x3dh(
            peer_id,
            keys.root_key,
            bob_spk_pub,
            kyber_ct,
            eph_pub.to_vec(),
            bob_kyber_pub.to_vec(),
        )
        .await
        .map(|_| ())
    }

    pub async fn create_outbound_from_x3dh(
        &self,
        peer_id: &str,
        root_key: [u8; 32],
        remote_prekey: [u8; 32],
        kyber_ciphertext: Vec<u8>,
        ephemeral_public: Vec<u8>,
        remote_kyber_public: Vec<u8>,
    ) -> Result<String> {
        self.ensure_active()?;
        if peer_id.is_empty() {
            return Err(anyhow!("Peer ID cannot be empty"));
        }
        let mut ratchet = DoubleRatchet::new(root_key, true, Some(remote_prekey))?;
        ratchet.enable_spqr(
            self.identity.kyber_public.clone(),
            self.identity.kyber_private.clone(),
            Some(remote_kyber_public),
            root_key,
        )?;
        let session_id = format!("session_{}", Uuid::new_v4());
        let active = ActiveSession {
            ratchet,
            session_id: session_id.clone(),
            sending_kyber_ct: Some(kyber_ciphertext),
            ephemeral_public: Some(ephemeral_public),
            created_at: Instant::now(),
        };
        let local_id =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&self.identity.ed_public);
        persist_active_session_state(&self.identity.ed_private, &local_id, peer_id, &active)?;

        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        sessions.insert(peer_id.to_string(), SessionState::Active(Box::new(active)));
        Ok(session_id)
    }

    pub async fn create_session_init(
        &self,
        peer_id: &str,
        bundle: &PreKeyBundle,
    ) -> Result<SessionInitPacket> {
        self.ensure_active()?;
        if peer_id.is_empty() {
            return Err(anyhow!("Peer ID cannot be empty"));
        }
        verify_prekey_bundle(bundle)?;
        self.create_outbound(peer_id, bundle.clone()).await?;
        let sessions = self.sessions.lock().await;
        self.ensure_active()?;
        let active = match sessions.get(peer_id) {
            Some(SessionState::Active(active)) => active,
            _ => return Err(anyhow!("Outbound session was not created")),
        };
        let kyber_ciphertext = active
            .sending_kyber_ct
            .clone()
            .ok_or_else(|| anyhow!("Outbound Kyber ciphertext is missing"))?;
        let ephemeral_public = active
            .ephemeral_public
            .clone()
            .ok_or_else(|| anyhow!("Outbound ephemeral key is missing"))?;
        let mut packet = SessionInitPacket {
            version: PROTOCOL_VERSION,
            packet_type: PacketType::SessionInit,
            session_id: active.session_id.clone(),
            sender_id: base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(&self.identity.ed_public),
            recipient_id: peer_id.to_string(),
            identity_public: self.identity.ed_public.clone(),
            identity_x25519_public: self.identity.x_public.clone(),
            signed_prekey_public: bundle.signed_prekey.clone(),
            ephemeral_public,
            signed_prekey_id: bundle.signed_prekey_id.clone(),
            one_time_prekey_id: bundle.one_time_prekey_id.clone(),
            kyber_ciphertext,
            timestamp: chrono::Utc::now().timestamp_millis(),
            signature: Vec::new(),
        };
        packet.signature = self.identity.sign(&packet.signing_bytes()?)?;
        packet.verify_signature(&self.identity.ed_public)?;
        Ok(packet)
    }

    pub async fn process_incoming(
        &self,
        peer_id: &str,
        bundle: PreKeyBundle,
        kyber_ct: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.ensure_active()?;
        let _ = (peer_id, bundle, kyber_ct);
        Err(anyhow!(
            "Use process_incoming_authenticated for X3DH sessions"
        ))
    }

    pub async fn process_incoming_authenticated(
        &self,
        peer_id: &str,
        bundle: PreKeyBundle,
        secrets: &PreKeySecrets,
        initiator_identity_public: &[u8],
        initiator_ephemeral_public: &[u8],
        kyber_ct: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.ensure_active()?;
        if peer_id.is_empty() {
            return Err(anyhow!("Peer ID cannot be empty"));
        }
        verify_prekey_bundle(&bundle)?;
        validate_prekey_secrets(&bundle, secrets)?;
        let one_time_prekey = bundle.one_time_prekey.clone();
        let bob_x_sec = to32(&self.identity.x_private, "responder identity secret")?;
        let bob_spk_sec = to32(
            &secrets.signed_prekey_secret,
            "responder signed prekey secret",
        )?;
        let bob_ot_sec: Option<[u8; 32]> = secrets
            .one_time_prekey_secret
            .as_deref()
            .map(|b| to32(b, "responder one-time prekey secret"))
            .transpose()?;
        let alice_x_pub = to32(initiator_identity_public, "initiator identity public")?;
        let alice_eph_pub = to32(initiator_ephemeral_public, "initiator ephemeral public")?;
        let kyber_ct_bytes =
            kyber_ct.ok_or_else(|| anyhow!("Kyber ciphertext is required for hybrid X3DH"))?;

        // Rebuild our ML-KEM keypair from persisted material so core can
        // decapsulate the initiator's ciphertext with the SAME validation
        // (structural + functional) as every other core_crypto caller.
        let kyber_pair = core_crypto::identity::HybridKyberKeyPair::from_bytes(
            &self.identity.kyber_public,
            &self.identity.kyber_private,
        )
        .map_err(|e| anyhow!("local Kyber keypair invalid: {e}"))?;

        let keys = core_crypto::respond_hybrid_x3dh(
            &bob_x_sec,
            &bob_spk_sec,
            bob_ot_sec.as_ref(),
            &alice_x_pub,
            &alice_eph_pub,
            &kyber_pair,
            &kyber_ct_bytes,
        )
        .map_err(|e| anyhow!("hybrid X3DH respond failed: {e}"))?;

        // The signed prekey belongs only to X3DH. The first ratchet DH must be
        // a fresh ephemeral key that is returned in the ACK, while the SPK
        // secret is used only as the temporary initial recv-chain secret so
        // Alice and Bob derive the same first message keys.
        let mut ratchet = DoubleRatchet::new(keys.root_key, false, None)?;
        ratchet.enable_spqr(
            self.identity.kyber_public.clone(),
            self.identity.kyber_private.clone(),
            None,
            keys.root_key,
        )?;
        let spk_secret = XSecret::from(bob_spk_sec);
        let spk_public = XPublic::from(&spk_secret);
        ratchet.d_h_sec = spk_secret;
        ratchet.d_h_pub = spk_public;

        // Return a fresh ratchet key in the ACK so the next message uses a
        // real DH ratchet epoch rather than the X3DH signed prekey.
        let mut ack_dh_seed = [0u8; 32];
        let mut os_rng = rand::rngs::OsRng;
        os_rng.fill_bytes(&mut ack_dh_seed);
        let ack_dh_secret = XSecret::from(ack_dh_seed);
        ack_dh_seed.zeroize();
        let ack_dh_public = XPublic::from(&ack_dh_secret);
        let ratchet_public = ack_dh_public.to_bytes().to_vec();

        let mut consumed = if one_time_prekey.is_some() {
            Some(self.consumed_one_time_prekeys.lock().await)
        } else {
            None
        };
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        if let (Some(prekey), Some(consumed)) = (one_time_prekey, consumed.as_mut()) {
            if !consumed.insert(prekey) {
                return Err(anyhow!("One-time prekey has already been consumed"));
            }
        }
        sessions.insert(
            peer_id.to_string(),
            SessionState::Active(Box::new(ActiveSession {
                ratchet,
                session_id: Uuid::new_v4().to_string(),
                sending_kyber_ct: None,
                ephemeral_public: None,
                created_at: Instant::now(),
            })),
        );
        Ok(ratchet_public)
    }

    pub async fn complete_session_init(&self, peer_id: &str, ratchet_public: &[u8]) -> Result<()> {
        self.ensure_active()?;
        let remote = to32(ratchet_public, "responder ratchet public")?;
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        match sessions.get_mut(peer_id) {
            Some(SessionState::Active(active)) => {
                if active.ratchet.send_chain.is_some() {
                    return Ok(());
                }
                active
                    .ratchet
                    .initialize_send(remote)
                    .map_err(|e| anyhow!("ratchet initialization failed: {e}"))
            }
            _ => Err(anyhow!("Session not active")),
        }
    }

    pub async fn encrypt(&self, peer_id: &str, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        self.ensure_active()?;
        if plaintext.is_empty() {
            return Err(anyhow!("Plaintext cannot be empty"));
        }
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        match sessions
            .get_mut(peer_id)
            .ok_or_else(|| anyhow!("No session"))?
        {
            SessionState::Active(s) => {
                if s.created_at.elapsed() > SESSION_TIMEOUT {
                    return Err(anyhow!("Session expired"));
                }
                let (blob, n, pn) = s
                    .ratchet
                    .encrypt(plaintext, aad)
                    .map_err(|e| anyhow!("ratchet encrypt failed: {e}"))?;
                let dh_pub = s.ratchet.d_h_pub.to_bytes();
                let mut sealed = Vec::with_capacity(1 + 32 + 4 + 4 + blob.len());
                sealed.push(SEALED_FORMAT_CORE);
                sealed.extend_from_slice(&dh_pub);
                sealed.extend_from_slice(&n.to_be_bytes());
                sealed.extend_from_slice(&pn.to_be_bytes());
                sealed.extend_from_slice(&blob);
                Ok(sealed)
            }
            _ => Err(anyhow!("Session not active")),
        }
    }

    pub async fn decrypt(
        &self,
        peer_id: &str,
        aad: &[u8],
        sealed_payload: &[u8],
    ) -> Result<Vec<u8>> {
        self.ensure_active()?;
        if sealed_payload.is_empty() {
            return Err(anyhow!("Payload too short"));
        }
        let mut sessions = self.sessions.lock().await;
        self.ensure_active()?;
        match sessions
            .get_mut(peer_id)
            .ok_or_else(|| anyhow!("No session"))?
        {
            SessionState::Active(s) => {
                if s.created_at.elapsed() > SESSION_TIMEOUT {
                    return Err(anyhow!("Session expired"));
                }
                if sealed_payload[0] != SEALED_FORMAT_CORE {
                    return Err(anyhow!(
                        "Unsupported sealed format: expected 0x43 core ratchet frame"
                    ));
                }
                if sealed_payload.len() < 1 + 32 + 4 + 4 + 24 {
                    return Err(anyhow!("Core sealed payload too short"));
                }
                let remote_arr: [u8; 32] = sealed_payload[1..33]
                    .try_into()
                    .map_err(|_| anyhow!("Invalid remote DH key"))?;
                let n = u32::from_be_bytes(
                    sealed_payload[33..37]
                        .try_into()
                        .map_err(|_| anyhow!("Invalid sequence number"))?,
                );
                let pn = u32::from_be_bytes(
                    sealed_payload[37..41]
                        .try_into()
                        .map_err(|_| anyhow!("Invalid previous-chain length"))?,
                );
                let blob = &sealed_payload[41..];
                s.ratchet
                    .decrypt(blob, &remote_arr, n, pn, aad)
                    .map_err(|e| anyhow!("ratchet decrypt failed: {e}"))
            }
            _ => Err(anyhow!("Session not active")),
        }
    }

    pub async fn has_session(&self, peer_id: &str) -> bool {
        if self.ensure_active().is_err() {
            return false;
        }
        self.sessions.lock().await.contains_key(peer_id)
    }

    pub async fn ephemeral_public(&self, peer_id: &str) -> Option<Vec<u8>> {
        if self.ensure_active().is_err() {
            return None;
        }
        let sessions = self.sessions.lock().await;
        match sessions.get(peer_id) {
            Some(SessionState::Active(active)) => active.ephemeral_public.clone(),
            _ => None,
        }
    }

    pub async fn sending_kyber_ciphertext(&self, peer_id: &str) -> Option<Vec<u8>> {
        if self.ensure_active().is_err() {
            return None;
        }
        let sessions = self.sessions.lock().await;
        match sessions.get(peer_id) {
            Some(SessionState::Active(active)) => active.sending_kyber_ct.clone(),
            _ => None,
        }
    }

    pub async fn cleanup_expired(&self) {
        if self.ensure_active().is_err() {
            return;
        }
        self.sessions.lock().await.retain(|_, state| {
            if let SessionState::Active(s) = state {
                s.created_at.elapsed() < SESSION_TIMEOUT
            } else {
                true
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classical_0x43_frames_remain_interoperable() {
        let bob = DoubleRatchet::new([31u8; 32], false, None).unwrap();
        let bob_public = bob.d_h_pub.to_bytes();
        let mut alice = DoubleRatchet::new([31u8; 32], true, Some(bob_public)).unwrap();
        let mut bob = bob;
        let frame = encrypt_ratchet_frame(&mut alice, b"classical", b"frame-aad").unwrap();
        assert_eq!(frame.first(), Some(&SEALED_FORMAT_CORE));
        assert_eq!(
            decrypt_ratchet_frame(&mut bob, b"frame-aad", &frame).unwrap(),
            b"classical"
        );
    }

    #[tokio::test]
    async fn retired_manager_rejects_stale_operations_and_can_resume_after_rollback() {
        let manager = SessionManager::new(IdentityKeypair::new().unwrap());
        let ratchet = DoubleRatchet::new([41u8; 32], true, None).unwrap();
        manager.sessions.lock().await.insert(
            "peer".to_string(),
            SessionState::Active(Box::new(ActiveSession {
                ratchet,
                session_id: "session".to_string(),
                sending_kyber_ct: None,
                ephemeral_public: None,
                created_at: Instant::now(),
            })),
        );

        assert!(manager.has_session("peer").await);
        manager.retire().await;
        assert!(!manager.has_session("peer").await);
        assert!(manager.encrypt("peer", b"stale", &[]).await.is_err());

        manager.resume();
        assert!(manager.has_session("peer").await);
    }

    #[test]
    fn encrypted_ratchet_state_restores_chains_and_skipped_keys() {
        let bob = DoubleRatchet::new([37u8; 32], false, None).unwrap();
        let bob_pub = bob.d_h_pub.to_bytes();
        let mut alice = DoubleRatchet::new([37u8; 32], true, Some(bob_pub)).unwrap();
        let alice_pub = alice.d_h_pub.to_bytes();
        let mut bob = bob;

        let (first, first_n, _) = alice.encrypt(b"first", b"aad").unwrap();
        let (second, second_n, _) = alice.encrypt(b"second", b"aad").unwrap();
        assert_eq!(
            bob.decrypt(&second, &alice_pub, second_n, 0, b"aad")
                .unwrap(),
            b"second"
        );

        let storage_key = [41u8; 32];
        let sealed = seal_ratchet_state(&bob, &storage_key).unwrap();
        assert!(!sealed
            .windows(b"dh_secret".len())
            .any(|window| window == b"dh_secret"));
        assert!(open_ratchet_state(&sealed, &[42u8; 32]).is_err());

        let mut restored_bob = open_ratchet_state(&sealed, &storage_key).unwrap();
        assert_eq!(
            restored_bob
                .decrypt(&first, &alice_pub, first_n, 0, b"aad")
                .unwrap(),
            b"first"
        );
        let (reply, reply_n, reply_pn) = restored_bob.encrypt(b"reply", b"aad").unwrap();
        let bob_pub = restored_bob.d_h_pub.to_bytes();
        assert_eq!(
            alice
                .decrypt(&reply, &bob_pub, reply_n, reply_pn, b"aad")
                .unwrap(),
            b"reply"
        );
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn durable_restore_round_trip_and_invalid_ciphertext_do_not_mutate_state() -> Result<()> {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let db_path = std::env::temp_dir().join(format!(
            "ghost_restore_roundtrip_{}.db",
            uuid::Uuid::new_v4()
        ));
        crate::db::test_init_db(db_path.to_string_lossy().to_string());
        if let Some(db) = crate::db::get_db() {
            if let Ok(conn) = db.lock() {
                let _ = conn.execute("DELETE FROM session_keys", []);
            }
        }

        let alice = IdentityKeypair::new().unwrap();
        let bob = IdentityKeypair::new().unwrap();
        let alice_id = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&alice.ed_public);
        let alice_sm = Arc::new(SessionManager::new(alice.clone()));
        let bob_sm = Arc::new(SessionManager::new(bob.clone()));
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
                &alice.x_public,
                &ephemeral_public,
                Some(kyber_ct),
            )
            .await
            .unwrap();
        alice_sm
            .complete_session_init("bob", &bob_ratchet_public)
            .await
            .unwrap();

        let first = alice_sm
            .encrypt_and_persist("bob", &alice_id, b"first", b"aad")
            .await
            .unwrap();
        assert_eq!(first.first(), Some(&SEALED_FORMAT_SPQR));
        let tampered = {
            let mut bad = first.clone();
            let last = bad.len() - 1;
            bad[last] ^= 0x80;
            bad
        };
        let before_invalid = {
            let sessions = bob_sm.sessions.lock().await;
            let active = match sessions.get("alice") {
                Some(SessionState::Active(active)) => active,
                _ => {
                    return Err(anyhow!(
                        "Bob's session is not active before invalid decrypt"
                    ))
                }
            };
            Zeroizing::new(serde_json::to_vec(&active.ratchet.export_state()?)?)
        };
        assert!(bob_sm
            .decrypt_and_persist("alice", "bob", b"aad", &tampered)
            .await
            .is_err());
        let after_invalid = {
            let sessions = bob_sm.sessions.lock().await;
            let active = match sessions.get("alice") {
                Some(SessionState::Active(active)) => active,
                _ => return Err(anyhow!("Bob's session is not active after invalid decrypt")),
            };
            Zeroizing::new(serde_json::to_vec(&active.ratchet.export_state()?)?)
        };
        assert_eq!(&*before_invalid, &*after_invalid);

        let first_plain = bob_sm
            .decrypt_and_persist("alice", "bob", b"aad", &first)
            .await
            .unwrap();
        assert_eq!(first_plain, b"first");
        assert!(bob_sm
            .decrypt_and_persist("alice", "bob", b"aad", &first)
            .await
            .is_err());
        assert!(bob_sm
            .decrypt_and_persist("alice", "bob", b"aad", &first)
            .await
            .is_err());

        let restored = Arc::new(SessionManager::new(alice));
        restored.restore_all_sessions().await.unwrap();

        let second = restored
            .encrypt_and_persist("bob", &alice_id, b"second", b"aad")
            .await
            .unwrap();
        let second_plain = bob_sm
            .decrypt_and_persist("alice", "bob", b"aad", &second)
            .await
            .unwrap();
        assert_eq!(second_plain, b"second");

        let reply = bob_sm
            .encrypt_and_persist("alice", "bob", b"reply", b"aad")
            .await
            .unwrap();
        assert_eq!(reply.first(), Some(&SEALED_FORMAT_SPQR));
        let reply_plain = restored
            .decrypt_and_persist("bob", "alice", b"aad", &reply)
            .await
            .unwrap();
        assert_eq!(reply_plain, b"reply");

        let third = restored
            .encrypt_and_persist("bob", &alice_id, b"third", b"aad")
            .await
            .unwrap();
        let fourth = restored
            .encrypt_and_persist("bob", &alice_id, b"fourth", b"aad")
            .await
            .unwrap();
        let fourth_plain = bob_sm
            .decrypt_and_persist("alice", "bob", b"aad", &fourth)
            .await
            .unwrap();
        let third_plain = bob_sm
            .decrypt_and_persist("alice", "bob", b"aad", &third)
            .await
            .unwrap();
        assert_eq!(fourth_plain, b"fourth");
        assert_eq!(third_plain, b"third");

        let (concurrent_one, concurrent_two) = tokio::join!(
            restored.encrypt_and_persist("bob", &alice_id, b"concurrent-one", b"aad"),
            restored.encrypt_and_persist("bob", &alice_id, b"concurrent-two", b"aad"),
        );
        let concurrent_one = concurrent_one?;
        let concurrent_two = concurrent_two?;
        let one_n = u32::from_be_bytes(concurrent_one[33..37].try_into()?);
        let two_n = u32::from_be_bytes(concurrent_two[33..37].try_into()?);
        let (later, later_plain, earlier, earlier_plain) = if one_n > two_n {
            (
                concurrent_one.as_slice(),
                &b"concurrent-one"[..],
                concurrent_two.as_slice(),
                &b"concurrent-two"[..],
            )
        } else {
            (
                concurrent_two.as_slice(),
                &b"concurrent-two"[..],
                concurrent_one.as_slice(),
                &b"concurrent-one"[..],
            )
        };
        let (late_result, early_result) = tokio::join!(
            bob_sm.decrypt_and_persist("alice", "bob", b"aad", later),
            bob_sm.decrypt_and_persist("alice", "bob", b"aad", earlier),
        );
        assert_eq!(late_result?.as_slice(), later_plain);
        assert_eq!(early_result?.as_slice(), earlier_plain);
        Ok(())
    }

    #[tokio::test]
    async fn durable_restore_preserves_skipped_message_keys_after_reload() {
        let bob = DoubleRatchet::new([57u8; 32], false, None).unwrap();
        let bob_pub = bob.d_h_pub.to_bytes();
        let mut alice = DoubleRatchet::new([57u8; 32], true, Some(bob_pub)).unwrap();
        let alice_pub = alice.d_h_pub.to_bytes();
        let mut bob = bob;

        let (first, first_n, _) = alice.encrypt(b"first", b"aad").unwrap();
        let (second, second_n, _) = alice.encrypt(b"second", b"aad").unwrap();
        let (third, third_n, _) = alice.encrypt(b"third", b"aad").unwrap();
        assert_eq!(
            bob.decrypt(&third, &alice_pub, third_n, 0, b"aad").unwrap(),
            b"third"
        );
        let sealed = seal_ratchet_state(&bob, &[77u8; 32]).unwrap();
        let mut restored = open_ratchet_state(&sealed, &[77u8; 32]).unwrap();

        assert_eq!(
            restored
                .decrypt(&first, &alice_pub, first_n, 0, b"aad")
                .unwrap(),
            b"first"
        );
        assert_eq!(
            restored
                .decrypt(&second, &alice_pub, second_n, 0, b"aad")
                .unwrap(),
            b"second"
        );
        assert!(restored
            .decrypt(&first, &alice_pub, first_n, 0, b"aad")
            .is_err());
    }
}
