use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use openmls::{
    group::MlsGroupCreateConfig,
    prelude::{BasicCredential, Ciphersuite, Credential, CredentialWithKey, OpenMlsCrypto},
};
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::{storage::StorageProvider, types::SignatureScheme, OpenMlsProvider};
use zeroize::Zeroize;

use super::{operation_error, MlsError};

/// OpenMLS draft suite using ML-KEM-768 and ML-DSA-65 for native MLS signatures.
///
/// The suite's code point is provisional in the enabled IETF MLS PQ draft.
pub const MLS_CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65;

const IDENTITY_CREDENTIAL_MAGIC: &[u8; 8] = b"GHMLSID1";
const IDENTITY_CREDENTIAL_VERSION: u8 = 1;
const IDENTITY_CREDENTIAL_DOMAIN: &[u8] = b"ghost:mls-hybrid-identity-credential:v1";
const ED25519_PUBLIC_KEY_BYTES: usize = 32;
const ED25519_SIGNATURE_BYTES: usize = 64;

/// Hybrid binding carried by each MLS BasicCredential.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MlsIdentityCredentialV1 {
    pub generation: u64,
    pub ed25519_identity: Vec<u8>,
    pub ml_dsa_public_key: Vec<u8>,
}

impl MlsIdentityCredentialV1 {
    fn signed_data(generation: u64, ed_identity: &[u8], ml_dsa_public: &[u8]) -> Vec<u8> {
        let mut data = Vec::with_capacity(
            IDENTITY_CREDENTIAL_DOMAIN.len() + 8 + ed_identity.len() + ml_dsa_public.len(),
        );
        data.extend_from_slice(IDENTITY_CREDENTIAL_DOMAIN);
        data.extend_from_slice(&generation.to_be_bytes());
        data.extend_from_slice(ed_identity);
        data.extend_from_slice(ml_dsa_public);
        data
    }

    fn encode(
        generation: u64,
        ed_identity: &[u8],
        ml_dsa_public: &[u8],
        ed_signature: &[u8],
        ml_dsa_signature: &[u8],
    ) -> Vec<u8> {
        let mut encoded = Vec::with_capacity(
            IDENTITY_CREDENTIAL_MAGIC.len()
                + 1
                + 8
                + ed_identity.len()
                + ml_dsa_public.len()
                + ed_signature.len()
                + ml_dsa_signature.len(),
        );
        encoded.extend_from_slice(IDENTITY_CREDENTIAL_MAGIC);
        encoded.push(IDENTITY_CREDENTIAL_VERSION);
        encoded.extend_from_slice(&generation.to_be_bytes());
        encoded.extend_from_slice(ed_identity);
        encoded.extend_from_slice(ml_dsa_public);
        encoded.extend_from_slice(ed_signature);
        encoded.extend_from_slice(ml_dsa_signature);
        encoded
    }

    fn decode(encoded: &[u8]) -> Result<(Self, &[u8], &[u8]), MlsError> {
        let expected_len = IDENTITY_CREDENTIAL_MAGIC.len()
            + 1
            + 8
            + ED25519_PUBLIC_KEY_BYTES
            + crate::identity::ML_DSA_65_PUBLIC_KEY_BYTES
            + ED25519_SIGNATURE_BYTES
            + crate::identity::ML_DSA_65_SIGNATURE_BYTES;
        if encoded.len() != expected_len || !encoded.starts_with(IDENTITY_CREDENTIAL_MAGIC) {
            return Err(MlsError::InvalidIdentityCredential);
        }

        let mut offset = IDENTITY_CREDENTIAL_MAGIC.len();
        if encoded[offset] != IDENTITY_CREDENTIAL_VERSION {
            return Err(MlsError::InvalidIdentityCredential);
        }
        offset += 1;
        let generation = u64::from_be_bytes(
            encoded[offset..offset + 8]
                .try_into()
                .map_err(|_| MlsError::InvalidIdentityCredential)?,
        );
        offset += 8;
        if generation == 0 {
            return Err(MlsError::InvalidIdentityCredential);
        }
        let ed_identity = encoded[offset..offset + ED25519_PUBLIC_KEY_BYTES].to_vec();
        offset += ED25519_PUBLIC_KEY_BYTES;
        let ml_dsa_public =
            encoded[offset..offset + crate::identity::ML_DSA_65_PUBLIC_KEY_BYTES].to_vec();
        offset += crate::identity::ML_DSA_65_PUBLIC_KEY_BYTES;
        let ed_signature = &encoded[offset..offset + ED25519_SIGNATURE_BYTES];
        offset += ED25519_SIGNATURE_BYTES;
        let ml_dsa_signature = &encoded[offset..];

        Ok((
            Self {
                generation,
                ed25519_identity: ed_identity,
                ml_dsa_public_key: ml_dsa_public,
            },
            ed_signature,
            ml_dsa_signature,
        ))
    }
}

/// Verify the versioned Ed25519 + ML-DSA identity binding used by MLS credentials.
pub fn verify_mls_identity_credential(
    encoded: &[u8],
    expected_ed_identity: Option<&[u8]>,
    expected_ml_dsa_key: Option<&[u8]>,
) -> Result<MlsIdentityCredentialV1, MlsError> {
    let (credential, ed_signature, ml_dsa_signature) = MlsIdentityCredentialV1::decode(encoded)?;
    if expected_ed_identity.is_some_and(|expected| expected != credential.ed25519_identity)
        || expected_ml_dsa_key.is_some_and(|expected| expected != credential.ml_dsa_public_key)
    {
        return Err(MlsError::InvalidIdentityCredential);
    }

    let signed_data = MlsIdentityCredentialV1::signed_data(
        credential.generation,
        &credential.ed25519_identity,
        &credential.ml_dsa_public_key,
    );
    let ed_public: [u8; ED25519_PUBLIC_KEY_BYTES] = credential
        .ed25519_identity
        .as_slice()
        .try_into()
        .map_err(|_| MlsError::InvalidIdentityCredential)?;
    let ed_key =
        VerifyingKey::from_bytes(&ed_public).map_err(|_| MlsError::InvalidIdentityCredential)?;
    let ed_signature: [u8; ED25519_SIGNATURE_BYTES] = ed_signature
        .try_into()
        .map_err(|_| MlsError::InvalidIdentityCredential)?;
    ed_key
        .verify(
            &signed_data,
            &ed25519_dalek::Signature::from_bytes(&ed_signature),
        )
        .map_err(|_| MlsError::InvalidIdentityCredential)?;
    crate::identity::MlDsaIdentityKeypair::verify(
        &credential.ml_dsa_public_key,
        &signed_data,
        ml_dsa_signature,
    )
    .map_err(|_| MlsError::InvalidIdentityCredential)?;
    Ok(credential)
}

/// MLS signing material backed by an ML-DSA-65 key and a hybrid identity binding.
pub struct MlsIdentity {
    pub(crate) credential: CredentialWithKey,
    pub(crate) signer: SignatureKeyPair,
    identity: Vec<u8>,
}

impl MlsIdentity {
    /// Create and persist the MLS signer from the existing hybrid profile identity.
    pub fn from_hybrid_seed(
        identity: &[u8],
        ed25519_seed: &[u8; 32],
        ml_dsa_seed: &[u8; 32],
        generation: u64,
        provider: &impl OpenMlsProvider,
    ) -> Result<Self, MlsError> {
        if generation == 0 {
            return Err(MlsError::InvalidIdentityCredential);
        }
        provider
            .crypto()
            .supports(MLS_CIPHERSUITE)
            .map_err(operation_error)?;

        let ed_signing_key = SigningKey::from_bytes(ed25519_seed);
        if ed_signing_key.verifying_key().to_bytes().as_slice() != identity {
            return Err(MlsError::InvalidIdentityCredential);
        }
        let ml_dsa_key = crate::identity::MlDsaIdentityKeypair::from_seed(ml_dsa_seed)
            .map_err(operation_error)?;
        let ml_dsa_public = ml_dsa_key.public_key_bytes();
        let signed_data =
            MlsIdentityCredentialV1::signed_data(generation, identity, &ml_dsa_public);
        let ed_signature = ed_signing_key.sign(&signed_data);
        let ml_dsa_signature = ml_dsa_key.sign(&signed_data);
        let credential_bytes = MlsIdentityCredentialV1::encode(
            generation,
            identity,
            &ml_dsa_public,
            &ed_signature.to_bytes(),
            &ml_dsa_signature,
        );

        let mut private_seed = ml_dsa_seed.to_vec();
        let signer = SignatureKeyPair::from_raw(
            SignatureScheme::MLDSA65,
            std::mem::take(&mut private_seed),
            ml_dsa_public,
        );
        private_seed.zeroize();
        signer.store(provider.storage()).map_err(operation_error)?;
        let credential = CredentialWithKey {
            credential: BasicCredential::new(credential_bytes).into(),
            signature_key: signer.public().into(),
        };
        Ok(Self {
            credential,
            signer,
            identity: identity.to_vec(),
        })
    }

    /// Legacy Ed25519-only construction is intentionally rejected.
    #[deprecated(note = "use from_hybrid_seed; Ed25519-only MLS identities are not accepted")]
    pub fn new(
        _identity: impl Into<Vec<u8>>,
        _provider: &impl OpenMlsProvider,
    ) -> Result<Self, MlsError> {
        Err(MlsError::LegacyIdentityRejected)
    }

    /// Legacy Ed25519-only construction is intentionally rejected.
    #[deprecated(note = "use from_hybrid_seed; Ed25519-only MLS identities are not accepted")]
    pub fn from_identity_keypair(
        _identity: impl Into<Vec<u8>>,
        _keypair: &crate::identity::IdentityKeypair,
        _provider: &impl OpenMlsProvider,
    ) -> Result<Self, MlsError> {
        Err(MlsError::LegacyIdentityRejected)
    }

    /// Loading an old signer without its hybrid identity proof is rejected.
    #[deprecated(note = "reconstruct MLS identity from the unlocked hybrid profile keys")]
    pub fn load(
        _identity: impl Into<Vec<u8>>,
        _public_key: &[u8],
        _storage: &impl StorageProvider<{ openmls_traits::storage::CURRENT_VERSION }>,
    ) -> Result<Self, MlsError> {
        Err(MlsError::LegacyIdentityRejected)
    }

    /// Create an MLS group configuration with native ML-DSA-65 authentication.
    pub fn create_config() -> MlsGroupCreateConfig {
        MlsGroupCreateConfig::builder()
            .ciphersuite(MLS_CIPHERSUITE)
            .use_ratchet_tree_extension(true)
            .max_past_epochs(1)
            .build()
    }

    pub(crate) fn credential(&self) -> CredentialWithKey {
        self.credential.clone()
    }

    pub(crate) fn signer(&self) -> &SignatureKeyPair {
        &self.signer
    }

    /// Stable Ed25519 identity being cross-bound to the MLS ML-DSA signer.
    pub fn identity(&self) -> &[u8] {
        &self.identity
    }

    /// Return the ML-DSA-65 public key that authenticates native MLS messages.
    pub fn public_key(&self) -> &[u8] {
        self.signer.public()
    }

    /// Return the serialized hybrid identity proof inside this MLS BasicCredential.
    pub fn credential_bytes(&self) -> &[u8] {
        self.credential.credential.serialized_content()
    }
}

pub(crate) fn verify_basic_credential(
    credential: &Credential,
    expected_identity: Option<&[u8]>,
    expected_ml_dsa_key: Option<&[u8]>,
) -> Result<MlsIdentityCredentialV1, MlsError> {
    if credential.credential_type() != openmls::prelude::CredentialType::Basic {
        return Err(MlsError::InvalidIdentityCredential);
    }
    verify_mls_identity_credential(
        credential.serialized_content(),
        expected_identity,
        expected_ml_dsa_key,
    )
}
