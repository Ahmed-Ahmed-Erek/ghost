use anyhow::{anyhow, Result};
use bip39::{Language, Mnemonic};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use std::convert::TryInto;
use std::fmt;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

pub const KEY_LENGTH: usize = 32;
pub const NONCE_LENGTH: usize = 24;

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct IdentityKeypair {
    pub ed_private: Vec<u8>,
    pub ed_public: Vec<u8>,
    pub x_private: Vec<u8>,
    pub x_public: Vec<u8>,
    pub kyber_public: Vec<u8>,
    pub kyber_private: Vec<u8>,
    pub ml_dsa_seed: Vec<u8>,
    pub ml_dsa_public: Vec<u8>,
    pub ml_dsa_generation: u64,
}

impl fmt::Debug for IdentityKeypair {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IdentityKeypair")
            .field("ed_public", &self.ed_public)
            .field("ml_dsa_public", &self.ml_dsa_public)
            .field("ml_dsa_generation", &self.ml_dsa_generation)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct SessionKeys {
    pub root_key: Vec<u8>,
    pub send_key: Vec<u8>,
    pub recv_key: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct EncryptedPayload {
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

impl IdentityKeypair {
    pub fn new() -> Result<Self> {
        let mut rng = OsRng;
        let signing_key = SigningKey::generate(&mut rng);
        let verifying_key = signing_key.verifying_key();

        let x_private = X25519StaticSecret::random_from_rng(rng);
        let x_public = X25519PublicKey::from(&x_private);

        let (kyber_pk, kyber_sk) = self::kyber::generate_keypair()?;
        let mut ml_dsa_seed = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(&mut ml_dsa_seed[..]);
        let ml_dsa_key = core_crypto::MlDsaIdentityKeypair::from_seed(&ml_dsa_seed)?;

        let identity = IdentityKeypair {
            ed_private: signing_key.to_bytes().to_vec(),
            ed_public: verifying_key.to_bytes().to_vec(),
            x_private: x_private.to_bytes().to_vec(),
            x_public: x_public.as_bytes().to_vec(),
            kyber_public: kyber_pk,
            kyber_private: kyber_sk,
            ml_dsa_seed: ml_dsa_seed.to_vec(),
            ml_dsa_public: ml_dsa_key.public_key_bytes(),
            ml_dsa_generation: 1,
        };
        Ok(identity)
    }

    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        let secret: [u8; 32] = self
            .ed_private
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 secret key length"))?;
        let signing_key = SigningKey::from_bytes(&secret);
        Ok(signing_key.sign(message).to_bytes().to_vec())
    }

    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<()> {
        let public_bytes: [u8; 32] = self
            .ed_public
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("Invalid Ed25519 public key length"))?;
        let verifying_key = VerifyingKey::from_bytes(&public_bytes)
            .map_err(|e| anyhow!("Invalid Ed25519 public key: {:?}", e))?;
        let signature_bytes: [u8; 64] = signature
            .try_into()
            .map_err(|_| anyhow!("Signature must be 64 bytes"))?;
        let sig = Signature::from_bytes(&signature_bytes);
        verifying_key
            .verify(message, &sig)
            .map_err(|e| anyhow!("Signature verification failed: {:?}", e))
    }
}

pub fn x25519_shared_secret(private_key: &[u8], public_key: &[u8]) -> Result<[u8; KEY_LENGTH]> {
    let priv_bytes: [u8; 32] = private_key
        .try_into()
        .map_err(|_| anyhow!("Static secret must be 32 bytes"))?;
    let pub_bytes: [u8; 32] = public_key
        .try_into()
        .map_err(|_| anyhow!("Public key must be 32 bytes"))?;
    let private = X25519StaticSecret::from(priv_bytes);
    let public = X25519PublicKey::from(pub_bytes);
    Ok(private.diffie_hellman(&public).to_bytes())
}

pub fn derive_session_keys(shared_secret: &[u8], info: &[u8]) -> Result<SessionKeys> {
    if shared_secret.len() != KEY_LENGTH {
        return Err(anyhow!("Shared secret must be 32 bytes"));
    }
    let hkdf = Hkdf::<Sha256>::new(None, shared_secret);
    let mut okm = [0u8; KEY_LENGTH * 3];
    hkdf.expand(info, &mut okm)
        .map_err(|e| anyhow!("HKDF session keys derivation failed: {:?}", e))?;
    Ok(SessionKeys {
        root_key: okm[..KEY_LENGTH].to_vec(),
        send_key: okm[KEY_LENGTH..KEY_LENGTH * 2].to_vec(),
        recv_key: okm[KEY_LENGTH * 2..KEY_LENGTH * 3].to_vec(),
    })
}

/// delegates to `core_crypto::aead` (single XChaCha20Poly1305 implementation).
/// The legacy `EncryptedPayload { nonce, ciphertext }` split is preserved for
/// DB/wire compatibility; internally the nonce is generated and consumed by
/// core_crypto.
pub fn encrypt_payload(key: &[u8], plaintext: &[u8], aad: &[u8]) -> Result<EncryptedPayload> {
    if key.len() != KEY_LENGTH {
        return Err(anyhow!("Encryption key must be 32 bytes"));
    }
    let key_arr: [u8; KEY_LENGTH] = key
        .try_into()
        .map_err(|_| anyhow!("Encryption key must be 32 bytes"))?;
    let combined = core_crypto::aead::encrypt(&key_arr, plaintext, aad)
        .map_err(|e| anyhow!("Encryption failed: {e}"))?;
    Ok(EncryptedPayload {
        nonce: combined[..NONCE_LENGTH].to_vec(),
        ciphertext: combined[NONCE_LENGTH..].to_vec(),
    })
}

pub fn encrypt_with_nonce(
    key: &[u8],
    plaintext: &[u8],
    nonce: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    if key.len() != KEY_LENGTH {
        return Err(anyhow!("Encryption key must be 32 bytes"));
    }
    if nonce.len() != NONCE_LENGTH {
        return Err(anyhow!("Nonce must be 24 bytes"));
    }
    let key_arr: [u8; KEY_LENGTH] = key
        .try_into()
        .map_err(|_| anyhow!("Encryption key must be 32 bytes"))?;
    let nonce_arr: [u8; NONCE_LENGTH] = nonce
        .try_into()
        .map_err(|_| anyhow!("Nonce must be 24 bytes"))?;
    core_crypto::aead::encrypt_with_nonce(&key_arr, plaintext, &nonce_arr, aad)
        .map_err(|e| anyhow!("Encryption failed: {e}"))
}

pub fn decrypt_payload(key: &[u8], nonce: &[u8], ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if key.len() != KEY_LENGTH {
        return Err(anyhow!("Decryption key must be 32 bytes"));
    }
    if nonce.len() != NONCE_LENGTH {
        return Err(anyhow!("Nonce must be 24 bytes"));
    }
    let key_arr: [u8; KEY_LENGTH] = key
        .try_into()
        .map_err(|_| anyhow!("Decryption key must be 32 bytes"))?;
    let nonce_arr: [u8; NONCE_LENGTH] = nonce
        .try_into()
        .map_err(|_| anyhow!("Nonce must be 24 bytes"))?;
    core_crypto::aead::decrypt_with_nonce(&key_arr, &nonce_arr, ciphertext, aad)
        .map_err(|e| anyhow!("Decryption failed: {e}"))
}

pub fn derive_session_keys_vec(
    shared_secret: Vec<u8>,
    info: Vec<u8>,
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let sk = derive_session_keys(&shared_secret, &info)?;
    Ok((sk.root_key, sk.send_key, sk.recv_key))
}

pub fn x25519_shared_vec(private_key: Vec<u8>, public_key: Vec<u8>) -> Result<Vec<u8>> {
    let s = x25519_shared_secret(&private_key, &public_key)?;
    Ok(s.to_vec())
}

pub fn encrypt_with_key_vec(
    key: Vec<u8>,
    plaintext: Vec<u8>,
    aad: Vec<u8>,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let p = encrypt_payload(&key, &plaintext, &aad)?;
    Ok((p.nonce, p.ciphertext))
}

pub fn decrypt_with_key_vec(
    key: Vec<u8>,
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
    aad: Vec<u8>,
) -> Result<Vec<u8>> {
    decrypt_payload(&key, &nonce, &ciphertext, &aad)
}

pub fn generate_mnemonic() -> Result<String> {
    let mut entropy = [0u8; 32];
    OsRng.fill_bytes(&mut entropy);
    let m = Mnemonic::from_entropy(&entropy)
        .map_err(|e| anyhow!("Failed to generate mnemonic: {:?}", e))?;
    Ok(m.to_string())
}

pub fn seed_from_mnemonic(mnemonic: String, passphrase: Option<String>) -> Result<Vec<u8>> {
    let m = Mnemonic::parse_in_normalized(Language::English, &mnemonic)
        .map_err(|e| anyhow!("Invalid mnemonic: {:?}", e))?;
    let pass = passphrase.unwrap_or_default();
    Ok(m.to_seed(pass).to_vec())
}

pub fn identity_from_seed(mut seed: Vec<u8>) -> Result<IdentityKeypair> {
    let pq_hk = Hkdf::<Sha256>::new(Some(b"ghost-identity-ml-dsa-65-v1"), &seed);
    let mut ml_dsa_seed = Zeroizing::new([0u8; 32]);
    pq_hk
        .expand(b"FIPS-204 signing seed", &mut ml_dsa_seed[..])
        .map_err(|e| anyhow!("ML-DSA seed derivation failed: {:?}", e))?;
    let ml_dsa_key = core_crypto::MlDsaIdentityKeypair::from_seed(&ml_dsa_seed)?;

    let hk = Hkdf::<Sha256>::new(None, &seed);
    let mut okm = [0u8; 128];
    let expansion = hk.expand(b"ghost-identity", &mut okm);
    seed.zeroize();
    expansion.map_err(|e| anyhow!("HKDF failed: {:?}", e))?;

    let mut ed_seed = [0u8; 32];
    let mut x_seed = [0u8; 32];
    ed_seed.copy_from_slice(&okm[..32]);
    x_seed.copy_from_slice(&okm[32..64]);
    okm.zeroize();

    let signing_key = SigningKey::from_bytes(&ed_seed);
    let verifying_key = signing_key.verifying_key();
    let ed_private = signing_key.to_bytes();
    let ed_public = verifying_key.to_bytes();
    ed_seed.zeroize();

    let x_private = X25519StaticSecret::from(x_seed);
    x_seed.zeroize();
    let x_public = X25519PublicKey::from(&x_private);

    // aws-lc-rs exposes randomized ML-KEM key generation, not seed-based
    // derivation. Mnemonic restore therefore requires the encrypted profile
    // backup to recover the original ML-KEM keypair.
    let (kyber_public, kyber_private) = self::kyber::generate_keypair()?;

    let identity = IdentityKeypair {
        ed_private: ed_private.to_vec(),
        ed_public: ed_public.to_vec(),
        x_private: x_private.to_bytes().to_vec(),
        x_public: x_public.as_bytes().to_vec(),
        kyber_public,
        kyber_private,
        ml_dsa_seed: ml_dsa_seed.to_vec(),
        ml_dsa_public: ml_dsa_key.public_key_bytes(),
        ml_dsa_generation: 1,
    };
    Ok(identity)
}

// `core_crypto::ratchet::DoubleRatchet` (re-exported here for callers that
// previously imported via `crate::crypto::...`).
pub use core_crypto::ratchet::DoubleRatchet;
pub mod kyber;

// Re-export core_crypto x3dh types and functions
#[allow(deprecated)]
pub use core_crypto::x3dh::{
    generate_prekey_bundle_with_secrets, validate_prekey_secrets, verify_prekey_bundle,
    PreKeyBundle, PreKeySecrets,
};

/// Wrapper that extracts keys from local IdentityKeypair and calls core_crypto
pub fn generate_prekey_bundle_with_secrets_wrapper(
    identity: &IdentityKeypair,
) -> Result<(PreKeyBundle, PreKeySecrets)> {
    let ed_private: [u8; 32] = identity
        .ed_private
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("Invalid Ed25519 secret key length"))?;
    let ed_public: [u8; 32] = identity
        .ed_public
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("Invalid Ed25519 public key length"))?;
    let x_public: [u8; 32] = identity
        .x_public
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("Invalid X25519 public key length"))?;

    let ml_dsa_seed = Zeroizing::new(
        identity
            .ml_dsa_seed
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("Invalid ML-DSA-65 seed length"))?,
    );
    let ml_dsa_key = core_crypto::MlDsaIdentityKeypair::from_seed(&ml_dsa_seed)
        .map_err(|error| anyhow!("Invalid ML-DSA-65 signing key: {error}"))?;
    if ml_dsa_key.public_key_bytes() != identity.ml_dsa_public {
        return Err(anyhow!("ML-DSA-65 public/private keys do not match"));
    }

    core_crypto::x3dh::generate_hybrid_prekey_bundle_with_secrets(
        &ed_private,
        &ed_public,
        &x_public,
        &identity.kyber_public,
        &ml_dsa_seed,
    )
    .map_err(|e| anyhow!(e.to_string()))
}

#[cfg(test)]
mod tests;
