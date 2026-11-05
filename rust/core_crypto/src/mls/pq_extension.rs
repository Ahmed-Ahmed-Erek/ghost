//! Ghost Sovereign post-quantum MLS extension and PQ commit TLV.
//!
//! Implements the format and KEM-DEM combiner specified in
//! `docs/PQ_MLS_EXTENSION.md`:
//!
//! * [`GhostPqLeaf`] — the `ExtensionType::Unknown(0x4748)` LeafNode extension
//!   (`ghost-pq-leaf-v1`) that binds an ML-KEM public key and an X25519 public
//!   key to the member's Ed25519 identity.
//! * [`PqCommit`] — the `ghost-pq-commit-v1` TLV `0x01 || u32 N || N entries ||
//!   commitment` that carries the per-recipient KEM-DEM wrapped group salt.
//! * the combiner deriving `epoch_secret_final` from the MLS epoch secret and
//!   the committed group salt.
//!
//! All secret material (`ss_m`, `key_m`, the group salt `S`, and
//! `epoch_secret_final`) is held in [`PqSecret`], a `ZeroizeOnDrop` wrapper.

use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::identity::{
    HybridKyberKeyPair, HybridKyberPublicKey, IdentityKeypair, KYBER_CIPHERTEXT_BYTES,
    KYBER_PUBLIC_KEY_BYTES,
};

use super::error::MlsError;

/// LeafNode extension type carrying the Ghost PQ public keys.
pub const GHOST_PQ_LEAF_EXTENSION_TYPE: u16 = 0x4748;
/// Domain separator prefixed to the leaf extension signing message.
pub const GHOST_PQ_LEAF_TAG: &[u8] = b"ghost:pq-leaf:v1";
/// HKDF `info` for per-recipient key-encryption keys.
pub const GHOST_PQ_KEYR_INFO: &[u8] = b"ghost:mls-pq-keyr:v1";
/// HKDF `info` for the epoch-secret combiner.
pub const GHOST_PQ_COMBINER_INFO: &[u8] = b"ghost:mls-pq-combiner:v1";
/// HKDF `info` for the application AEAD key.
pub const GHOST_PQ_APP_INFO: &[u8] = b"ghost:mls-pq-app:v1";

/// Version tag of the PQ commit TLV.
pub const GHOST_PQ_COMMIT_TAG: u8 = 0x01;

/// v1 policy cap on the number of PQ recipients in one commit.
pub const MAX_PQ_GROUP_SIZE: usize = 500;
/// Hard cap on the encoded PQ commit TLV size (4 MiB). `N > 500` is rejected
/// before this limit is ever reachable, but the check protects the frame path.
pub const MAX_PQ_COMMIT_TLV_BYTES: usize = 4 * 1024 * 1024;

/// Encoded `ghost-pq-leaf-v1` extension size in bytes.
pub const PQ_LEAF_EXTENSION_BYTES: usize =
    KYBER_PUBLIC_KEY_BYTES + X25519_PUBLIC_BYTES + ED25519_SIGNATURE_BYTES;
/// Encoded size of one KEM-DEM entry (excluding nothing; includes leaf index).
pub const PQ_ENTRY_BYTES: usize =
    4 + KYBER_CIPHERTEXT_BYTES + GCM_NONCE_BYTES + (SALT_BYTES + GCM_TAG_BYTES);

const X25519_PUBLIC_BYTES: usize = 32;
const ED25519_SIGNATURE_BYTES: usize = 64;
const GCM_NONCE_BYTES: usize = 12;
const GCM_TAG_BYTES: usize = 16;
const SALT_BYTES: usize = 32;
const COMMITMENT_BYTES: usize = 32;
const COMMIT_HEADER_BYTES: usize = 5;

/// A 32-byte secret that is zeroized on drop.
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct PqSecret([u8; SALT_BYTES]);

impl PqSecret {
    /// Wrap raw bytes.
    #[must_use]
    pub const fn new(bytes: [u8; SALT_BYTES]) -> Self {
        Self(bytes)
    }

    /// Borrow the secret bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; SALT_BYTES] {
        &self.0
    }
}

/// `ghost-pq-leaf-v1` LeafNode extension contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostPqLeaf {
    kyber_public: Vec<u8>,
    x25519_public: [u8; X25519_PUBLIC_BYTES],
    signature: [u8; ED25519_SIGNATURE_BYTES],
}

impl GhostPqLeaf {
    /// Message that the member's Ed25519 identity signs for this extension.
    #[must_use]
    pub fn signing_bytes(
        identity_public: &[u8],
        kyber_public: &[u8],
        x25519_public: &[u8],
    ) -> Vec<u8> {
        let mut msg = Vec::with_capacity(GHOST_PQ_LEAF_TAG.len() + 12 + 1184 + 32 + 32);
        msg.extend_from_slice(GHOST_PQ_LEAF_TAG);
        msg.extend_from_slice(&(identity_public.len() as u32).to_be_bytes());
        msg.extend_from_slice(identity_public);
        msg.extend_from_slice(&(kyber_public.len() as u32).to_be_bytes());
        msg.extend_from_slice(kyber_public);
        msg.extend_from_slice(&(x25519_public.len() as u32).to_be_bytes());
        msg.extend_from_slice(x25519_public);
        msg
    }

    /// Build a signed extension binding `kyber_public` and `x25519_public` to
    /// the `identity` signing key.
    pub fn new(
        identity: &IdentityKeypair,
        kyber_public: Vec<u8>,
        x25519_public: [u8; X25519_PUBLIC_BYTES],
    ) -> Result<Self, MlsError> {
        if kyber_public.len() != KYBER_PUBLIC_KEY_BYTES {
            return Err(MlsError::PqMalformed(format!(
                "kyber public key must be {KYBER_PUBLIC_KEY_BYTES} bytes"
            )));
        }
        let identity_public = identity.public_key().to_bytes();
        let msg = Self::signing_bytes(&identity_public, &kyber_public, &x25519_public);
        let signature = identity.sign(&msg);
        Ok(Self {
            kyber_public,
            x25519_public,
            signature,
        })
    }

    /// Encode to the 1280-byte extension value.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(PQ_LEAF_EXTENSION_BYTES);
        out.extend_from_slice(&self.kyber_public);
        out.extend_from_slice(&self.x25519_public);
        out.extend_from_slice(&self.signature);
        out
    }

    /// Decode from the extension value.
    pub fn decode(bytes: &[u8]) -> Result<Self, MlsError> {
        if bytes.len() != PQ_LEAF_EXTENSION_BYTES {
            return Err(MlsError::PqMalformed(format!(
                "ghost PQ leaf extension must be {PQ_LEAF_EXTENSION_BYTES} bytes"
            )));
        }
        let kyber_public = bytes[..KYBER_PUBLIC_KEY_BYTES].to_vec();
        let mut x25519_public = [0u8; X25519_PUBLIC_BYTES];
        x25519_public.copy_from_slice(
            &bytes[KYBER_PUBLIC_KEY_BYTES..KYBER_PUBLIC_KEY_BYTES + X25519_PUBLIC_BYTES],
        );
        let mut signature = [0u8; ED25519_SIGNATURE_BYTES];
        signature.copy_from_slice(&bytes[KYBER_PUBLIC_KEY_BYTES + X25519_PUBLIC_BYTES..]);
        Ok(Self {
            kyber_public,
            x25519_public,
            signature,
        })
    }

    /// Verify the extension against the member's Ed25519 identity key.
    pub fn verify(&self, identity_public: &[u8]) -> Result<(), MlsError> {
        let pk: [u8; 32] = identity_public
            .try_into()
            .map_err(|_| MlsError::PqMalformed("identity public key must be 32 bytes".into()))?;
        let verifying_key = VerifyingKey::from_bytes(&pk)
            .map_err(|_| MlsError::PqMalformed("invalid identity public key".into()))?;
        let msg = Self::signing_bytes(identity_public, &self.kyber_public, &self.x25519_public);
        let signature = Signature::from_bytes(&self.signature);
        verifying_key
            .verify(&msg, &signature)
            .map_err(|_| MlsError::PqLeafSignature)
    }

    /// The member's ML-KEM-768 public key.
    #[must_use]
    pub fn kyber_public(&self) -> &[u8] {
        &self.kyber_public
    }

    /// The member's X25519 public key.
    #[must_use]
    pub const fn x25519_public(&self) -> &[u8; X25519_PUBLIC_BYTES] {
        &self.x25519_public
    }
}

/// HKDF-SHA256 with `salt` and `info`, 32-byte output.
fn hkdf32(ikm: &[u8], salt: &[u8], info: &[u8]) -> Result<PqSecret, MlsError> {
    let hk = Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut okm = [0u8; SALT_BYTES];
    hk.expand(info, &mut okm)
        .map_err(|_| MlsError::PqCrypto("HKDF-SHA256 expand failed".into()))?;
    Ok(PqSecret(okm))
}

/// `group_id || epoch_be || leaf_index_be`, the AAD for the group-salt wrap.
#[must_use]
pub fn pq_aad(group_id: &[u8], epoch: u64, leaf_index: u32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(group_id.len() + 12);
    aad.extend_from_slice(group_id);
    aad.extend_from_slice(&epoch.to_be_bytes());
    aad.extend_from_slice(&leaf_index.to_be_bytes());
    aad
}

/// Per-recipient key-encryption key
/// `HKDF-SHA256(ikm=ss_m, salt=group_id||epoch_be||leaf_index_be, info=KEYR)`.
pub fn derive_key_m(
    ss_m: &[u8; SALT_BYTES],
    group_id: &[u8],
    epoch: u64,
    leaf_index: u32,
) -> Result<PqSecret, MlsError> {
    let salt = pq_aad(group_id, epoch, leaf_index);
    hkdf32(ss_m, &salt, GHOST_PQ_KEYR_INFO)
}

/// `epoch_secret_final = HKDF-SHA256(ikm=mls_epoch_secret||S,
/// salt=group_id||epoch_be, info=COMBINER)`.
pub fn derive_epoch_secret_final(
    mls_epoch_secret: &[u8; SALT_BYTES],
    s: &[u8; SALT_BYTES],
    group_id: &[u8],
    epoch: u64,
) -> Result<PqSecret, MlsError> {
    let mut ikm = Vec::with_capacity(2 * SALT_BYTES);
    ikm.extend_from_slice(mls_epoch_secret);
    ikm.extend_from_slice(s);
    let mut salt = Vec::with_capacity(group_id.len() + 8);
    salt.extend_from_slice(group_id);
    salt.extend_from_slice(&epoch.to_be_bytes());
    hkdf32(&ikm, &salt, GHOST_PQ_COMBINER_INFO)
}

/// Application AEAD key
/// `HKDF-SHA256(ikm=epoch_secret_final, salt=group_id||epoch_be, info=APP)`.
pub fn derive_app_key(
    epoch_secret_final: &[u8; SALT_BYTES],
    group_id: &[u8],
    epoch: u64,
) -> Result<PqSecret, MlsError> {
    let mut salt = Vec::with_capacity(group_id.len() + 8);
    salt.extend_from_slice(group_id);
    salt.extend_from_slice(&epoch.to_be_bytes());
    hkdf32(epoch_secret_final, &salt, GHOST_PQ_APP_INFO)
}

/// `SHA-256(epoch_secret_final)` commitment placed in the commit TLV.
#[must_use]
pub fn commitment(epoch_secret_final: &[u8; SALT_BYTES]) -> [u8; COMMITMENT_BYTES] {
    Sha256::digest(epoch_secret_final).into()
}

fn gcm_key(key_m: &[u8; SALT_BYTES]) -> Result<LessSafeKey, MlsError> {
    let unbound = UnboundKey::new(&AES_256_GCM, key_m)
        .map_err(|_| MlsError::PqCrypto("AES-256-GCM key init failed".into()))?;
    Ok(LessSafeKey::new(unbound))
}

/// Wrap the group salt under `key_m`: returns `ciphertext(32) || tag(16)`.
pub fn seal_salt(
    key_m: &[u8; SALT_BYTES],
    nonce: &[u8; GCM_NONCE_BYTES],
    salt: &[u8; SALT_BYTES],
    aad: &[u8],
) -> Result<[u8; SALT_BYTES + GCM_TAG_BYTES], MlsError> {
    let key = gcm_key(key_m)?;
    let mut buf = salt.to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(*nonce),
        Aad::from(aad),
        &mut buf,
    )
    .map_err(|_| MlsError::PqCrypto("AES-256-GCM seal failed".into()))?;
    buf.try_into()
        .map_err(|_| MlsError::PqCrypto("unexpected wrapped salt length".into()))
}

/// Open a wrapped group salt produced by [`seal_salt`].
pub fn open_salt(
    key_m: &[u8; SALT_BYTES],
    nonce: &[u8; GCM_NONCE_BYTES],
    wrapped: &[u8],
    aad: &[u8],
) -> Result<PqSecret, MlsError> {
    if wrapped.len() != SALT_BYTES + GCM_TAG_BYTES {
        return Err(MlsError::PqMalformed(format!(
            "wrapped salt must be {} bytes",
            SALT_BYTES + GCM_TAG_BYTES
        )));
    }
    let key = gcm_key(key_m)?;
    let mut buf = wrapped.to_vec();
    let plaintext = key
        .open_in_place(
            Nonce::assume_unique_for_key(*nonce),
            Aad::from(aad),
            &mut buf,
        )
        .map_err(|_| MlsError::PqOpenFailed)?;
    plaintext
        .try_into()
        .map(PqSecret::new)
        .map_err(|_| MlsError::PqMalformed("unwrapped salt length mismatch".into()))
}

/// One member's KEM-DEM entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PqEntry {
    leaf_index: u32,
    ct: Vec<u8>,
    nonce: [u8; GCM_NONCE_BYTES],
    w: [u8; SALT_BYTES + GCM_TAG_BYTES],
}

impl PqEntry {
    /// Leaf index this entry is addressed to.
    #[must_use]
    pub const fn leaf_index(&self) -> u32 {
        self.leaf_index
    }

    /// ML-KEM ciphertext.
    #[must_use]
    pub fn ciphertext(&self) -> &[u8] {
        &self.ct
    }

    /// AES-GCM nonce.
    #[must_use]
    pub const fn nonce(&self) -> &[u8; GCM_NONCE_BYTES] {
        &self.nonce
    }

    /// Wrapped group salt.
    #[must_use]
    pub const fn wrapped_salt(&self) -> &[u8; SALT_BYTES + GCM_TAG_BYTES] {
        &self.w
    }
}

/// A recipient's ML-KEM public key, addressed by leaf index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PqRecipient {
    /// Recipient leaf index.
    pub leaf_index: u32,
    /// Recipient ML-KEM-768 public key (1184 bytes).
    pub kyber_public: Vec<u8>,
}

/// Encoded `ghost-pq-commit-v1` TLV.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PqCommit {
    entries: Vec<PqEntry>,
    commitment: [u8; COMMITMENT_BYTES],
}

impl PqCommit {
    /// Build a commit for `recipients`: sample `S`, KEM-DEM wrap it per member,
    /// and commit to the resulting `epoch_secret_final`.
    ///
    /// Returns the commit and the group salt `S` (zeroized on drop). The salt is
    /// only needed by the committer to (re)compute `epoch_secret_final`; it is
    /// never transmitted.
    pub fn build(
        group_id: &[u8],
        epoch: u64,
        mls_epoch_secret: &[u8; SALT_BYTES],
        recipients: &[PqRecipient],
    ) -> Result<(Self, PqSecret), MlsError> {
        let mut sorted: Vec<&PqRecipient> = recipients.iter().collect();
        sorted.sort_by_key(|r| r.leaf_index);
        if sorted.is_empty() {
            return Err(MlsError::PqMalformed("empty recipient set".into()));
        }
        if sorted.len() > MAX_PQ_GROUP_SIZE {
            return Err(MlsError::PqGroupTooLarge(sorted.len()));
        }
        for pair in sorted.windows(2) {
            if pair[0].leaf_index == pair[1].leaf_index {
                return Err(MlsError::PqMalformed(
                    "duplicate recipient leaf index".into(),
                ));
            }
        }

        let mut salt_bytes = [0u8; SALT_BYTES];
        OsRng.fill_bytes(&mut salt_bytes);
        let salt = PqSecret(salt_bytes);

        let mut entries = Vec::with_capacity(sorted.len());
        for recipient in sorted {
            let public_key = HybridKyberPublicKey::from_bytes(&recipient.kyber_public)
                .map_err(|e| MlsError::PqCrypto(e.to_string()))?;
            let (ss_bytes, ct) = public_key
                .encapsulate()
                .map_err(|e| MlsError::PqCrypto(e.to_string()))?;
            let ss: [u8; SALT_BYTES] = ss_bytes
                .as_slice()
                .try_into()
                .map_err(|_| MlsError::PqCrypto("unexpected ML-KEM shared secret length".into()))?;
            let ss = PqSecret(ss);
            let key_m = derive_key_m(ss.as_bytes(), group_id, epoch, recipient.leaf_index)?;

            let mut nonce = [0u8; GCM_NONCE_BYTES];
            OsRng.fill_bytes(&mut nonce);
            let aad = pq_aad(group_id, epoch, recipient.leaf_index);
            let w = seal_salt(key_m.as_bytes(), &nonce, salt.as_bytes(), &aad)?;
            entries.push(PqEntry {
                leaf_index: recipient.leaf_index,
                ct,
                nonce,
                w,
            });
        }

        let epoch_secret_final =
            derive_epoch_secret_final(mls_epoch_secret, salt.as_bytes(), group_id, epoch)?;
        Ok((
            Self {
                entries,
                commitment: commitment(epoch_secret_final.as_bytes()),
            },
            salt,
        ))
    }

    fn validate_order(&self) -> Result<(), MlsError> {
        if self.entries.is_empty() {
            return Err(MlsError::PqMalformed("empty recipient set".into()));
        }
        for pair in self.entries.windows(2) {
            if pair[0].leaf_index >= pair[1].leaf_index {
                return Err(MlsError::PqMalformed(
                    "recipient entries must be strictly ascending".into(),
                ));
            }
        }
        Ok(())
    }

    /// Encode to `0x01 || u32 N || N entries || commitment`.
    pub fn encode(&self) -> Result<Vec<u8>, MlsError> {
        self.validate_order()?;
        let total = COMMIT_HEADER_BYTES
            .checked_add(self.entries.len().saturating_mul(PQ_ENTRY_BYTES))
            .and_then(|v| v.checked_add(COMMITMENT_BYTES))
            .ok_or_else(|| MlsError::PqMalformed("commit size overflow".into()))?;
        if total > MAX_PQ_COMMIT_TLV_BYTES {
            return Err(MlsError::PqFrameTooLarge(total));
        }
        let mut out = Vec::with_capacity(total);
        out.push(GHOST_PQ_COMMIT_TAG);
        out.extend_from_slice(&(self.entries.len() as u32).to_be_bytes());
        for entry in &self.entries {
            out.extend_from_slice(&entry.leaf_index.to_be_bytes());
            out.extend_from_slice(&entry.ct);
            out.extend_from_slice(&entry.nonce);
            out.extend_from_slice(&entry.w);
        }
        out.extend_from_slice(&self.commitment);
        Ok(out)
    }

    /// Decode a commit TLV, validating tag, size, and entry ordering.
    pub fn decode(bytes: &[u8]) -> Result<Self, MlsError> {
        if bytes.len() > MAX_PQ_COMMIT_TLV_BYTES {
            return Err(MlsError::PqFrameTooLarge(bytes.len()));
        }
        if bytes.len() < COMMIT_HEADER_BYTES + COMMITMENT_BYTES {
            return Err(MlsError::PqMalformed("truncated commit TLV".into()));
        }
        if bytes[0] != GHOST_PQ_COMMIT_TAG {
            return Err(MlsError::PqMalformed("bad commit TLV tag".into()));
        }
        let count = u32::from_be_bytes(
            bytes[1..COMMIT_HEADER_BYTES]
                .try_into()
                .map_err(|_| MlsError::PqMalformed("bad recipient count".into()))?,
        ) as usize;
        if count > MAX_PQ_GROUP_SIZE {
            return Err(MlsError::PqGroupTooLarge(count));
        }
        let body = count
            .checked_mul(PQ_ENTRY_BYTES)
            .ok_or_else(|| MlsError::PqMalformed("commit size overflow".into()))?;
        let expected = COMMIT_HEADER_BYTES + body + COMMITMENT_BYTES;
        if bytes.len() != expected {
            return Err(MlsError::PqMalformed(format!(
                "commit TLV length {} does not match {}",
                bytes.len(),
                expected
            )));
        }

        let mut offset = COMMIT_HEADER_BYTES;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let leaf_index = u32::from_be_bytes(
                bytes[offset..offset + 4]
                    .try_into()
                    .map_err(|_| MlsError::PqMalformed("bad leaf index".into()))?,
            );
            offset += 4;
            let ct = bytes[offset..offset + KYBER_CIPHERTEXT_BYTES].to_vec();
            offset += KYBER_CIPHERTEXT_BYTES;
            let mut nonce = [0u8; GCM_NONCE_BYTES];
            nonce.copy_from_slice(&bytes[offset..offset + GCM_NONCE_BYTES]);
            offset += GCM_NONCE_BYTES;
            let mut w = [0u8; SALT_BYTES + GCM_TAG_BYTES];
            w.copy_from_slice(&bytes[offset..offset + SALT_BYTES + GCM_TAG_BYTES]);
            offset += SALT_BYTES + GCM_TAG_BYTES;
            entries.push(PqEntry {
                leaf_index,
                ct,
                nonce,
                w,
            });
        }
        let mut commitment = [0u8; COMMITMENT_BYTES];
        commitment.copy_from_slice(&bytes[offset..offset + COMMITMENT_BYTES]);
        let commit = Self {
            entries,
            commitment,
        };
        commit.validate_order()?;
        Ok(commit)
    }

    /// The member's KEM-DEM entry, if any.
    #[must_use]
    pub fn entry_for(&self, leaf_index: u32) -> Option<&PqEntry> {
        self.entries.iter().find(|e| e.leaf_index == leaf_index)
    }

    /// All entries in wire order.
    #[must_use]
    pub fn entries(&self) -> &[PqEntry] {
        &self.entries
    }

    /// Decapsulate the local KEM-DEM entry and reconstruct
    /// `epoch_secret_final`, verifying the commitment (fail-closed).
    pub fn process(
        &self,
        group_id: &[u8],
        epoch: u64,
        my_leaf_index: u32,
        kyber: &HybridKyberKeyPair,
        mls_epoch_secret: &[u8; SALT_BYTES],
    ) -> Result<PqSecret, MlsError> {
        let (epoch_secret_final, _salt) =
            self.process_with_salt(group_id, epoch, my_leaf_index, kyber, mls_epoch_secret)?;
        Ok(epoch_secret_final)
    }

    /// Like [`PqCommit::process`] but also returns the recovered group salt.
    pub fn process_with_salt(
        &self,
        group_id: &[u8],
        epoch: u64,
        my_leaf_index: u32,
        kyber: &HybridKyberKeyPair,
        mls_epoch_secret: &[u8; SALT_BYTES],
    ) -> Result<(PqSecret, PqSecret), MlsError> {
        self.validate_order()?;
        let entry = self
            .entry_for(my_leaf_index)
            .ok_or(MlsError::PqMissingSelfEntry)?;

        let ss_bytes = kyber
            .decapsulate(&entry.ct)
            .map_err(|e| MlsError::PqCrypto(e.to_string()))?;
        let ss: [u8; SALT_BYTES] = ss_bytes
            .as_slice()
            .try_into()
            .map_err(|_| MlsError::PqCrypto("unexpected ML-KEM shared secret length".into()))?;
        let ss = PqSecret(ss);
        let key_m = derive_key_m(ss.as_bytes(), group_id, epoch, my_leaf_index)?;

        let aad = pq_aad(group_id, epoch, my_leaf_index);
        let salt = open_salt(key_m.as_bytes(), &entry.nonce, &entry.w, &aad)?;

        let epoch_secret_final =
            derive_epoch_secret_final(mls_epoch_secret, salt.as_bytes(), group_id, epoch)?;
        if commitment(epoch_secret_final.as_bytes()) != self.commitment {
            return Err(MlsError::PqCommitmentMismatch);
        }
        Ok((epoch_secret_final, salt))
    }
}
