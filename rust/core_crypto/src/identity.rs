use crate::error::{CryptoError, Result};
use aws_lc_rs::kem::{Ciphertext, DecapsulationKey, EncapsulationKey, ML_KEM_768};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::RngCore;
use ml_dsa::{
    signature::{Keypair, Signer as MlDsaSigner, Verifier as MlDsaVerifier},
    EncodedVerifyingKey, MlDsa65, SigningKey as MlDsaSigningKey, VerifyingKey as MlDsaVerifyingKey,
    B32,
};
use zeroize::Zeroize;

/// ML-KEM-768 public key size in bytes.
pub const KYBER_PUBLIC_KEY_BYTES: usize = 1184;
/// ML-KEM-768 secret key size in bytes.
pub const KYBER_SECRET_KEY_BYTES: usize = 2400;
/// ML-KEM-768 ciphertext size in bytes.
pub const KYBER_CIPHERTEXT_BYTES: usize = 1088;
/// ML-DSA-65 public key length from FIPS 204.
pub const ML_DSA_65_PUBLIC_KEY_BYTES: usize = 1952;
/// ML-DSA-65 signature length from FIPS 204.
pub const ML_DSA_65_SIGNATURE_BYTES: usize = 3309;

/// A key is considered "all zero" (uninitialized / wiped) and rejected.
fn is_all_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| *b == 0)
}

pub struct IdentityKeypair {
    signing_key: SigningKey,
}

impl IdentityKeypair {
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut seed);
        let signing_key = SigningKey::from_bytes(&seed);
        seed.zeroize();
        Self { signing_key }
    }

    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let signing_key = SigningKey::from_bytes(seed);
        Self { signing_key }
    }

    pub fn public_key(&self) -> VerifyingKey {
        self.signing_key.verifying_key()
    }

    pub fn public_key_base64(&self) -> String {
        let pk = self.public_key();
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, pk.to_bytes())
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    pub fn verify(
        public_key: &VerifyingKey,
        message: &[u8],
        signature_bytes: &[u8; 64],
    ) -> Result<()> {
        let signature = Signature::from_bytes(signature_bytes);
        public_key
            .verify(message, &signature)
            .map_err(|_| CryptoError::SignatureVerificationFailed)
    }
}

/// ML-DSA-65 signing keypair (NIST FIPS 204), independent of Ed25519.
///
/// The 32-byte seed is intended for encrypted-at-rest persistence. It must not
/// be derived from the Ed25519 secret, since that would let recovery of the
/// classical key also recover the post-quantum signing key.
pub struct MlDsaIdentityKeypair {
    signing_key: MlDsaSigningKey<MlDsa65>,
}

impl MlDsaIdentityKeypair {
    pub fn from_seed(seed: &[u8; 32]) -> Result<Self> {
        let seed = B32::try_from(seed.as_slice()).map_err(|_| CryptoError::InvalidKeyLength)?;
        Ok(Self {
            signing_key: MlDsaSigningKey::from_seed(&seed),
        })
    }

    pub fn public_key_bytes(&self) -> Vec<u8> {
        self.signing_key
            .verifying_key()
            .encode()
            .as_slice()
            .to_vec()
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.signing_key.sign(message).encode().as_slice().to_vec()
    }

    pub fn create_rotation_certificate(
        ed_identity_seed: &[u8; 32],
        previous_seed: &[u8; 32],
        new_seed: &[u8; 32],
        generation: u64,
    ) -> Result<MlDsaKeyRotationCertificate> {
        let next_generation = generation
            .checked_add(1)
            .ok_or(CryptoError::InvalidKeyFormat)?;
        let previous_key = Self::from_seed(previous_seed)?;
        let new_key = Self::from_seed(new_seed)?;
        let previous_public_key = previous_key.public_key_bytes();
        let new_public_key = new_key.public_key_bytes();
        if previous_public_key == new_public_key {
            return Err(CryptoError::InvalidKeyFormat);
        }

        let signing_data = key_rotation_signing_data(
            generation,
            next_generation,
            &previous_public_key,
            &new_public_key,
        );
        let ed_identity_key = SigningKey::from_bytes(ed_identity_seed);
        Ok(MlDsaKeyRotationCertificate {
            version: 1,
            previous_generation: generation,
            generation: next_generation,
            previous_public_key,
            public_key: new_public_key,
            ed_identity_signature: ed_identity_key.sign(&signing_data).to_bytes().to_vec(),
            previous_key_signature: previous_key.sign(&signing_data),
            new_key_proof: new_key.sign(&signing_data),
        })
    }

    pub fn verify_key_rotation(
        certificate: &MlDsaKeyRotationCertificate,
        trusted_previous_public_key: &[u8],
        ed_identity_public_key: &[u8],
        trusted_generation: u64,
    ) -> Result<()> {
        if certificate.version != 1
            || certificate.previous_generation != trusted_generation
            || certificate.generation
                != trusted_generation
                    .checked_add(1)
                    .ok_or(CryptoError::InvalidKeyFormat)?
            || certificate.previous_public_key != trusted_previous_public_key
        {
            return Err(CryptoError::InvalidKeyFormat);
        }
        let signing_data = key_rotation_signing_data(
            certificate.previous_generation,
            certificate.generation,
            &certificate.previous_public_key,
            &certificate.public_key,
        );
        let ed_public: [u8; 32] = ed_identity_public_key
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyLength)?;
        let ed_verifying_key =
            VerifyingKey::from_bytes(&ed_public).map_err(|_| CryptoError::InvalidKeyFormat)?;
        let ed_signature: [u8; 64] = certificate
            .ed_identity_signature
            .as_slice()
            .try_into()
            .map_err(|_| CryptoError::InvalidSignatureLength)?;
        ed_verifying_key
            .verify(&signing_data, &Signature::from_bytes(&ed_signature))
            .map_err(|_| CryptoError::InvalidSignature)?;
        Self::verify(
            trusted_previous_public_key,
            &signing_data,
            &certificate.previous_key_signature,
        )?;
        Self::verify(
            &certificate.public_key,
            &signing_data,
            &certificate.new_key_proof,
        )
    }

    pub fn verify(public_key: &[u8], message: &[u8], signature: &[u8]) -> Result<()> {
        if public_key.len() != ML_DSA_65_PUBLIC_KEY_BYTES
            || signature.len() != ML_DSA_65_SIGNATURE_BYTES
        {
            return Err(CryptoError::InvalidSignatureLength);
        }
        let encoded_key = EncodedVerifyingKey::<MlDsa65>::try_from(public_key)
            .map_err(|_| CryptoError::InvalidKeyFormat)?;
        let verifying_key = MlDsaVerifyingKey::<MlDsa65>::decode(&encoded_key);
        let signature = ml_dsa::Signature::<MlDsa65>::try_from(signature)
            .map_err(|_| CryptoError::InvalidSignature)?;
        verifying_key
            .verify(message, &signature)
            .map_err(|_| CryptoError::InvalidSignature)
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MlDsaKeyRotationCertificate {
    pub version: u8,
    pub previous_generation: u64,
    pub generation: u64,
    pub previous_public_key: Vec<u8>,
    pub public_key: Vec<u8>,
    pub ed_identity_signature: Vec<u8>,
    pub previous_key_signature: Vec<u8>,
    pub new_key_proof: Vec<u8>,
}

fn key_rotation_signing_data(
    previous_generation: u64,
    generation: u64,
    previous_public_key: &[u8],
    public_key: &[u8],
) -> Vec<u8> {
    let mut data = b"ghost:ml-dsa-identity-rotation:v1".to_vec();
    data.extend_from_slice(&previous_generation.to_be_bytes());
    data.extend_from_slice(&generation.to_be_bytes());
    data.extend_from_slice(&(previous_public_key.len() as u32).to_be_bytes());
    data.extend_from_slice(previous_public_key);
    data.extend_from_slice(&(public_key.len() as u32).to_be_bytes());
    data.extend_from_slice(public_key);
    data
}

/// Hybrid PQ KEM key pair (ML-KEM-768 / FIPS 203).
///
/// The secret key is held as a `DecapsulationKey` that is zeroized on drop.
/// Parsing a pair from bytes validates BOTH components: structural
/// length/canonicality (via the ML-KEM parser) AND functional consistency,
/// by running an encapsulate/decapsulate round trip so a mismatched or
/// corrupted secret can never silently produce wrong shared secrets later.
pub struct HybridKyberKeyPair {
    decapsulation_key: DecapsulationKey,
    public_key_bytes: Vec<u8>,
}

impl HybridKyberKeyPair {
    pub fn generate() -> Result<Self> {
        let decapsulation_key = DecapsulationKey::generate(&ML_KEM_768).map_err(|e| {
            CryptoError::KyberError(format!("ML-KEM-768 key generation failed: {:?}", e))
        })?;
        let encapsulation_key = decapsulation_key.encapsulation_key().map_err(|e| {
            CryptoError::KyberError(format!(
                "ML-KEM-768 encapsulation key derivation failed: {:?}",
                e
            ))
        })?;
        let public_key_bytes = encapsulation_key
            .key_bytes()
            .map_err(|e| {
                CryptoError::KyberError(format!(
                    "ML-KEM-768 public key serialization failed: {:?}",
                    e
                ))
            })?
            .as_ref()
            .to_vec();
        Ok(Self {
            decapsulation_key,
            public_key_bytes,
        })
    }

    pub fn public_key_bytes(&self) -> Vec<u8> {
        self.public_key_bytes.clone()
    }

    /// Raw secret key bytes for encrypted-at-rest persistence.
    ///
    /// The returned copy is owned by the caller and is NOT covered by this
    /// struct's `Drop` zeroize; callers must persist it only ciphertext and
    /// wipe their copy when done (`Vec::zeroize`).
    pub fn secret_key_bytes(&self) -> Result<Vec<u8>> {
        let bytes = self.decapsulation_key.key_bytes().map_err(|e| {
            CryptoError::KyberError(format!(
                "ML-KEM-768 secret key serialization failed: {:?}",
                e
            ))
        })?;
        Ok(bytes.as_ref().to_vec())
    }

    pub fn from_bytes(public_bytes: &[u8], secret_bytes: &[u8]) -> Result<Self> {
        if public_bytes.len() != KYBER_PUBLIC_KEY_BYTES {
            return Err(CryptoError::InvalidKey(format!(
                "ML-KEM public key must be {KYBER_PUBLIC_KEY_BYTES} bytes, got {}",
                public_bytes.len()
            )));
        }
        if secret_bytes.len() != KYBER_SECRET_KEY_BYTES {
            return Err(CryptoError::InvalidKey(format!(
                "ML-KEM secret key must be {KYBER_SECRET_KEY_BYTES} bytes, got {}",
                secret_bytes.len()
            )));
        }
        if is_all_zero(secret_bytes) {
            return Err(CryptoError::InvalidKey(
                "ML-KEM secret key is all-zero (wiped or uninitialized)".to_string(),
            ));
        }

        let decapsulation_key = DecapsulationKey::new(&ML_KEM_768, secret_bytes).map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM secret key load failed: {:?}", e))
        })?;

        // Verify the public key matches: build it directly from the raw
        // public bytes (aws-lc-rs PR #1029: DecapsulationKey::new never
        // provides an EncapsulationKey via encapsulation_key()).
        let encapsulation_key = EncapsulationKey::new(&ML_KEM_768, public_bytes).map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM public key load failed: {:?}", e))
        })?;
        let derived_public = encapsulation_key.key_bytes().map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM public key serialization failed: {:?}", e))
        })?;
        if derived_public.as_ref() != public_bytes {
            return Err(CryptoError::InvalidKey(
                "ML-KEM public key does not match secret key".to_string(),
            ));
        }

        // Functional verification: encapsulate/decapsulate round trip
        let encapsulation_key = EncapsulationKey::new(&ML_KEM_768, public_bytes).map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM public key load failed: {:?}", e))
        })?;
        let (ciphertext, shared_secret) = encapsulation_key.encapsulate().map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM encapsulation failed: {:?}", e))
        })?;
        let recovered = decapsulation_key.decapsulate(ciphertext).map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM decapsulation failed: {:?}", e))
        })?;
        if shared_secret.as_ref() != recovered.as_ref() {
            return Err(CryptoError::InvalidKey(
                "ML-KEM public/secret key pair is inconsistent".to_string(),
            ));
        }

        Ok(Self {
            decapsulation_key,
            public_key_bytes: public_bytes.to_vec(),
        })
    }

    pub fn public_key(&self) -> Result<HybridKyberPublicKey> {
        Ok(HybridKyberPublicKey {
            inner: EncapsulationKey::new(&ML_KEM_768, &self.public_key_bytes)
                .map_err(|e| CryptoError::InvalidKey(format!("re-parse failed: {:?}", e)))?,
        })
    }

    /// Verify that this key pair is internally consistent (encapsulation
    /// under the stored public key decapsulates to the same shared secret).
    pub fn verify_consistency(&self) -> Result<()> {
        let encapsulation_key = EncapsulationKey::new(&ML_KEM_768, &self.public_key_bytes)
            .map_err(|e| {
                CryptoError::InvalidKey(format!("ML-KEM public key load failed: {:?}", e))
            })?;
        let (ciphertext, shared_secret) = encapsulation_key.encapsulate().map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM encapsulation failed: {:?}", e))
        })?;
        let recovered = self
            .decapsulation_key
            .decapsulate(ciphertext)
            .map_err(|e| {
                CryptoError::InvalidKey(format!("ML-KEM decapsulation failed: {:?}", e))
            })?;
        if shared_secret.as_ref() != recovered.as_ref() {
            return Err(CryptoError::InvalidKey(
                "ML-KEM public/secret key pair is inconsistent".to_string(),
            ));
        }
        Ok(())
    }

    pub fn encapsulate(&self) -> Result<(Vec<u8>, Vec<u8>)> {
        let encapsulation_key = EncapsulationKey::new(&ML_KEM_768, &self.public_key_bytes)
            .map_err(|e| {
                CryptoError::InvalidKey(format!("ML-KEM public key load failed: {:?}", e))
            })?;
        let (ciphertext, shared_secret) = encapsulation_key.encapsulate().map_err(|e| {
            CryptoError::DecryptionFailed(format!("ML-KEM encapsulation failed: {:?}", e))
        })?;
        Ok((
            shared_secret.as_ref().to_vec(),
            ciphertext.as_ref().to_vec(),
        ))
    }

    pub fn decapsulate(&self, ciphertext_bytes: &[u8]) -> Result<Vec<u8>> {
        if ciphertext_bytes.len() != KYBER_CIPHERTEXT_BYTES {
            return Err(CryptoError::DecryptionFailed(format!(
                "Invalid ML-KEM ciphertext length: expected {KYBER_CIPHERTEXT_BYTES}, got {}",
                ciphertext_bytes.len()
            )));
        }
        let ciphertext = Ciphertext::from(ciphertext_bytes);
        let shared_secret = self
            .decapsulation_key
            .decapsulate(ciphertext)
            .map_err(|e| {
                CryptoError::DecryptionFailed(format!("ML-KEM decapsulation failed: {:?}", e))
            })?;
        Ok(shared_secret.as_ref().to_vec())
    }
}

impl Drop for HybridKyberKeyPair {
    fn drop(&mut self) {
        // The DecapsulationKey internally uses zeroize, but we also clear our copy
        self.public_key_bytes.zeroize();
    }
}

/// Encapsulation-only view of an ML-KEM-768 public key.
///
/// Deliberately holds no secret material and cannot decapsulate.
pub struct HybridKyberPublicKey {
    inner: EncapsulationKey,
}

impl HybridKyberPublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != KYBER_PUBLIC_KEY_BYTES {
            return Err(CryptoError::InvalidKey(format!(
                "ML-KEM public key must be {KYBER_PUBLIC_KEY_BYTES} bytes, got {}",
                bytes.len()
            )));
        }
        if is_all_zero(bytes) {
            return Err(CryptoError::InvalidKey(
                "ML-KEM public key is all-zero (wiped or uninitialized)".to_string(),
            ));
        }
        let inner = EncapsulationKey::new(&ML_KEM_768, bytes).map_err(|e| {
            CryptoError::InvalidKey(format!("ML-KEM public key load failed: {:?}", e))
        })?;
        Ok(Self { inner })
    }

    pub fn as_bytes(&self) -> Result<Vec<u8>> {
        let bytes = self.inner.key_bytes().map_err(|e| {
            CryptoError::InvalidKey(format!(
                "ML-KEM-768 public key serialization failed: {:?}",
                e
            ))
        })?;
        Ok(bytes.as_ref().to_vec())
    }

    pub fn encapsulate(&self) -> Result<(Vec<u8>, Vec<u8>)> {
        let (ciphertext, shared_secret) = self.inner.encapsulate().map_err(|e| {
            CryptoError::DecryptionFailed(format!("ML-KEM encapsulation failed: {:?}", e))
        })?;
        Ok((
            shared_secret.as_ref().to_vec(),
            ciphertext.as_ref().to_vec(),
        ))
    }
}

#[cfg(test)]
mod ml_dsa_rotation_tests {
    use super::*;

    #[test]
    fn rotation_requires_previous_trust_and_contiguous_generation() {
        let ed_identity = SigningKey::from_bytes(&[0x42; 32]);
        let old_seed = [0x11; 32];
        let new_seed = [0x22; 32];
        let old_key = MlDsaIdentityKeypair::from_seed(&old_seed).unwrap();
        let certificate = MlDsaIdentityKeypair::create_rotation_certificate(
            &ed_identity.to_bytes(),
            &old_seed,
            &new_seed,
            4,
        )
        .unwrap();

        MlDsaIdentityKeypair::verify_key_rotation(
            &certificate,
            &old_key.public_key_bytes(),
            &ed_identity.verifying_key().to_bytes(),
            4,
        )
        .unwrap();

        assert!(MlDsaIdentityKeypair::verify_key_rotation(
            &certificate,
            &old_key.public_key_bytes(),
            &ed_identity.verifying_key().to_bytes(),
            3,
        )
        .is_err());
        let mut tampered = certificate;
        tampered.public_key[0] ^= 1;
        assert!(MlDsaIdentityKeypair::verify_key_rotation(
            &tampered,
            &old_key.public_key_bytes(),
            &ed_identity.verifying_key().to_bytes(),
            4,
        )
        .is_err());
    }
}
