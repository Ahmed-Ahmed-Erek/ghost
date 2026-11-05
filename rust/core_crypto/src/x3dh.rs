use crate::error::{CryptoError, Result};
use crate::identity::{HybridKyberKeyPair, HybridKyberPublicKey};
use crate::xwing::combine_shared_secret;
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};
use zeroize::Zeroize;

#[allow(deprecated)]
pub use crate::x3dh_prekey::{
    generate_hybrid_prekey_bundle_with_secrets, generate_prekey_bundle_with_secrets,
    prekey_bundle_signing_data, sign_hybrid_prekey_bundle, validate_prekey_secrets,
    verify_legacy_prekey_bundle, verify_legacy_signed_prekey_bundle, verify_prekey_bundle,
    verify_signed_prekey_bundle, PreKeyBundle, PreKeySecrets,
};

fn is_all_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| *byte == 0)
}

pub(crate) fn validate_x25519_public_key(label: &str, public_key: &[u8]) -> Result<()> {
    if is_all_zero(public_key) {
        return Err(CryptoError::InvalidKey(format!(
            "{label} is the all-zero X25519 public key"
        )));
    }
    Ok(())
}

fn validate_contributory_dh(label: &str, shared_secret: &[u8; 32]) -> Result<()> {
    if is_all_zero(shared_secret) {
        return Err(CryptoError::X25519Error(format!(
            "Non-contributory all-zero {label} shared secret"
        )));
    }
    Ok(())
}

pub struct X3DHSessionKeys {
    pub root_key: [u8; 32],
    pub kdf_state: [u8; 32],
}

struct HybridX3dhInputs<'a> {
    dh1: &'a [u8; 32],
    dh2: &'a [u8; 32],
    dh3: &'a [u8; 32],
    dh4: Option<&'a [u8; 32]>,
    xwing_shared_secret: &'a [u8],
    kyber_ciphertext: &'a [u8],
}

/// HKDF info label. MUST stay in sync between initiator and responder.
const X3DH_INFO: &[u8] = b"GHOST-HYBRID-X3DH-2026";

/// Append a domain-separated, length-prefixed segment to a transcript buffer.
///
/// Prefixing every segment with its fixed domain tag and length removes the
/// concatenation ambiguity of raw `DH1||DH2||...` transcripts and guarantees
/// that both parties interleave identical bytes in identical order.
pub(crate) fn push_segment(transcript: &mut Vec<u8>, domain: &[u8], data: &[u8]) {
    transcript.extend_from_slice(&(domain.len() as u32).to_be_bytes());
    transcript.extend_from_slice(domain);
    transcript.extend_from_slice(&(data.len() as u32).to_be_bytes());
    transcript.extend_from_slice(data);
}

/// Single source of truth for the hybrid X3DH key derivation.
///
/// Both the initiator and the responder feed their DH outputs, the Kyber
/// shared secret AND the Kyber ciphertext into this function, so any
/// asymmetry in parameters or ordering would immediately yield mismatched
/// root keys instead of silently "working".
///
/// Transcript layout (all integers big-endian):
///   seg("GHOST-X3DH-DH1", dh1) || seg("GHOST-X3DH-DH2", dh2)
///   || seg("GHOST-X3DH-DH3", dh3) || seg("GHOST-X3DH-DH4", dh4)?
///   || seg("GHOST-X3DH-XWING-SS", xwing_shared_secret)
///   || seg("GHOST-X3DH-KYBER-CT", kyber_ciphertext)
///
/// The Kyber ciphertext is committed into the transcript so the responder is
/// cryptographically bound to exactly the KEM output the initiator produced.
fn derive_hybrid_x3dh_keys(input: HybridX3dhInputs<'_>) -> Result<X3DHSessionKeys> {
    let mut ikm = Vec::with_capacity(
        64 * 4 + input.xwing_shared_secret.len() + input.kyber_ciphertext.len() + 128,
    );
    push_segment(&mut ikm, b"GHOST-X3DH-DH1", input.dh1);
    push_segment(&mut ikm, b"GHOST-X3DH-DH2", input.dh2);
    push_segment(&mut ikm, b"GHOST-X3DH-DH3", input.dh3);
    if let Some(dh4) = input.dh4 {
        push_segment(&mut ikm, b"GHOST-X3DH-DH4", dh4);
    }
    push_segment(&mut ikm, b"GHOST-X3DH-XWING-SS", input.xwing_shared_secret);
    push_segment(&mut ikm, b"GHOST-X3DH-KYBER-CT", input.kyber_ciphertext);

    let hk = Hkdf::<Sha256>::new(None, &ikm);
    ikm.zeroize();

    let mut okm = [0u8; 64];
    hk.expand(X3DH_INFO, &mut okm)
        .map_err(|_| CryptoError::HkdfFailed)?;

    let mut root_key = [0u8; 32];
    let mut kdf_state = [0u8; 32];
    root_key.copy_from_slice(&okm[0..32]);
    kdf_state.copy_from_slice(&okm[32..64]);
    okm.zeroize();

    Ok(X3DHSessionKeys {
        root_key,
        kdf_state,
    })
}

/// Perform X3DH with hybrid PQ Kyber integration (initiator / "Alice" side).
///
/// Returns the derived session keys and the Kyber ciphertext that must be
/// transmitted to the responder together with Alice's identity/ephemeral
/// public keys.
pub fn initiate_hybrid_x3dh(
    alice_identity_secret: &[u8; 32],
    alice_ephemeral_secret: &[u8; 32],
    bob_identity_public: &[u8; 32],
    bob_signed_prekey_public: &[u8; 32],
    bob_onetime_prekey_public: Option<&[u8; 32]>,
    bob_kyber_public: &[u8],
) -> Result<(X3DHSessionKeys, Vec<u8>)> {
    validate_x25519_public_key("Bob identity key", bob_identity_public)?;
    validate_x25519_public_key("Bob signed prekey", bob_signed_prekey_public)?;
    if let Some(one_time_prekey) = bob_onetime_prekey_public {
        validate_x25519_public_key("Bob one-time prekey", one_time_prekey)?;
    }

    // 1. Classic ECDH computations
    let alice_identity = StaticSecret::from(*alice_identity_secret);
    let alice_ephemeral = StaticSecret::from(*alice_ephemeral_secret);

    let bob_identity_pub = X25519PublicKey::from(*bob_identity_public);
    let bob_signed_prekey_pub = X25519PublicKey::from(*bob_signed_prekey_public);

    // Canonical X3DH order: DH(IA, SPKB), DH(EA, IB), DH(EA, SPKB)[, DH(EA, OPKB)]
    let dh1 = alice_identity.diffie_hellman(&bob_signed_prekey_pub);
    let dh2 = alice_ephemeral.diffie_hellman(&bob_identity_pub);
    let dh3 = alice_ephemeral.diffie_hellman(&bob_signed_prekey_pub);
    validate_contributory_dh("DH1", dh1.as_bytes())?;
    validate_contributory_dh("DH2", dh2.as_bytes())?;
    validate_contributory_dh("DH3", dh3.as_bytes())?;

    let mut dh4_bytes: Option<[u8; 32]> = None;
    if let Some(ot_pub_bytes) = bob_onetime_prekey_public {
        let bob_ot_pub = X25519PublicKey::from(*ot_pub_bytes);
        let dh4 = alice_ephemeral.diffie_hellman(&bob_ot_pub);
        validate_contributory_dh("DH4", dh4.as_bytes())?;
        dh4_bytes = Some(*dh4.as_bytes());
    }

    // 2. Hybrid PQ Kyber encapsulation against Bob's public key
    let bob_kyber_pub = HybridKyberPublicKey::from_bytes(bob_kyber_public)?;
    let (mut kyber_shared_secret, ciphertext) = bob_kyber_pub.encapsulate()?;
    let alice_ephemeral_public = X25519PublicKey::from(&alice_ephemeral);
    let mut xwing_shared_secret = combine_shared_secret(
        &kyber_shared_secret,
        dh2.as_bytes(),
        alice_ephemeral_public.as_bytes(),
        bob_identity_pub.as_bytes(),
    )?;
    kyber_shared_secret.zeroize();

    // 3. Derive through the shared transcript builder
    let keys = derive_hybrid_x3dh_keys(HybridX3dhInputs {
        dh1: dh1.as_bytes(),
        dh2: dh2.as_bytes(),
        dh3: dh3.as_bytes(),
        dh4: dh4_bytes.as_ref(),
        xwing_shared_secret: &xwing_shared_secret,
        kyber_ciphertext: &ciphertext,
    });
    xwing_shared_secret.zeroize();
    let keys = keys?;

    Ok((keys, ciphertext))
}

/// Complete the hybrid X3DH handshake (responder / "Bob" side).
///
/// Computes the mirror-image DH operations and feeds them through the SAME
/// transcript builder as [`initiate_hybrid_x3dh`]; the presence of the
/// one-time prekey input must match what the initiator used, otherwise the
/// derived root keys will not match.
pub fn respond_hybrid_x3dh(
    bob_identity_secret: &[u8; 32],
    bob_signed_prekey_secret: &[u8; 32],
    bob_onetime_prekey_secret: Option<&[u8; 32]>,
    alice_identity_public: &[u8; 32],
    alice_ephemeral_public: &[u8; 32],
    kyber_keypair: &HybridKyberKeyPair,
    kyber_ciphertext: &[u8],
) -> Result<X3DHSessionKeys> {
    validate_x25519_public_key("Alice identity key", alice_identity_public)?;
    validate_x25519_public_key("Alice ephemeral key", alice_ephemeral_public)?;

    let bob_identity = StaticSecret::from(*bob_identity_secret);
    let bob_signed_prekey = StaticSecret::from(*bob_signed_prekey_secret);

    let alice_identity_pub = X25519PublicKey::from(*alice_identity_public);
    let alice_ephemeral_pub = X25519PublicKey::from(*alice_ephemeral_public);

    // Mirror of the initiator: DH(SPKB, IA), DH(IB, EA), DH(SPKB, EA)[, DH(OPKB, EA)]
    let dh1 = bob_signed_prekey.diffie_hellman(&alice_identity_pub);
    let dh2 = bob_identity.diffie_hellman(&alice_ephemeral_pub);
    let dh3 = bob_signed_prekey.diffie_hellman(&alice_ephemeral_pub);
    validate_contributory_dh("DH1", dh1.as_bytes())?;
    validate_contributory_dh("DH2", dh2.as_bytes())?;
    validate_contributory_dh("DH3", dh3.as_bytes())?;

    let mut dh4_bytes: Option<[u8; 32]> = None;
    if let Some(ot_sec_bytes) = bob_onetime_prekey_secret {
        let bob_ot = StaticSecret::from(*ot_sec_bytes);
        let dh4 = bob_ot.diffie_hellman(&alice_ephemeral_pub);
        validate_contributory_dh("DH4", dh4.as_bytes())?;
        dh4_bytes = Some(*dh4.as_bytes());
    }

    // Recover the same X-Wing combined secret from the existing X3DH
    // ephemeral key and ML-KEM ciphertext. Both components are already carried
    // by SessionInit, so no new X3DH wire fields are required.
    let mut kyber_shared_secret = kyber_keypair.decapsulate(kyber_ciphertext)?;
    let bob_identity_public = X25519PublicKey::from(&bob_identity);
    let mut xwing_shared_secret = combine_shared_secret(
        &kyber_shared_secret,
        dh2.as_bytes(),
        alice_ephemeral_pub.as_bytes(),
        bob_identity_public.as_bytes(),
    )?;
    kyber_shared_secret.zeroize();

    let keys = derive_hybrid_x3dh_keys(HybridX3dhInputs {
        dh1: dh1.as_bytes(),
        dh2: dh2.as_bytes(),
        dh3: dh3.as_bytes(),
        dh4: dh4_bytes.as_ref(),
        xwing_shared_secret: &xwing_shared_secret,
        kyber_ciphertext,
    });
    xwing_shared_secret.zeroize();
    keys
}
