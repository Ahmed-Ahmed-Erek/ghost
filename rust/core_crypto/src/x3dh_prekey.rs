use crate::error::{CryptoError, Result};
use crate::identity::{HybridKyberPublicKey, MlDsaIdentityKeypair};
use crate::x3dh::{push_segment, validate_x25519_public_key};
use ed25519_dalek::{Signature, Signer, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use rand::RngCore;
use std::convert::TryInto;
use uuid::Uuid;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

const HYBRID_PREKEY_SIGNATURE_MAGIC: &[u8; 8] = b"GHPKSIG2";
const HYBRID_PREKEY_SIGNATURE_BYTES: usize = HYBRID_PREKEY_SIGNATURE_MAGIC.len()
    + crate::identity::ML_DSA_65_PUBLIC_KEY_BYTES
    + 64
    + crate::identity::ML_DSA_65_SIGNATURE_BYTES;

/// Reduced core-domain handshake input, separate from the complete FFI DTO
/// `api::PrekeyBundle` so transport-only bundle metadata stays outside crypto.
#[derive(Debug, Clone)]
pub struct PreKeyBundle {
    pub identity_pk: Vec<u8>,
    pub identity_x25519_pk: Vec<u8>,
    pub signed_prekey: Vec<u8>,
    pub signed_prekey_id: String,
    /// Versioned signature envelope. Current format carries ML-DSA-65 public
    /// key plus Ed25519 and ML-DSA-65 signatures.
    pub prekey_signature: Vec<u8>,
    pub one_time_prekey: Option<Vec<u8>>,
    pub one_time_prekey_id: Option<String>,
    pub kyber_pk: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct PreKeySecrets {
    pub signed_prekey_secret: Vec<u8>,
    pub one_time_prekey_secret: Option<Vec<u8>>,
}

pub fn prekey_bundle_signing_data(
    identity_x25519_pk: &[u8],
    signed_prekey_id: &str,
    signed_prekey: &[u8],
    one_time_prekeys: &[(&str, &[u8])],
    kyber_public_key: &[u8],
) -> Result<Vec<u8>> {
    if identity_x25519_pk.len() != 32 || signed_prekey.len() != 32 {
        return Err(CryptoError::InvalidKeyLength);
    }
    if !valid_prekey_id(signed_prekey_id) || one_time_prekeys.len() > 100 {
        return Err(CryptoError::InvalidKeyFormat);
    }
    validate_x25519_public_key("identity X25519 key", identity_x25519_pk)?;
    validate_x25519_public_key("signed prekey", signed_prekey)?;
    let mut seen_ids = std::collections::HashSet::with_capacity(one_time_prekeys.len());
    for (prekey_id, public_key) in one_time_prekeys {
        if !valid_prekey_id(prekey_id) || public_key.len() != 32 || !seen_ids.insert(*prekey_id) {
            return Err(CryptoError::InvalidKeyFormat);
        }
        validate_x25519_public_key("one-time prekey", public_key)?;
    }
    HybridKyberPublicKey::from_bytes(kyber_public_key)?;

    let mut data = b"ghost:prekey-bundle:v3".to_vec();
    push_segment(&mut data, b"GHOST-PREKEY-X25519-ID", identity_x25519_pk);
    push_segment(
        &mut data,
        b"GHOST-PREKEY-SPK-ID",
        signed_prekey_id.as_bytes(),
    );
    push_segment(&mut data, b"GHOST-PREKEY-SIGNED-SPK", signed_prekey);
    push_segment(
        &mut data,
        b"GHOST-PREKEY-OTP-COUNT",
        &(one_time_prekeys.len() as u32).to_be_bytes(),
    );
    for (prekey_id, public_key) in one_time_prekeys {
        push_segment(&mut data, b"GHOST-PREKEY-OTP-ID", prekey_id.as_bytes());
        push_segment(&mut data, b"GHOST-PREKEY-OTP-PUBLIC", public_key);
    }
    push_segment(&mut data, b"GHOST-PREKEY-MLKEM-768", kyber_public_key);
    Ok(data)
}

fn valid_prekey_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}

pub fn verify_signed_prekey_bundle(
    identity_pk: &[u8],
    identity_x25519_pk: &[u8],
    signed_prekey_id: &str,
    signed_prekey: &[u8],
    one_time_prekeys: &[(&str, &[u8])],
    kyber_public_key: &[u8],
    signature: &[u8],
) -> Result<()> {
    let (pq_public_key, ed_signature, pq_signature) = decode_hybrid_prekey_signature(signature)?;
    let verifying = VerifyingKey::from_bytes(
        &identity_pk
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyLength)?,
    )
    .map_err(|_| CryptoError::InvalidKeyFormat)?;
    let ed_signature: [u8; 64] = ed_signature
        .try_into()
        .map_err(|_| CryptoError::InvalidSignatureLength)?;
    let signing_data = prekey_bundle_signing_data(
        identity_x25519_pk,
        signed_prekey_id,
        signed_prekey,
        one_time_prekeys,
        kyber_public_key,
    )?;
    let hybrid_signing_data = hybrid_prekey_signing_data(&signing_data, pq_public_key);
    verifying
        .verify(&hybrid_signing_data, &Signature::from_bytes(&ed_signature))
        .map_err(|_| CryptoError::InvalidSignature)?;
    MlDsaIdentityKeypair::verify(pq_public_key, &hybrid_signing_data, pq_signature)
}

#[deprecated(
    note = "Generates an Ed25519-only legacy bundle; use generate_hybrid_prekey_bundle_with_secrets"
)]
pub fn generate_prekey_bundle_with_secrets(
    ed_private: &[u8; 32],
    ed_public: &[u8; 32],
    _x_private: &[u8; 32],
    x_public: &[u8; 32],
    kyber_public: &[u8],
) -> Result<(PreKeyBundle, PreKeySecrets)> {
    generate_prekey_bundle_internal(ed_private, ed_public, x_public, kyber_public, None)
}

pub fn generate_hybrid_prekey_bundle_with_secrets(
    ed_private: &[u8; 32],
    ed_public: &[u8; 32],
    x_public: &[u8],
    kyber_public: &[u8],
    ml_dsa_seed: &[u8; 32],
) -> Result<(PreKeyBundle, PreKeySecrets)> {
    generate_prekey_bundle_internal(
        ed_private,
        ed_public,
        x_public,
        kyber_public,
        Some(ml_dsa_seed),
    )
}

pub fn sign_hybrid_prekey_bundle(
    ed_private: &[u8; 32],
    ml_dsa_seed: &[u8; 32],
    identity_x25519_pk: &[u8],
    signed_prekey_id: &str,
    signed_prekey: &[u8],
    one_time_prekeys: &[(&str, &[u8])],
    kyber_public_key: &[u8],
) -> Result<Vec<u8>> {
    let signing_data = prekey_bundle_signing_data(
        identity_x25519_pk,
        signed_prekey_id,
        signed_prekey,
        one_time_prekeys,
        kyber_public_key,
    )?;
    let ed_key = ed25519_dalek::SigningKey::from_bytes(ed_private);
    let pq_key = MlDsaIdentityKeypair::from_seed(ml_dsa_seed)?;
    let pq_public_key = pq_key.public_key_bytes();
    let hybrid_signing_data = hybrid_prekey_signing_data(&signing_data, &pq_public_key);
    let ed_signature = ed_key.sign(&hybrid_signing_data).to_bytes();
    let pq_signature = pq_key.sign(&hybrid_signing_data);
    encode_hybrid_prekey_signature(&pq_public_key, &ed_signature, &pq_signature)
}

fn generate_prekey_bundle_internal(
    ed_private: &[u8; 32],
    ed_public: &[u8; 32],
    x_public: &[u8],
    kyber_public: &[u8],
    ml_dsa_seed: Option<&[u8; 32]>,
) -> Result<(PreKeyBundle, PreKeySecrets)> {
    let mut rng = OsRng;
    let mut sk = [0u8; 32];
    rng.fill_bytes(&mut sk);
    let signed_pre = StaticSecret::from(sk);
    let signed_pub = X25519PublicKey::from(&signed_pre);
    let signing_key = ed25519_dalek::SigningKey::from_bytes(ed_private);
    let signed_prekey_id = Uuid::new_v4().to_string();
    let mut opk = [0u8; 32];
    rng.fill_bytes(&mut opk);
    let opk_sec = StaticSecret::from(opk);
    let opk_pub = X25519PublicKey::from(&opk_sec);
    let one_time_prekey_id = Uuid::new_v4().to_string();
    let one_time_prekeys = [(one_time_prekey_id.as_str(), opk_pub.as_bytes().as_slice())];
    let signature = if let Some(seed) = ml_dsa_seed {
        sign_hybrid_prekey_bundle(
            ed_private,
            seed,
            x_public,
            &signed_prekey_id,
            signed_pub.as_bytes(),
            &one_time_prekeys,
            kyber_public,
        )?
    } else {
        let signing_data = prekey_bundle_signing_data(
            x_public,
            &signed_prekey_id,
            signed_pub.as_bytes(),
            &one_time_prekeys,
            kyber_public,
        )?;
        signing_key.sign(&signing_data).to_bytes().to_vec()
    };
    let bundle = PreKeyBundle {
        identity_pk: ed_public.to_vec(),
        identity_x25519_pk: x_public.to_vec(),
        signed_prekey: signed_pub.as_bytes().to_vec(),
        signed_prekey_id,
        prekey_signature: signature,
        one_time_prekey: Some(opk_pub.as_bytes().to_vec()),
        one_time_prekey_id: Some(one_time_prekey_id),
        kyber_pk: Some(kyber_public.to_vec()),
    };
    let secrets = PreKeySecrets {
        signed_prekey_secret: sk.to_vec(),
        one_time_prekey_secret: Some(opk.to_vec()),
    };
    Ok((bundle, secrets))
}

pub fn verify_prekey_bundle(bundle: &PreKeyBundle) -> Result<()> {
    let kyber_public_key = bundle
        .kyber_pk
        .as_deref()
        .ok_or(CryptoError::InvalidKeyLength)?;
    let one_time_prekeys = match (&bundle.one_time_prekey_id, &bundle.one_time_prekey) {
        (Some(prekey_id), Some(public_key)) => {
            vec![(prekey_id.as_str(), public_key.as_slice())]
        }
        (None, None) => Vec::new(),
        _ => return Err(CryptoError::InvalidKeyFormat),
    };
    verify_signed_prekey_bundle(
        &bundle.identity_pk,
        &bundle.identity_x25519_pk,
        &bundle.signed_prekey_id,
        &bundle.signed_prekey,
        &one_time_prekeys,
        kyber_public_key,
        &bundle.prekey_signature,
    )
}

/// Verify an explicitly legacy Ed25519-only prekey bundle.
///
/// New protocol paths must use [`verify_prekey_bundle`], which requires both
/// the classical and ML-DSA-65 signatures.
pub fn verify_legacy_prekey_bundle(bundle: &PreKeyBundle) -> Result<()> {
    let kyber_public_key = bundle
        .kyber_pk
        .as_deref()
        .ok_or(CryptoError::InvalidKeyLength)?;
    let one_time_prekeys = match (&bundle.one_time_prekey_id, &bundle.one_time_prekey) {
        (Some(prekey_id), Some(public_key)) => {
            vec![(prekey_id.as_str(), public_key.as_slice())]
        }
        (None, None) => Vec::new(),
        _ => return Err(CryptoError::InvalidKeyFormat),
    };
    verify_legacy_signed_prekey_bundle(
        &bundle.identity_pk,
        &bundle.identity_x25519_pk,
        &bundle.signed_prekey_id,
        &bundle.signed_prekey,
        &one_time_prekeys,
        kyber_public_key,
        &bundle.prekey_signature,
    )
}

pub fn verify_legacy_signed_prekey_bundle(
    identity_pk: &[u8],
    identity_x25519_pk: &[u8],
    signed_prekey_id: &str,
    signed_prekey: &[u8],
    one_time_prekeys: &[(&str, &[u8])],
    kyber_public_key: &[u8],
    signature: &[u8],
) -> Result<()> {
    if signature.len() != 64 {
        return Err(CryptoError::InvalidSignatureLength);
    }
    let verifying = VerifyingKey::from_bytes(
        &identity_pk
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyLength)?,
    )
    .map_err(|_| CryptoError::InvalidKeyFormat)?;
    let signature: [u8; 64] = signature
        .try_into()
        .map_err(|_| CryptoError::InvalidSignatureLength)?;
    let signing_data = prekey_bundle_signing_data(
        identity_x25519_pk,
        signed_prekey_id,
        signed_prekey,
        one_time_prekeys,
        kyber_public_key,
    )?;
    verifying
        .verify(&signing_data, &Signature::from_bytes(&signature))
        .map_err(|_| CryptoError::InvalidSignature)
}

fn hybrid_prekey_signing_data(signing_data: &[u8], pq_public_key: &[u8]) -> Vec<u8> {
    let mut hybrid_data = b"ghost:prekey-signature:v2".to_vec();
    push_segment(
        &mut hybrid_data,
        b"GHOST-PREKEY-V1-TRANSCRIPT",
        signing_data,
    );
    push_segment(&mut hybrid_data, b"GHOST-PREKEY-ML-DSA-65", pq_public_key);
    hybrid_data
}

fn encode_hybrid_prekey_signature(
    pq_public_key: &[u8],
    ed_signature: &[u8; 64],
    pq_signature: &[u8],
) -> Result<Vec<u8>> {
    if pq_public_key.len() != crate::identity::ML_DSA_65_PUBLIC_KEY_BYTES
        || pq_signature.len() != crate::identity::ML_DSA_65_SIGNATURE_BYTES
    {
        return Err(CryptoError::InvalidSignatureLength);
    }
    let mut envelope = Vec::with_capacity(HYBRID_PREKEY_SIGNATURE_BYTES);
    envelope.extend_from_slice(HYBRID_PREKEY_SIGNATURE_MAGIC);
    envelope.extend_from_slice(pq_public_key);
    envelope.extend_from_slice(ed_signature);
    envelope.extend_from_slice(pq_signature);
    Ok(envelope)
}

fn decode_hybrid_prekey_signature(signature: &[u8]) -> Result<(&[u8], &[u8], &[u8])> {
    if signature.len() != HYBRID_PREKEY_SIGNATURE_BYTES
        || !signature.starts_with(HYBRID_PREKEY_SIGNATURE_MAGIC)
    {
        return Err(CryptoError::InvalidSignatureLength);
    }
    let pq_public_start = HYBRID_PREKEY_SIGNATURE_MAGIC.len();
    let ed_signature_start = pq_public_start + crate::identity::ML_DSA_65_PUBLIC_KEY_BYTES;
    let pq_signature_start = ed_signature_start + 64;
    Ok((
        &signature[pq_public_start..ed_signature_start],
        &signature[ed_signature_start..pq_signature_start],
        &signature[pq_signature_start..],
    ))
}

pub fn validate_prekey_secrets(bundle: &PreKeyBundle, secrets: &PreKeySecrets) -> Result<()> {
    let spk_pub: [u8; 32] = bundle
        .signed_prekey
        .clone()
        .try_into()
        .map_err(|_| CryptoError::InvalidKeyLength)?;
    let spk_sec: [u8; 32] = secrets
        .signed_prekey_secret
        .as_slice()
        .try_into()
        .map_err(|_| CryptoError::InvalidKeyLength)?;
    let spk_secret = StaticSecret::from(spk_sec);
    let expected_pub = X25519PublicKey::from(&spk_secret);
    if expected_pub.as_bytes() != &spk_pub {
        return Err(CryptoError::InvalidKeyFormat);
    }
    if let (Some(opk_pub), Some(opk_sec)) =
        (&bundle.one_time_prekey, &secrets.one_time_prekey_secret)
    {
        let opk_pub_arr: [u8; 32] = opk_pub
            .clone()
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyLength)?;
        let opk_sec_arr: [u8; 32] = opk_sec
            .clone()
            .try_into()
            .map_err(|_| CryptoError::InvalidKeyLength)?;
        let opk = StaticSecret::from(opk_sec_arr);
        let expected = X25519PublicKey::from(&opk);
        if expected.as_bytes() != &opk_pub_arr {
            return Err(CryptoError::InvalidKeyFormat);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::HybridKyberKeyPair;

    #[test]
    fn hybrid_prekey_signature_requires_both_signatures() {
        let ed_key = ed25519_dalek::SigningKey::generate(&mut rand::thread_rng());
        let kyber = HybridKyberKeyPair::generate().unwrap();
        let pq_seed = [0x42; 32];
        let (bundle, _) = generate_hybrid_prekey_bundle_with_secrets(
            &ed_key.to_bytes(),
            &ed_key.verifying_key().to_bytes(),
            &[0x24; 32],
            &kyber.public_key_bytes(),
            &pq_seed,
        )
        .unwrap();

        assert_eq!(bundle.prekey_signature.len(), HYBRID_PREKEY_SIGNATURE_BYTES);
        verify_prekey_bundle(&bundle).unwrap();

        let mut tampered = bundle.clone();
        *tampered.prekey_signature.last_mut().unwrap() ^= 1;
        assert!(verify_prekey_bundle(&tampered).is_err());

        let mut downgraded = bundle;
        downgraded.prekey_signature.truncate(64);
        assert!(verify_prekey_bundle(&downgraded).is_err());
    }

    #[test]
    #[allow(deprecated)]
    fn legacy_prekey_signatures_are_opt_in_only() {
        let ed_key = ed25519_dalek::SigningKey::generate(&mut rand::thread_rng());
        let kyber = HybridKyberKeyPair::generate().unwrap();
        let (bundle, _) = generate_prekey_bundle_with_secrets(
            &ed_key.to_bytes(),
            &ed_key.verifying_key().to_bytes(),
            &[0x24; 32],
            &[0x35; 32],
            &kyber.public_key_bytes(),
        )
        .unwrap();

        assert!(verify_prekey_bundle(&bundle).is_err());
        verify_legacy_prekey_bundle(&bundle).unwrap();
    }
}
