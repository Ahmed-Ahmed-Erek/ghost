//! X-Wing hybrid KEM (ML-KEM-768 + X25519).
//!
//! This implementation follows `draft-connolly-cfrg-xwing-kem-11`; it is a
//! draft-specific construction and encoding, not a claim of a finalized RFC or
//! FIPS standard. Any later draft or final specification needs a new, explicit
//! protocol suite/version rather than silently reinterpreting these bytes.
//! AWS-LC's ML-KEM API provides randomized key generation only, so deterministic
//! ML-KEM key expansion uses the already-present RustCrypto ML-KEM implementation;
//! encapsulation and decapsulation use AWS-LC.

use crate::error::{CryptoError, Result};
use crate::identity::{
    HybridKyberKeyPair, HybridKyberPublicKey, KYBER_CIPHERTEXT_BYTES, KYBER_PUBLIC_KEY_BYTES,
};
#[allow(deprecated)]
use ml_kem::ExpandedKeyEncoding;
use ml_kem::{DecapsulationKey, KeyExport, MlKem768, Seed};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha3::{
    digest::{ExtendableOutput, Update, XofReader},
    Digest, Sha3_256, Shake256,
};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroize;

const X25519_PUBLIC_KEY_BYTES: usize = 32;
const XWING_SECRET_KEY_BYTES: usize = 32;
const XWING_PUBLIC_KEY_BYTES: usize = KYBER_PUBLIC_KEY_BYTES + X25519_PUBLIC_KEY_BYTES;
const XWING_CIPHERTEXT_BYTES: usize = KYBER_CIPHERTEXT_BYTES + X25519_PUBLIC_KEY_BYTES;
const XWING_LABEL: &[u8; 6] = b"\\.//^\\";

/// X-Wing encapsulation key, encoded as ML-KEM-768 public key || X25519 key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct XWingPublicKey {
    mlkem_public_key: Vec<u8>,
    x25519_public_key: [u8; X25519_PUBLIC_KEY_BYTES],
}

impl XWingPublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != XWING_PUBLIC_KEY_BYTES {
            return Err(CryptoError::InvalidKey(format!(
                "X-Wing public key must be {XWING_PUBLIC_KEY_BYTES} bytes, got {}",
                bytes.len()
            )));
        }
        let mlkem_public_key = bytes[..KYBER_PUBLIC_KEY_BYTES].to_vec();
        HybridKyberPublicKey::from_bytes(&mlkem_public_key)?;
        let x25519_public_key = bytes[KYBER_PUBLIC_KEY_BYTES..]
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyFormat)?;
        Ok(Self {
            mlkem_public_key,
            x25519_public_key,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(XWING_PUBLIC_KEY_BYTES);
        bytes.extend_from_slice(&self.mlkem_public_key);
        bytes.extend_from_slice(&self.x25519_public_key);
        bytes
    }

    pub fn as_bytes(&self) -> Vec<u8> {
        self.to_bytes()
    }
}

/// X-Wing decapsulation key, represented by its 32-byte seed.
///
/// Expanded ML-KEM secret keys are kept inside AWS-LC's zeroizing key type.
pub struct XWingKeyPair {
    secret_seed: [u8; XWING_SECRET_KEY_BYTES],
    x25519_secret_key: StaticSecret,
    x25519_public_key: [u8; X25519_PUBLIC_KEY_BYTES],
    mlkem_key_pair: HybridKyberKeyPair,
}

impl XWingKeyPair {
    pub fn generate() -> Result<Self> {
        let mut secret_seed = [0u8; XWING_SECRET_KEY_BYTES];
        OsRng.fill_bytes(&mut secret_seed);
        Self::from_secret_key_bytes(&secret_seed)
    }

    #[allow(deprecated)]
    pub fn from_secret_key_bytes(secret_seed: &[u8]) -> Result<Self> {
        if secret_seed.len() != XWING_SECRET_KEY_BYTES {
            return Err(CryptoError::InvalidKey(format!(
                "X-Wing secret key must be {XWING_SECRET_KEY_BYTES} bytes, got {}",
                secret_seed.len()
            )));
        }
        let secret_seed: [u8; XWING_SECRET_KEY_BYTES] = secret_seed
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyFormat)?;

        let mut expanded = [0u8; 96];
        let mut shake = Shake256::default();
        shake.update(&secret_seed);
        shake.finalize_xof().read(&mut expanded);

        let mlkem_seed =
            Seed::try_from(&expanded[..64]).map_err(|_| CryptoError::InvalidKeyFormat)?;
        let mlkem_decapsulation_key = DecapsulationKey::<MlKem768>::from_seed(mlkem_seed);
        let mlkem_public_bytes = mlkem_decapsulation_key.encapsulation_key().to_bytes();
        let mlkem_public_key = mlkem_public_bytes.as_slice().to_vec();
        let mut mlkem_secret_key = mlkem_decapsulation_key
            .to_expanded_bytes()
            .as_slice()
            .to_vec();

        let mlkem_key_pair_result =
            HybridKyberKeyPair::from_bytes(&mlkem_public_key, &mlkem_secret_key);
        mlkem_secret_key.zeroize();
        let mlkem_key_pair = mlkem_key_pair_result?;

        let mut x25519_secret_bytes: [u8; X25519_PUBLIC_KEY_BYTES] = expanded[64..96]
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyFormat)?;
        expanded.zeroize();
        let x25519_secret_key = StaticSecret::from(x25519_secret_bytes);
        x25519_secret_bytes.zeroize();
        let x25519_public_key = PublicKey::from(&x25519_secret_key).to_bytes();

        Ok(Self {
            secret_seed,
            x25519_secret_key,
            x25519_public_key,
            mlkem_key_pair,
        })
    }

    /// Return the 32-byte X-Wing decapsulation key seed for encrypted storage.
    pub fn secret_key_bytes(&self) -> [u8; XWING_SECRET_KEY_BYTES] {
        self.secret_seed
    }

    pub fn public_key(&self) -> Result<XWingPublicKey> {
        Ok(XWingPublicKey {
            mlkem_public_key: self.mlkem_key_pair.public_key_bytes(),
            x25519_public_key: self.x25519_public_key,
        })
    }

    /// Encapsulate using the X-Wing ciphertext layout:
    /// ML-KEM-768 ciphertext || ephemeral X25519 public key.
    pub fn encapsulate(recipient: &XWingPublicKey) -> Result<([u8; 32], Vec<u8>)> {
        let mlkem_public_key = HybridKyberPublicKey::from_bytes(&recipient.mlkem_public_key)?;
        let (mut mlkem_shared_secret, mlkem_ciphertext) = mlkem_public_key.encapsulate()?;

        let mut ephemeral_seed = [0u8; X25519_PUBLIC_KEY_BYTES];
        let mut rng = OsRng;
        rng.fill_bytes(&mut ephemeral_seed);
        let ephemeral_secret = StaticSecret::from(ephemeral_seed);
        ephemeral_seed.zeroize();
        let ephemeral_public_key = PublicKey::from(&ephemeral_secret);
        let recipient_public_key = PublicKey::from(recipient.x25519_public_key);
        let x25519_shared_secret = ephemeral_secret.diffie_hellman(&recipient_public_key);
        if x25519_shared_secret
            .as_bytes()
            .iter()
            .all(|byte| *byte == 0)
        {
            mlkem_shared_secret.zeroize();
            return Err(CryptoError::X25519Error(
                "Non-contributory all-zero shared secret".to_string(),
            ));
        }

        let mut ciphertext = Vec::with_capacity(XWING_CIPHERTEXT_BYTES);
        ciphertext.extend_from_slice(&mlkem_ciphertext);
        ciphertext.extend_from_slice(ephemeral_public_key.as_bytes());
        let shared_secret = combine(
            &mlkem_shared_secret,
            x25519_shared_secret.as_bytes(),
            ephemeral_public_key.as_bytes(),
            &recipient.x25519_public_key,
        );
        mlkem_shared_secret.zeroize();
        Ok((shared_secret, ciphertext))
    }

    pub fn decapsulate(&self, ciphertext: &[u8]) -> Result<[u8; 32]> {
        if ciphertext.len() != XWING_CIPHERTEXT_BYTES {
            return Err(CryptoError::DecryptionFailed(format!(
                "X-Wing ciphertext must be {XWING_CIPHERTEXT_BYTES} bytes, got {}",
                ciphertext.len()
            )));
        }

        let mut mlkem_shared_secret = self
            .mlkem_key_pair
            .decapsulate(&ciphertext[..KYBER_CIPHERTEXT_BYTES])?;
        let ephemeral_public_bytes: [u8; X25519_PUBLIC_KEY_BYTES] = ciphertext
            [KYBER_CIPHERTEXT_BYTES..]
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyFormat)?;
        let ephemeral_public_key = PublicKey::from(ephemeral_public_bytes);
        let x25519_shared_secret = self.x25519_secret_key.diffie_hellman(&ephemeral_public_key);
        if x25519_shared_secret
            .as_bytes()
            .iter()
            .all(|byte| *byte == 0)
        {
            mlkem_shared_secret.zeroize();
            return Err(CryptoError::X25519Error(
                "Non-contributory all-zero shared secret".to_string(),
            ));
        }

        let shared_secret = combine(
            &mlkem_shared_secret,
            x25519_shared_secret.as_bytes(),
            &ephemeral_public_bytes,
            &self.x25519_public_key,
        );
        mlkem_shared_secret.zeroize();
        Ok(shared_secret)
    }
}

impl Drop for XWingKeyPair {
    fn drop(&mut self) {
        self.secret_seed.zeroize();
    }
}

fn combine(
    mlkem_shared_secret: &[u8],
    x25519_shared_secret: &[u8; X25519_PUBLIC_KEY_BYTES],
    x25519_ciphertext: &[u8; X25519_PUBLIC_KEY_BYTES],
    x25519_public_key: &[u8; X25519_PUBLIC_KEY_BYTES],
) -> [u8; 32] {
    let mut transcript = Vec::with_capacity(
        mlkem_shared_secret.len() + 3 * X25519_PUBLIC_KEY_BYTES + XWING_LABEL.len(),
    );
    transcript.extend_from_slice(mlkem_shared_secret);
    transcript.extend_from_slice(x25519_shared_secret);
    transcript.extend_from_slice(x25519_ciphertext);
    transcript.extend_from_slice(x25519_public_key);
    transcript.extend_from_slice(XWING_LABEL);
    let shared_secret: [u8; 32] = Sha3_256::digest(&transcript).into();
    transcript.zeroize();
    shared_secret
}

/// Combine an existing ML-KEM encapsulation and X25519 ephemeral agreement
/// using the X-Wing KEM combiner. This lets X3DH reuse its already transmitted
/// ephemeral X25519 public key and ML-KEM ciphertext without changing its wire
/// format.
pub fn combine_shared_secret(
    mlkem_shared_secret: &[u8],
    x25519_shared_secret: &[u8; X25519_PUBLIC_KEY_BYTES],
    x25519_ciphertext: &[u8; X25519_PUBLIC_KEY_BYTES],
    x25519_public_key: &[u8; X25519_PUBLIC_KEY_BYTES],
) -> Result<[u8; 32]> {
    if mlkem_shared_secret.len() != 32 {
        return Err(CryptoError::InvalidKeyLength);
    }
    if x25519_shared_secret.iter().all(|byte| *byte == 0) {
        return Err(CryptoError::X25519Error(
            "Non-contributory all-zero shared secret".to_string(),
        ));
    }
    Ok(combine(
        mlkem_shared_secret,
        x25519_shared_secret,
        x25519_ciphertext,
        x25519_public_key,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_kem::{EncapsulationKey, MlKem768, B32};
    use sha2::{Digest, Sha256};

    const VECTOR_SECRET_SEED: &str =
        "7f9c2ba4e88f827d616045507605853ed73b8093f6efbc88eb1a6eacfa66ef26";
    const VECTOR_ENCAPSULATION_SEED: &str = concat!(
        "3cb1eea988004b93103cfb0aeefd2a686e01fa4a58e8a3639ca8a1e3f9ae57e2",
        "35b8cc873c23dc62b8d260169afa2f75ab916a58d974918835d25e6a435085b2"
    );

    fn decode(hex_string: &str) -> Vec<u8> {
        hex::decode(hex_string).expect("test vector hex is valid")
    }

    #[test]
    fn published_xwing_vector_matches_keygen_encapsulation_and_decapsulation() {
        // X-Wing reference vectors from the authors' reference implementation:
        // draft-connolly-cfrg-xwing-kem, spec/test-vectors.txt, vector 1.
        let key_pair = XWingKeyPair::from_secret_key_bytes(&decode(VECTOR_SECRET_SEED)).unwrap();
        let public_key = key_pair.public_key().unwrap();
        assert_eq!(
            hex::encode(Sha256::digest(public_key.to_bytes())),
            "2e816deebcd76c5c80d0cd2d174478871658e8e2ff42bc9d4a6e486372e856bb"
        );

        let public_bytes = public_key.to_bytes();
        let mlkem_public_key = EncapsulationKey::<MlKem768>::new(
            &public_bytes[..KYBER_PUBLIC_KEY_BYTES]
                .try_into()
                .expect("ML-KEM public key is 1184 bytes"),
        )
        .unwrap();
        let encapsulation_seed = decode(VECTOR_ENCAPSULATION_SEED);
        let mlkem_randomness =
            B32::try_from(&encapsulation_seed[..32]).expect("ML-KEM seed is 32 bytes");
        let (mlkem_ciphertext, mlkem_shared_secret) =
            mlkem_public_key.encapsulate_deterministic(&mlkem_randomness);

        let ephemeral_secret_bytes: [u8; 32] = encapsulation_seed[32..]
            .try_into()
            .expect("X25519 seed is 32 bytes");
        let ephemeral_secret = StaticSecret::from(ephemeral_secret_bytes);
        let ephemeral_public_key = PublicKey::from(&ephemeral_secret);
        let x25519_public_key = PublicKey::from(public_key.x25519_public_key);
        let x25519_shared_secret = ephemeral_secret.diffie_hellman(&x25519_public_key);

        let mut ciphertext = Vec::with_capacity(XWING_CIPHERTEXT_BYTES);
        ciphertext.extend_from_slice(mlkem_ciphertext.as_ref());
        ciphertext.extend_from_slice(ephemeral_public_key.as_bytes());
        assert_eq!(
            hex::encode(Sha256::digest(&ciphertext)),
            "17cd532d657e44c897ca6583e548a5424fc70bf54f99515a4d2bcf99e3469f33"
        );

        let shared_secret = combine(
            mlkem_shared_secret.as_ref(),
            x25519_shared_secret.as_bytes(),
            ephemeral_public_key.as_bytes(),
            &public_key.x25519_public_key,
        );
        assert_eq!(
            hex::encode(shared_secret),
            "d2df0522128f09dd8e2c92b1e905c793d8f57a54c3da25861f10bf4ca613e384"
        );
        assert_eq!(key_pair.decapsulate(&ciphertext).unwrap(), shared_secret);
    }

    #[test]
    fn generated_xwing_keys_round_trip_and_malformed_input_fails_closed() {
        let recipient = XWingKeyPair::generate().unwrap();
        let public_key = recipient.public_key().unwrap();
        let (encapsulated, ciphertext) = XWingKeyPair::encapsulate(&public_key).unwrap();
        assert_eq!(ciphertext.len(), XWING_CIPHERTEXT_BYTES);
        assert_eq!(recipient.decapsulate(&ciphertext).unwrap(), encapsulated);
        assert!(recipient.decapsulate(&[]).is_err());
        assert!(XWingPublicKey::from_bytes(&[]).is_err());
        assert!(XWingKeyPair::from_secret_key_bytes(&[0; 31]).is_err());
    }
}
