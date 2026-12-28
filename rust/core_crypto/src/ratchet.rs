use crate::aead::{decrypt, encrypt};
use crate::error::{CryptoError, Result};
use crate::identity::{HybridKyberKeyPair, HybridKyberPublicKey};
use crate::spqr::{SpqrBraidState, SPQR_FRAME_TAG, SPQR_HEADER_LEN};
use hkdf::hmac::{Hmac, Mac};
use hkdf::Hkdf;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashMap;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

type HmacSha256 = Hmac<Sha256>;

const MAX_SKIP: u32 = 100;

fn generate_x25519_secret() -> StaticSecret {
    let mut seed = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut seed);
    let secret = StaticSecret::from(seed);
    seed.zeroize();
    secret
}
const MAX_SKIPPED_STORED: usize = 2000;
#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct SkippedMessageKeyState {
    remote_dh_pub: [u8; 32],
    message_number: u32,
    message_key: [u8; 32],
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct DoubleRatchetState {
    version: u8,
    dh_secret: [u8; 32],
    remote_dh_pub: Option<[u8; 32]>,
    root_key: [u8; 32],
    send_chain_key: Option<[u8; 32]>,
    recv_chain_key: Option<[u8; 32]>,
    skipped_message_keys: Vec<SkippedMessageKeyState>,
    n_send: u32,
    n_recv: u32,
    p_n_send: u32,
    #[serde(default, rename = "spqr")]
    spqr_braid: Option<SpqrBraidState>,
    #[serde(default)]
    local_kyber_public: Option<Vec<u8>>,
    #[serde(default)]
    local_kyber_secret: Option<Vec<u8>>,
    #[serde(default)]
    remote_kyber_public: Option<Vec<u8>>,
    #[serde(default, rename = "spqr_braid")]
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_spqr_braid: Option<LegacySpqrBraidState>,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct LegacySpqrBraidState {
    send_material: Option<[u8; 32]>,
    recv_material: Option<[u8; 32]>,
    send_required: bool,
    recv_required: bool,
}

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct KdfChain {
    pub key: [u8; 32],
}

impl KdfChain {
    pub fn new(key: [u8; 32]) -> Self {
        Self { key }
    }

    pub fn step(&mut self) -> Result<([u8; 32], [u8; 32])> {
        // Step the chain to derive message key and next chain key
        let mut hmac = HmacSha256::new_from_slice(&self.key)
            .map_err(|e| CryptoError::RatchetFailed(e.to_string()))?;

        hmac.update(&[0x01]);
        let message_key_res = hmac.finalize().into_bytes();

        let mut hmac = HmacSha256::new_from_slice(&self.key)
            .map_err(|e| CryptoError::RatchetFailed(e.to_string()))?;
        hmac.update(&[0x02]);
        let next_chain_key_res = hmac.finalize().into_bytes();

        let mut message_key = [0u8; 32];
        let mut next_chain_key = [0u8; 32];
        message_key.copy_from_slice(&message_key_res[0..32]);
        next_chain_key.copy_from_slice(&next_chain_key_res[0..32]);

        self.key = next_chain_key;
        Ok((message_key, next_chain_key))
    }
}

pub struct DoubleRatchet {
    pub d_h_sec: StaticSecret,
    pub d_h_pub: X25519PublicKey,
    pub d_h_remote_pub: Option<X25519PublicKey>,
    pub root_key: [u8; 32],
    pub send_chain: Option<KdfChain>,
    pub recv_chain: Option<KdfChain>,
    pub skipped_message_keys: HashMap<(Vec<u8>, u32), [u8; 32]>,
    pub n_send: u32,
    pub n_recv: u32,
    pub p_n_send: u32,
    spqr_braid: Option<SpqrBraidState>,
    local_kyber_public: Option<Vec<u8>>,
    local_kyber_secret: Option<Vec<u8>>,
    remote_kyber_public: Option<Vec<u8>>,
}

impl Drop for DoubleRatchet {
    fn drop(&mut self) {
        self.root_key.zeroize();
        if let Some(ref mut c) = self.send_chain {
            c.key.zeroize();
        }
        if let Some(ref mut c) = self.recv_chain {
            c.key.zeroize();
        }
        for k in self.skipped_message_keys.values_mut() {
            k.zeroize();
        }
        self.skipped_message_keys.clear();
        if let Some(secret) = &mut self.local_kyber_secret {
            secret.zeroize();
        }
        // StaticSecret is zeroized via its own Drop if available; ensure we
        // overwrite the backing bytes on best-effort basis.
        // x25519-dalek StaticSecret does not expose direct zeroize, but
        // replacing with a zeroed secret ensures the old allocation is dropped.
        // We do not have direct access to its inner bytes, so we at least
        // ensure no further use.
    }
}

impl DoubleRatchet {
    pub fn export_state(&self) -> Result<DoubleRatchetState> {
        let skipped_message_keys = self
            .skipped_message_keys
            .iter()
            .map(|((remote_dh_pub, message_number), message_key)| {
                let remote_dh_pub = remote_dh_pub.as_slice().try_into().map_err(|_| {
                    CryptoError::SerializationError(
                        "Skipped-message DH public key must be 32 bytes".to_string(),
                    )
                })?;
                Ok(SkippedMessageKeyState {
                    remote_dh_pub,
                    message_number: *message_number,
                    message_key: *message_key,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(DoubleRatchetState {
            version: 1,
            dh_secret: self.d_h_sec.to_bytes(),
            remote_dh_pub: self.d_h_remote_pub.map(|key| *key.as_bytes()),
            root_key: self.root_key,
            send_chain_key: self.send_chain.as_ref().map(|chain| chain.key),
            recv_chain_key: self.recv_chain.as_ref().map(|chain| chain.key),
            skipped_message_keys,
            n_send: self.n_send,
            n_recv: self.n_recv,
            p_n_send: self.p_n_send,
            spqr_braid: self.spqr_braid.clone(),
            local_kyber_public: self.local_kyber_public.clone(),
            local_kyber_secret: self.local_kyber_secret.clone(),
            remote_kyber_public: self.remote_kyber_public.clone(),
            legacy_spqr_braid: None,
        })
    }

    pub fn from_state(state: DoubleRatchetState) -> Result<Self> {
        if state.version != 1 || state.legacy_spqr_braid.is_some() {
            return Err(CryptoError::SerializationError(
                "Unsupported Double Ratchet state version or nonstandard legacy SPQR braid state"
                    .to_string(),
            ));
        }
        if let Some(braid) = &state.spqr_braid {
            braid.validate_state()?;
        }
        if state.skipped_message_keys.len() > MAX_SKIPPED_STORED {
            return Err(CryptoError::SerializationError(
                "Too many persisted skipped-message keys".to_string(),
            ));
        }
        match (
            state.local_kyber_public.as_deref(),
            state.local_kyber_secret.as_deref(),
        ) {
            (Some(public), Some(secret)) => {
                HybridKyberKeyPair::from_bytes(public, secret).map_err(|error| {
                    CryptoError::SerializationError(format!(
                        "Invalid persisted SPQR keypair: {error}"
                    ))
                })?;
            }
            (None, None) => {}
            _ => {
                return Err(CryptoError::SerializationError(
                    "Incomplete persisted SPQR keypair".to_string(),
                ));
            }
        }
        if let Some(public) = state.remote_kyber_public.as_deref() {
            HybridKyberPublicKey::from_bytes(public).map_err(|error| {
                CryptoError::SerializationError(format!("Invalid persisted SPQR peer key: {error}"))
            })?;
        }
        let d_h_sec = StaticSecret::from(state.dh_secret);
        let d_h_pub = X25519PublicKey::from(&d_h_sec);
        let d_h_remote_pub = state.remote_dh_pub.map(X25519PublicKey::from);
        let mut skipped_message_keys = HashMap::with_capacity(state.skipped_message_keys.len());
        for entry in &state.skipped_message_keys {
            let key = (entry.remote_dh_pub.to_vec(), entry.message_number);
            if skipped_message_keys
                .insert(key, entry.message_key)
                .is_some()
            {
                return Err(CryptoError::SerializationError(
                    "Duplicate persisted skipped-message key".to_string(),
                ));
            }
        }

        Ok(Self {
            d_h_sec,
            d_h_pub,
            d_h_remote_pub,
            root_key: state.root_key,
            send_chain: state.send_chain_key.map(KdfChain::new),
            recv_chain: state.recv_chain_key.map(KdfChain::new),
            skipped_message_keys,
            n_send: state.n_send,
            n_recv: state.n_recv,
            p_n_send: state.p_n_send,
            spqr_braid: state.spqr_braid.clone(),
            local_kyber_public: state.local_kyber_public.clone(),
            local_kyber_secret: state.local_kyber_secret.clone(),
            remote_kyber_public: state.remote_kyber_public.clone(),
        })
    }

    fn staged_copy(&self) -> Self {
        let d_h_sec = StaticSecret::from(self.d_h_sec.to_bytes());
        Self {
            d_h_sec,
            d_h_pub: X25519PublicKey::from(&self.d_h_sec),
            d_h_remote_pub: self
                .d_h_remote_pub
                .map(|key| X25519PublicKey::from(*key.as_bytes())),
            root_key: self.root_key,
            send_chain: self
                .send_chain
                .as_ref()
                .map(|chain| KdfChain::new(chain.key)),
            recv_chain: self
                .recv_chain
                .as_ref()
                .map(|chain| KdfChain::new(chain.key)),
            skipped_message_keys: self.skipped_message_keys.clone(),
            n_send: self.n_send,
            n_recv: self.n_recv,
            p_n_send: self.p_n_send,
            spqr_braid: self.spqr_braid.clone(),
            local_kyber_public: self.local_kyber_public.clone(),
            local_kyber_secret: self.local_kyber_secret.clone(),
            remote_kyber_public: self.remote_kyber_public.clone(),
        }
    }

    pub fn new(
        shared_root_key: [u8; 32],
        is_alice: bool,
        remote_pub: Option<[u8; 32]>,
    ) -> Result<Self> {
        let d_h_sec = generate_x25519_secret();
        let d_h_pub = X25519PublicKey::from(&d_h_sec);
        let d_h_remote_pub = remote_pub.map(X25519PublicKey::from);

        let mut ratchet = Self {
            d_h_sec,
            d_h_pub,
            d_h_remote_pub,
            root_key: shared_root_key,
            send_chain: None,
            recv_chain: None,
            skipped_message_keys: HashMap::new(),
            n_send: 0,
            n_recv: 0,
            p_n_send: 0,
            spqr_braid: None,
            local_kyber_public: None,
            local_kyber_secret: None,
            remote_kyber_public: None,
        };

        if is_alice {
            if let Some(remote) = ratchet.d_h_remote_pub {
                let (next_root, send_key) = ratchet.kdf_d_h(&remote).map_err(|e| {
                    CryptoError::KeyDerivationFailed(format!("KDF DH failed: {e:?}"))
                })?;
                ratchet.root_key = next_root;
                ratchet.send_chain = Some(KdfChain::new(send_key));
            }
        }

        Ok(ratchet)
    }

    /// Enable the authenticated SPQR v2 braid with the local identity KEM key
    /// and the peer's current signed ML-KEM public key. Both peers must support
    /// v2; persisted v1 braid states are rejected because their roots cannot be
    /// migrated into the chained state.
    pub fn enable_spqr(
        &mut self,
        local_kyber_public: Vec<u8>,
        local_kyber_secret: Vec<u8>,
        remote_kyber_public: Option<Vec<u8>>,
        initial_root: [u8; 32],
    ) -> Result<()> {
        let local_keypair =
            HybridKyberKeyPair::from_bytes(&local_kyber_public, &local_kyber_secret)?;
        if let Some(public) = remote_kyber_public.as_deref() {
            HybridKyberPublicKey::from_bytes(public)?;
        }
        let mut verified_secret = local_keypair.secret_key_bytes()?;
        if verified_secret != local_kyber_secret {
            verified_secret.zeroize();
            return Err(CryptoError::InvalidKey(
                "SPQR local KEM secret changed during validation".to_string(),
            ));
        }
        verified_secret.zeroize();
        if let Some(previous_secret) = &mut self.local_kyber_secret {
            previous_secret.zeroize();
        }
        self.local_kyber_public = Some(local_kyber_public);
        self.local_kyber_secret = Some(local_kyber_secret);
        self.remote_kyber_public = remote_kyber_public;
        self.spqr_braid = Some(SpqrBraidState::new(initial_root));
        Ok(())
    }

    pub fn spqr_enabled(&self) -> bool {
        self.local_kyber_secret.is_some()
    }

    pub fn spqr_peer_key_ready(&self) -> bool {
        self.spqr_enabled() && self.remote_kyber_public.is_some() && self.spqr_braid.is_some()
    }

    /// Encrypt one SPQR frame. The header is authenticated as part of AEAD
    /// associated data and the staged state is committed only after encryption
    /// and KEM key rotation both succeed.
    pub fn encrypt_spqr(&mut self, plaintext: &[u8], associated_data: &[u8]) -> Result<Vec<u8>> {
        if plaintext.is_empty() {
            return Err(CryptoError::EncryptionFailed(
                "Plaintext cannot be empty".to_string(),
            ));
        }
        let remote_public = self.remote_kyber_public.as_deref().ok_or_else(|| {
            CryptoError::RatchetFailed("Peer SPQR KEM key is not established".to_string())
        })?;
        let local_public = self.local_kyber_public.as_deref().ok_or_else(|| {
            CryptoError::RatchetFailed("Local SPQR KEM key is not established".to_string())
        })?;
        let local_secret = self.local_kyber_secret.as_deref().ok_or_else(|| {
            CryptoError::RatchetFailed("Local SPQR KEM secret is unavailable".to_string())
        })?;
        let _local_pair = HybridKyberKeyPair::from_bytes(local_public, local_secret)?;
        let remote_pair = HybridKyberPublicKey::from_bytes(remote_public)?;
        let (shared_secret, kyber_ciphertext) = remote_pair.encapsulate()?;
        let shared_secret = Zeroizing::new(shared_secret);
        let rotated_pair = HybridKyberKeyPair::generate()?;
        let rotated_public = rotated_pair.public_key_bytes();
        let rotated_secret = Zeroizing::new(rotated_pair.secret_key_bytes()?);
        let braid = self.spqr_braid.as_ref().ok_or_else(|| {
            CryptoError::RatchetFailed("SPQR braid is not initialized".to_string())
        })?;
        let next_epoch = braid
            .send_epoch
            .checked_add(1)
            .ok_or_else(|| CryptoError::RatchetFailed("SPQR epoch exhausted".to_string()))?;
        let n = self.n_send;
        let pn = self.p_n_send;
        let mut header = Vec::with_capacity(SPQR_HEADER_LEN);
        header.push(SPQR_FRAME_TAG);
        header.extend_from_slice(&next_epoch.to_be_bytes());
        header.extend_from_slice(self.d_h_pub.as_bytes());
        header.extend_from_slice(&n.to_be_bytes());
        header.extend_from_slice(&pn.to_be_bytes());
        header.extend_from_slice(&kyber_ciphertext);
        header.extend_from_slice(&rotated_public);
        if header.len() != SPQR_HEADER_LEN {
            return Err(CryptoError::SerializationError(
                "SPQR header has an invalid encoded length".to_string(),
            ));
        }
        let mut full_aad = Vec::with_capacity(header.len() + associated_data.len());
        full_aad.extend_from_slice(&header);
        full_aad.extend_from_slice(associated_data);
        let mut staged = self.staged_copy();
        let result = staged.encrypt_staged_with_mix(plaintext, &full_aad, Some(&shared_secret));
        full_aad.zeroize();
        let (blob, encrypted_n, encrypted_pn) = result?;
        if encrypted_n != n || encrypted_pn != pn {
            return Err(CryptoError::RatchetFailed(
                "SPQR frame counters changed during staging".to_string(),
            ));
        }
        let next_spqr_root = braid.next_send_root(&shared_secret, next_epoch, &header)?;
        let staged_braid = staged.spqr_braid.as_mut().ok_or_else(|| {
            CryptoError::RatchetFailed("SPQR braid is not initialized".to_string())
        })?;
        staged_braid.send_root = next_spqr_root;
        staged_braid.send_epoch = next_epoch;
        if let Some(secret) = &mut staged.local_kyber_secret {
            secret.zeroize();
        }
        staged.local_kyber_public = Some(rotated_public);
        staged.local_kyber_secret = Some(rotated_secret.to_vec());
        let mut frame = header;
        frame.extend_from_slice(&blob);
        *self = staged;
        Ok(frame)
    }

    /// Decrypt an SPQR frame transactionally. KEM decapsulation, classical
    /// ratchet advancement, AEAD verification, and peer-key replacement all
    /// occur on a staged copy; malformed or unauthenticated frames mutate
    /// nothing.
    pub fn decrypt_spqr(&mut self, frame: &[u8], associated_data: &[u8]) -> Result<Vec<u8>> {
        if frame.len() < SPQR_HEADER_LEN + 24 + 16 || frame[0] != SPQR_FRAME_TAG {
            return Err(CryptoError::DecryptionFailed(
                "Invalid or truncated SPQR frame".to_string(),
            ));
        }
        let epoch = u64::from_be_bytes(
            frame[1..9]
                .try_into()
                .map_err(|_| CryptoError::InvalidKeyFormat)?,
        );
        let braid = self.spqr_braid.as_ref().ok_or_else(|| {
            CryptoError::RatchetFailed("SPQR braid is not initialized".to_string())
        })?;
        braid.validate_recv_epoch(epoch)?;
        let remote_dh: [u8; 32] = frame[9..41]
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyFormat)?;
        let n = u32::from_be_bytes(
            frame[41..45]
                .try_into()
                .map_err(|_| CryptoError::InvalidKeyFormat)?,
        );
        let pn = u32::from_be_bytes(
            frame[45..49]
                .try_into()
                .map_err(|_| CryptoError::InvalidKeyFormat)?,
        );
        let kyber_ct = &frame[49..49 + 1088];
        let sender_new_kyber_public = &frame[49 + 1088..SPQR_HEADER_LEN];
        HybridKyberPublicKey::from_bytes(sender_new_kyber_public)?;
        let local_public = self.local_kyber_public.as_deref().ok_or_else(|| {
            CryptoError::RatchetFailed("Local SPQR KEM public key is unavailable".to_string())
        })?;
        let local_secret = self.local_kyber_secret.as_deref().ok_or_else(|| {
            CryptoError::RatchetFailed("Local SPQR KEM secret is unavailable".to_string())
        })?;
        let local_pair = HybridKyberKeyPair::from_bytes(local_public, local_secret)?;
        let shared_secret = Zeroizing::new(local_pair.decapsulate(kyber_ct)?);
        let mut full_aad = Vec::with_capacity(SPQR_HEADER_LEN + associated_data.len());
        full_aad.extend_from_slice(&frame[..SPQR_HEADER_LEN]);
        full_aad.extend_from_slice(associated_data);
        let mut staged = self.staged_copy();
        let plaintext = staged.decrypt_staged_with_mix(
            &frame[SPQR_HEADER_LEN..],
            &remote_dh,
            n,
            pn,
            &full_aad,
            Some(&shared_secret),
        );
        full_aad.zeroize();
        let plaintext = plaintext?;
        let staged_braid = staged.spqr_braid.as_mut().ok_or_else(|| {
            CryptoError::RatchetFailed("SPQR braid is not initialized".to_string())
        })?;
        let is_latest =
            staged_braid.mark_recv_epoch(epoch, &shared_secret, &frame[..SPQR_HEADER_LEN])?;
        if is_latest {
            staged.remote_kyber_public = Some(sender_new_kyber_public.to_vec());
        }
        *self = staged;
        Ok(plaintext)
    }

    /// Initialize the first sending chain from the responder's fresh ratchet
    /// public key. The signed prekey is an X3DH input, not a ratchet key.
    pub fn initialize_send(&mut self, remote_pub: [u8; 32]) -> Result<()> {
        let remote = X25519PublicKey::from(remote_pub);
        let (next_root, send_key) = self.kdf_d_h(&remote)?;
        self.root_key = next_root;
        self.d_h_remote_pub = Some(remote);
        self.send_chain = Some(KdfChain::new(send_key));
        Ok(())
    }

    fn kdf_d_h(&self, remote_pub: &X25519PublicKey) -> Result<([u8; 32], [u8; 32])> {
        let shared_secret = self.d_h_sec.diffie_hellman(remote_pub);
        let hk = Hkdf::<Sha256>::new(Some(&self.root_key), shared_secret.as_bytes());
        let mut okm = [0u8; 64];
        hk.expand(b"GHOST-DR-RATCHET-2026", &mut okm)
            .map_err(|_| CryptoError::HkdfFailed)?;

        let mut next_root = [0u8; 32];
        let mut chain_key = [0u8; 32];
        next_root.copy_from_slice(&okm[0..32]);
        chain_key.copy_from_slice(&okm[32..64]);
        Ok((next_root, chain_key))
    }

    pub fn encrypt(
        &mut self,
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<(Vec<u8>, u32, u32)> {
        let mut staged = self.staged_copy();
        let result = staged.encrypt_staged(plaintext, associated_data)?;
        std::mem::swap(self, &mut staged);
        Ok(result)
    }

    fn encrypt_staged(
        &mut self,
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<(Vec<u8>, u32, u32)> {
        self.encrypt_staged_with_mix(plaintext, associated_data, None)
    }

    fn encrypt_staged_with_mix(
        &mut self,
        plaintext: &[u8],
        associated_data: &[u8],
        key_mix: Option<&[u8]>,
    ) -> Result<(Vec<u8>, u32, u32)> {
        let chain = self
            .send_chain
            .as_mut()
            .ok_or_else(|| CryptoError::RatchetFailed("Send chain not initialized".to_string()))?;

        let (msg_key, _) = chain.step()?;
        let ciphertext = Self::encrypt_with_mix(&msg_key, key_mix, plaintext, associated_data)?;

        let n = self.n_send;
        self.n_send = self
            .n_send
            .checked_add(1)
            .ok_or_else(|| CryptoError::RatchetFailed("Send counter exhausted".to_string()))?;

        Ok((ciphertext, n, self.p_n_send))
    }

    pub fn decrypt(
        &mut self,
        ciphertext: &[u8],
        remote_pub_bytes: &[u8; 32],
        n: u32,
        p_n: u32,
        associated_data: &[u8],
    ) -> Result<Vec<u8>> {
        let mut staged = self.staged_copy();
        let plaintext =
            staged.decrypt_staged(ciphertext, remote_pub_bytes, n, p_n, associated_data)?;
        std::mem::swap(self, &mut staged);
        Ok(plaintext)
    }

    fn decrypt_staged(
        &mut self,
        ciphertext: &[u8],
        remote_pub_bytes: &[u8; 32],
        n: u32,
        p_n: u32,
        associated_data: &[u8],
    ) -> Result<Vec<u8>> {
        self.decrypt_staged_with_mix(ciphertext, remote_pub_bytes, n, p_n, associated_data, None)
    }

    fn decrypt_staged_with_mix(
        &mut self,
        ciphertext: &[u8],
        remote_pub_bytes: &[u8; 32],
        n: u32,
        p_n: u32,
        associated_data: &[u8],
        key_mix: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let remote_pub = X25519PublicKey::from(*remote_pub_bytes);
        let is_new_dh = self.d_h_remote_pub.map(|r| r != remote_pub).unwrap_or(true);

        if !is_new_dh {
            self.skip_message_keys(&remote_pub, n)?;

            // Late (previously skipped) message: use its cached key.
            if n < self.n_recv {
                if let Some(msg_key) = self
                    .skipped_message_keys
                    .remove(&(remote_pub.as_bytes().to_vec(), n))
                {
                    return Self::decrypt_with_mix(&msg_key, key_mix, ciphertext, associated_data);
                }
                return Err(CryptoError::RatchetFailed(
                    "No cached key for message; replayed or too old".to_string(),
                ));
            }
        }

        if is_new_dh {
            // Cache any messages missed on the OLD receive chain before
            // ratcheting it away.
            if let Some(old_remote_pub) = self.d_h_remote_pub {
                self.skip_message_keys(&old_remote_pub, p_n)?;
            }

            self.p_n_send = self.n_send;
            self.n_send = 0;
            self.n_recv = 0;
            self.d_h_remote_pub = Some(remote_pub);

            let (next_root, recv_key) = self.kdf_d_h(&remote_pub)?;
            self.root_key = next_root;
            self.recv_chain = Some(KdfChain::new(recv_key));

            self.d_h_sec = generate_x25519_secret();
            self.d_h_pub = X25519PublicKey::from(&self.d_h_sec);

            let (next_root_send, send_key) = self.kdf_d_h(&remote_pub)?;
            self.root_key = next_root_send;
            self.send_chain = Some(KdfChain::new(send_key));

            self.skip_message_keys(&remote_pub, n)?;
        }

        // A cached key may also exist when the message was skipped during an
        // earlier DH epoch under this same remote key.
        if let Some(msg_key) = self
            .skipped_message_keys
            .remove(&(remote_pub.as_bytes().to_vec(), n))
        {
            return Self::decrypt_with_mix(&msg_key, key_mix, ciphertext, associated_data);
        }

        let chain = self
            .recv_chain
            .as_mut()
            .ok_or_else(|| CryptoError::RatchetFailed("Recv chain not initialized".to_string()))?;

        let (msg_key, _) = chain.step()?;
        self.n_recv = self
            .n_recv
            .checked_add(1)
            .ok_or_else(|| CryptoError::RatchetFailed("Receive counter exhausted".to_string()))?;

        Self::decrypt_with_mix(&msg_key, key_mix, ciphertext, associated_data)
    }

    fn encrypt_with_mix(
        message_key: &[u8; 32],
        key_mix: Option<&[u8]>,
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<Vec<u8>> {
        match key_mix {
            Some(kem_secret) => {
                let mixed_key = Zeroizing::new(Self::mix_message_key(message_key, kem_secret)?);
                encrypt(&mixed_key, plaintext, associated_data)
            }
            None => encrypt(message_key, plaintext, associated_data),
        }
    }

    fn decrypt_with_mix(
        message_key: &[u8; 32],
        key_mix: Option<&[u8]>,
        ciphertext: &[u8],
        associated_data: &[u8],
    ) -> Result<Vec<u8>> {
        match key_mix {
            Some(kem_secret) => {
                let mixed_key = Zeroizing::new(Self::mix_message_key(message_key, kem_secret)?);
                decrypt(&mixed_key, ciphertext, associated_data)
            }
            None => decrypt(message_key, ciphertext, associated_data),
        }
    }

    fn mix_message_key(message_key: &[u8; 32], kem_secret: &[u8]) -> Result<[u8; 32]> {
        let hkdf = Hkdf::<Sha256>::new(Some(kem_secret), message_key);
        let mut mixed_key = [0u8; 32];
        hkdf.expand(b"GHOST-SPQR-AEAD-MESSAGE-V1", &mut mixed_key)
            .map_err(|_| CryptoError::HkdfFailed)?;
        Ok(mixed_key)
    }

    fn skip_message_keys(&mut self, remote_pub: &X25519PublicKey, n: u32) -> Result<()> {
        if n.saturating_sub(self.n_recv) > MAX_SKIP {
            return Err(CryptoError::RatchetFailed(
                "Too many skipped messages".to_string(),
            ));
        }
        if let Some(ref mut chain) = self.recv_chain {
            while self.n_recv < n {
                let (msg_key, _) = chain.step()?;
                let key_id = (remote_pub.as_bytes().to_vec(), self.n_recv);
                if self.skipped_message_keys.len() >= MAX_SKIPPED_STORED {
                    // Evict the newest cached key to keep memory bounded.
                    if let Some(evict) = self
                        .skipped_message_keys
                        .keys()
                        .max_by_key(|(_, idx)| *idx)
                        .cloned()
                    {
                        self.skipped_message_keys.remove(&evict);
                    }
                }
                self.skipped_message_keys.insert(key_id, msg_key);
                self.n_recv += 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod ratchet_tests {
    use super::*;

    fn paired(root: [u8; 32]) -> (DoubleRatchet, DoubleRatchet) {
        let bob = DoubleRatchet::new(root, false, None).unwrap();
        let bob_pub = bob.d_h_pub.to_bytes();
        let alice = DoubleRatchet::new(root, true, Some(bob_pub)).unwrap();
        (alice, bob)
    }

    #[test]
    fn spqr_frame_round_trip_advances_directional_braid_atomically() {
        let initial_root = [53u8; 32];
        let (mut alice, mut bob) = paired(initial_root);
        let alice_kem = HybridKyberKeyPair::generate().unwrap();
        let bob_kem = HybridKyberKeyPair::generate().unwrap();
        let alice_public = alice_kem.public_key_bytes();
        let alice_secret = alice_kem.secret_key_bytes().unwrap();
        let bob_public = bob_kem.public_key_bytes();
        let bob_secret = bob_kem.secret_key_bytes().unwrap();

        alice
            .enable_spqr(
                alice_public,
                alice_secret,
                Some(bob_public.clone()),
                initial_root,
            )
            .unwrap();
        bob.enable_spqr(bob_public, bob_secret, None, initial_root)
            .unwrap();

        let frame = alice.encrypt_spqr(b"alice to bob", b"message-aad").unwrap();
        assert_eq!(frame[0], SPQR_FRAME_TAG);
        assert_eq!(
            frame.len() - SPQR_HEADER_LEN,
            24 + b"alice to bob".len() + 16
        );

        let before_failed_decrypt = serde_json::to_vec(&bob.export_state().unwrap()).unwrap();
        let mut tampered = frame.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(bob.decrypt_spqr(&tampered, b"message-aad").is_err());
        assert_eq!(
            serde_json::to_vec(&bob.export_state().unwrap()).unwrap(),
            before_failed_decrypt
        );

        assert_eq!(
            bob.decrypt_spqr(&frame, b"message-aad").unwrap(),
            b"alice to bob"
        );
        let alice_braid = alice.spqr_braid.as_ref().unwrap();
        let bob_braid = bob.spqr_braid.as_ref().unwrap();
        assert_eq!(alice_braid.send_epoch, bob_braid.recv_epoch);
        assert_eq!(alice_braid.send_root, bob_braid.recv_root);

        let reply = bob.encrypt_spqr(b"bob to alice", b"message-aad").unwrap();
        assert_eq!(
            alice.decrypt_spqr(&reply, b"message-aad").unwrap(),
            b"bob to alice"
        );
        let alice_braid = alice.spqr_braid.as_ref().unwrap();
        let bob_braid = bob.spqr_braid.as_ref().unwrap();
        assert_eq!(bob_braid.send_epoch, alice_braid.recv_epoch);
        assert_eq!(bob_braid.send_root, alice_braid.recv_root);

        let restored = DoubleRatchet::from_state(alice.export_state().unwrap()).unwrap();
        assert_eq!(
            restored.spqr_braid.as_ref().unwrap().send_epoch,
            alice_braid.send_epoch
        );
    }

    #[test]
    fn spqr_braid_chains_roots_across_out_of_order_frames() {
        let initial_root = [61u8; 32];
        let (mut alice, mut bob) = paired(initial_root);
        let alice_kem = HybridKyberKeyPair::generate().unwrap();
        let bob_kem = HybridKyberKeyPair::generate().unwrap();
        let alice_public = alice_kem.public_key_bytes();
        let alice_secret = alice_kem.secret_key_bytes().unwrap();
        let bob_public = bob_kem.public_key_bytes();
        let bob_secret = bob_kem.secret_key_bytes().unwrap();

        alice
            .enable_spqr(
                alice_public,
                alice_secret,
                Some(bob_public.clone()),
                initial_root,
            )
            .unwrap();
        bob.enable_spqr(bob_public, bob_secret, None, initial_root)
            .unwrap();

        let first = alice.encrypt_spqr(b"first", b"aad").unwrap();
        let second = alice.encrypt_spqr(b"second", b"aad").unwrap();
        let second_sender_key = second[49 + 1088..SPQR_HEADER_LEN].to_vec();

        assert_eq!(bob.decrypt_spqr(&second, b"aad").unwrap(), b"second");
        let braid = bob.spqr_braid.as_ref().unwrap();
        assert_eq!(braid.recv_epoch, 0);
        assert_eq!(braid.recv_root, initial_root);
        assert_eq!(
            bob.remote_kyber_public.as_deref(),
            Some(second_sender_key.as_slice())
        );

        let state = serde_json::to_vec(&bob.export_state().unwrap()).unwrap();
        let restored_state = serde_json::from_slice(&state).unwrap();
        let mut restored_bob = DoubleRatchet::from_state(restored_state).unwrap();
        assert_eq!(restored_bob.decrypt_spqr(&first, b"aad").unwrap(), b"first");

        let alice_braid = alice.spqr_braid.as_ref().unwrap();
        let bob_braid = restored_bob.spqr_braid.as_ref().unwrap();
        assert_eq!(bob_braid.recv_epoch, alice_braid.send_epoch);
        assert_eq!(bob_braid.recv_root, alice_braid.send_root);
        assert_eq!(
            restored_bob.remote_kyber_public.as_deref(),
            Some(second_sender_key.as_slice())
        );

        let mut legacy_state = serde_json::to_value(alice.export_state().unwrap()).unwrap();
        legacy_state["spqr"]["version"] = serde_json::Value::from(0);
        let legacy_state = serde_json::from_value(legacy_state).unwrap();
        assert!(DoubleRatchet::from_state(legacy_state).is_err());
    }

    #[test]
    fn out_of_order_messages_decrypt_via_skipped_keys() {
        let (mut alice, mut bob) = paired([7u8; 32]);
        let alice_pub = alice.d_h_pub.to_bytes();

        let (c0, n0, _) = alice.encrypt(b"m0", b"aad").unwrap();
        let (c1, n1, _) = alice.encrypt(b"m1", b"aad").unwrap();
        let (c2, n2, _) = alice.encrypt(b"m2", b"aad").unwrap();
        assert_eq!((n0, n1, n2), (0, 1, 2));

        // m2 arrives first: keys for 0 and 1 must be cached, not lost.
        assert_eq!(bob.decrypt(&c2, &alice_pub, n2, 0, b"aad").unwrap(), b"m2");
        assert_eq!(bob.skipped_message_keys.len(), 2);

        // Late arrivals must decrypt from the cache.
        assert_eq!(bob.decrypt(&c0, &alice_pub, n0, 0, b"aad").unwrap(), b"m0");
        assert_eq!(bob.decrypt(&c1, &alice_pub, n1, 0, b"aad").unwrap(), b"m1");
        assert!(bob.skipped_message_keys.is_empty());

        // Replay of a consumed message must fail.
        assert!(bob.decrypt(&c0, &alice_pub, n0, 0, b"aad").is_err());
    }

    #[test]
    fn skipped_key_store_is_bounded() {
        let (mut alice, mut bob) = paired([9u8; 32]);
        let alice_pub = alice.d_h_pub.to_bytes();

        let mut last = None;
        for i in 0..(MAX_SKIPPED_STORED as u32 + 10) {
            last = Some(alice.encrypt(format!("m{}", i).as_bytes(), b"aad").unwrap());
        }
        let (ct, n, _) = last.unwrap();
        assert!(n > MAX_SKIP);
        // Exceeding MAX_SKIP must be rejected outright.
        assert!(bob.decrypt(&ct, &alice_pub, n, 0, b"aad").is_err());
    }

    #[test]
    fn failed_new_dh_decryption_does_not_advance_ratchet() {
        let (mut alice, mut bob) = paired([23u8; 32]);
        let alice_pub = alice.d_h_pub.to_bytes();
        let (ciphertext, n, pn) = alice.encrypt(b"authenticated", b"aad").unwrap();

        let bad_ciphertext = {
            let mut bad = ciphertext.clone();
            *bad.last_mut().unwrap() ^= 0x80;
            bad
        };
        assert!(bob
            .decrypt(&bad_ciphertext, &alice_pub, n, pn, b"aad")
            .is_err());

        assert_eq!(bob.n_recv, 0);
        assert_eq!(bob.root_key, [23u8; 32]);
        assert!(bob.recv_chain.is_none());
        assert!(bob.d_h_remote_pub.is_none());
        assert_eq!(
            bob.decrypt(&ciphertext, &alice_pub, n, pn, b"aad").unwrap(),
            b"authenticated"
        );
    }

    #[test]
    fn failed_skipped_message_does_not_consume_cached_key() {
        let (mut alice, mut bob) = paired([29u8; 32]);
        let alice_pub = alice.d_h_pub.to_bytes();
        let (first, first_n, _) = alice.encrypt(b"first", b"aad").unwrap();
        let (second, second_n, _) = alice.encrypt(b"second", b"aad").unwrap();

        assert_eq!(
            bob.decrypt(&second, &alice_pub, second_n, 0, b"aad")
                .unwrap(),
            b"second"
        );
        let bad_first = {
            let mut bad = first.clone();
            *bad.last_mut().unwrap() ^= 0x80;
            bad
        };
        assert!(bob
            .decrypt(&bad_first, &alice_pub, first_n, 0, b"aad")
            .is_err());
        assert_eq!(
            bob.decrypt(&first, &alice_pub, first_n, 0, b"aad").unwrap(),
            b"first"
        );
    }

    #[test]
    fn serialized_state_restores_both_chains_and_skipped_message_keys() {
        let (mut alice, mut bob) = paired([31u8; 32]);
        let alice_pub = alice.d_h_pub.to_bytes();
        let (first, first_n, _) = alice.encrypt(b"first", b"aad").unwrap();
        let (second, second_n, _) = alice.encrypt(b"second", b"aad").unwrap();
        assert_eq!(
            bob.decrypt(&second, &alice_pub, second_n, 0, b"aad")
                .unwrap(),
            b"second"
        );

        let state = serde_json::to_vec(&bob.export_state().unwrap()).unwrap();
        let restored_state = serde_json::from_slice(&state).unwrap();
        let mut restored_bob = DoubleRatchet::from_state(restored_state).unwrap();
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

    #[test]
    fn legacy_double_ratchet_state_loads_and_nonstandard_braid_state_fails_closed() {
        let (ratchet, _) = paired([42u8; 32]);
        let state = ratchet.export_state().unwrap();
        assert!(DoubleRatchet::from_state(state.clone()).is_ok());

        let mut legacy_state = serde_json::to_value(state).unwrap();
        legacy_state["version"] = serde_json::Value::from(2);
        legacy_state["spqr_braid"] = serde_json::json!({
            "send_material": vec![1u8; 32],
            "recv_material": vec![2u8; 32],
            "send_required": true,
            "recv_required": true
        });
        let legacy_with_custom_braid: DoubleRatchetState =
            serde_json::from_value(legacy_state).unwrap();
        assert!(DoubleRatchet::from_state(legacy_with_custom_braid).is_err());
    }
}
