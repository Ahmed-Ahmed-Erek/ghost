use openmls::prelude::tls_codec::{Deserialize, Serialize};
use openmls::{
    framing::{MlsMessageIn, ProcessedMessageContent, Sender},
    group::{GroupId, MlsGroup as OpenMlsGroup, StagedWelcome},
    key_packages::KeyPackageIn,
    prelude::{Credential, LeafNodeIndex, MlsGroupJoinConfig, ProtocolVersion},
};
use openmls_basic_credential::SignatureKeyPair;
use openmls_traits::{
    storage::{StorageProvider, CURRENT_VERSION},
    OpenMlsProvider,
};

use super::{
    credential::{verify_basic_credential, MlsIdentity},
    operation_error, MlsError, MLS_CIPHERSUITE,
};

/// Serialized MLS message wrapper suitable for transport over the application's P2P layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MlsMessage(pub Vec<u8>);

/// Membership operation outputs. `welcome` is present when members were added.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MlsCommit {
    pub commit: MlsMessage,
    pub welcome: Option<MlsMessage>,
    pub group_info: Option<MlsMessage>,
}

/// An OpenMLS group paired with the local ML-DSA-65 signer.
pub struct MlsGroup {
    inner: OpenMlsGroup,
    signer: SignatureKeyPair,
}

impl MlsGroup {
    /// Create an MLS group with a caller-supplied stable group ID.
    pub fn create(
        group_id: &[u8],
        identity: MlsIdentity,
        provider: &impl OpenMlsProvider,
    ) -> Result<Self, MlsError> {
        let MlsIdentity {
            credential, signer, ..
        } = identity;
        let inner = OpenMlsGroup::new_with_group_id(
            provider,
            &signer,
            &MlsIdentity::create_config(),
            GroupId::from_slice(group_id),
            credential,
        )
        .map_err(operation_error)?;
        Self::verify_group_members(&inner)?;
        Ok(Self { inner, signer })
    }

    /// Load an existing group from the provider's persistent OpenMLS storage.
    pub fn load(
        group_id: &[u8],
        identity: MlsIdentity,
        storage: &impl StorageProvider<CURRENT_VERSION>,
    ) -> Result<Self, MlsError> {
        let inner = OpenMlsGroup::load(storage, &GroupId::from_slice(group_id))
            .map_err(operation_error)?
            .ok_or_else(|| MlsError::Operation("MLS group is not persisted".to_string()))?;
        if inner.ciphersuite() != MLS_CIPHERSUITE {
            return Err(MlsError::LegacyCiphersuiteRejected);
        }
        Self::verify_group_members(&inner)?;
        if inner
            .credential()
            .map_err(operation_error)?
            .serialized_content()
            != identity.credential.credential.serialized_content()
            || inner
                .credential()
                .map_err(operation_error)?
                .credential_type()
                != identity.credential.credential.credential_type()
        {
            return Err(MlsError::InvalidIdentityCredential);
        }
        Ok(Self {
            inner,
            signer: identity.signer,
        })
    }

    /// Create an ML-DSA-65-signed KeyPackage for distribution to a group owner.
    pub fn create_key_package(
        identity: &MlsIdentity,
        provider: &impl OpenMlsProvider,
    ) -> Result<MlsMessage, MlsError> {
        let package = openmls::key_packages::KeyPackage::builder()
            .build(
                super::MLS_CIPHERSUITE,
                provider,
                identity.signer(),
                identity.credential(),
            )
            .map_err(operation_error)?;
        package
            .key_package()
            .tls_serialize_detached()
            .map(MlsMessage)
            .map_err(|error| MlsError::Wire(error.to_string()))
    }

    /// Add a member only after validating their versioned hybrid identity binding.
    pub fn add_member(
        &mut self,
        key_package: &[u8],
        expected_identity: &[u8],
        provider: &impl OpenMlsProvider,
    ) -> Result<MlsCommit, MlsError> {
        let input = KeyPackageIn::tls_deserialize_exact(key_package)
            .map_err(|error| MlsError::Wire(error.to_string()))?;
        let credential = input.unverified_credential();
        if credential.credential.credential_type() != openmls::prelude::CredentialType::Basic {
            return Err(MlsError::InvalidIdentityCredential);
        }
        verify_basic_credential(
            &credential.credential,
            Some(expected_identity),
            Some(credential.signature_key.as_slice()),
        )?;
        let key_package = input
            .validate(provider.crypto(), ProtocolVersion::Mls10)
            .map_err(operation_error)?;
        let (commit, welcome, group_info) = self
            .inner
            .add_members(provider, &self.signer, &[key_package])
            .map_err(operation_error)?;
        self.inner
            .merge_pending_commit(provider)
            .map_err(operation_error)?;
        Ok(MlsCommit {
            commit: serialize_message(commit)?,
            welcome: Some(serialize_message(welcome)?),
            group_info: group_info
                .map(|info| info.tls_serialize_detached().map(MlsMessage))
                .transpose()
                .map_err(|error| MlsError::Wire(error.to_string()))?,
        })
    }

    /// Remove a member by leaf index, advancing the epoch and ratchet tree.
    pub fn remove_member(
        &mut self,
        leaf_index: u32,
        provider: &impl OpenMlsProvider,
    ) -> Result<MlsCommit, MlsError> {
        let (commit, welcome, group_info) = self
            .inner
            .remove_members(provider, &self.signer, &[LeafNodeIndex::new(leaf_index)])
            .map_err(operation_error)?;
        self.inner
            .merge_pending_commit(provider)
            .map_err(operation_error)?;
        Ok(MlsCommit {
            commit: serialize_message(commit)?,
            welcome: welcome.map(serialize_message).transpose()?,
            group_info: group_info
                .map(|info| info.tls_serialize_detached().map(MlsMessage))
                .transpose()
                .map_err(|error| MlsError::Wire(error.to_string()))?,
        })
    }

    /// Resolve a stable Ed25519 identity to its MLS leaf index.
    pub fn member_leaf_index(&self, identity: &[u8]) -> Option<u32> {
        self.inner
            .members()
            .find(|member| {
                verify_basic_credential(
                    &member.credential,
                    Some(identity),
                    Some(member.signature_key.as_slice()),
                )
                .is_ok()
            })
            .map(|member| member.index.u32())
    }

    /// Return the signature keys for all active members in this group.
    pub fn member_signature_keys(&self) -> Vec<Vec<u8>> {
        self.inner
            .members()
            .map(|member| member.signature_key)
            .collect()
    }

    /// Return the stable Ed25519 identity IDs after validating each member's
    /// hybrid credential and its binding to the MLS ML-DSA signature key.
    pub fn member_identities(&self) -> Result<Vec<Vec<u8>>, MlsError> {
        self.inner
            .members()
            .map(|member| {
                verify_basic_credential(
                    &member.credential,
                    None,
                    Some(member.signature_key.as_slice()),
                )
                .map(|credential| credential.ed25519_identity)
            })
            .collect()
    }

    /// Commit a fresh update path for post-compromise security.
    pub fn self_update(&mut self, provider: &impl OpenMlsProvider) -> Result<MlsMessage, MlsError> {
        let bundle = self
            .inner
            .self_update(provider, &self.signer, Default::default())
            .map_err(operation_error)?;
        let (commit, _, _) = bundle.into_contents();
        self.inner
            .merge_pending_commit(provider)
            .map_err(operation_error)?;
        serialize_message(commit)
    }

    /// Encrypt an application message and bind its application metadata as AAD.
    pub fn encrypt(
        &mut self,
        plaintext: &[u8],
        aad: &[u8],
        provider: &impl OpenMlsProvider,
    ) -> Result<MlsMessage, MlsError> {
        self.inner.set_aad(aad.to_vec());
        let message = self
            .inner
            .create_message(provider, &self.signer, plaintext)
            .map_err(operation_error)?;
        serialize_message(message)
    }

    /// Decrypt and authenticate an MLS application message with the expected AAD.
    pub fn decrypt(
        &mut self,
        message: &[u8],
        aad: &[u8],
        provider: &impl OpenMlsProvider,
    ) -> Result<Vec<u8>, MlsError> {
        self.decrypt_for_identity(message, aad, None, provider)
    }

    /// Decrypt an application message and bind the authenticated MLS
    /// credential to the transport's expected Ed25519 identity.
    pub fn decrypt_for_identity(
        &mut self,
        message: &[u8],
        aad: &[u8],
        expected_identity: Option<&[u8]>,
        provider: &impl OpenMlsProvider,
    ) -> Result<Vec<u8>, MlsError> {
        let input = MlsMessageIn::tls_deserialize_exact(message)
            .map_err(|error| MlsError::Wire(error.to_string()))?;
        let protocol_message = input
            .try_into_protocol_message()
            .map_err(|error| MlsError::Wire(error.to_string()))?;
        let processed = self
            .inner
            .process_message(provider, protocol_message)
            .map_err(operation_error)?;
        let credential = verify_basic_credential(processed.credential(), expected_identity, None)?;
        if processed.aad() != aad {
            return Err(MlsError::Operation(
                "MLS authenticated data did not match the expected context".to_string(),
            ));
        }
        let _authenticated_identity = credential.ed25519_identity;
        match processed.into_content() {
            ProcessedMessageContent::ApplicationMessage(message) => Ok(message.into_bytes()),
            _ => Err(MlsError::NotApplication),
        }
    }

    /// Authenticate and merge a remote MLS Commit, including ordered epoch changes.
    pub fn process_commit(
        &mut self,
        message: &[u8],
        provider: &impl OpenMlsProvider,
    ) -> Result<(), MlsError> {
        self.process_commit_from(message, None, provider)
    }

    /// Authenticate the Commit and require its MLS credential to match the
    /// transport-authenticated peer identity before merging the new epoch.
    pub fn process_commit_from(
        &mut self,
        message: &[u8],
        expected_identity: Option<&[u8]>,
        provider: &impl OpenMlsProvider,
    ) -> Result<(), MlsError> {
        let input = MlsMessageIn::tls_deserialize_exact(message)
            .map_err(|error| MlsError::Wire(error.to_string()))?;
        let protocol_message = input
            .try_into_protocol_message()
            .map_err(|error| MlsError::Wire(error.to_string()))?;
        let processed = self
            .inner
            .process_message(provider, protocol_message)
            .map_err(operation_error)?;
        verify_basic_credential(processed.credential(), expected_identity, None)?;
        let sender = processed.sender().clone();
        match processed.into_content() {
            ProcessedMessageContent::StagedCommitMessage(commit) => {
                Self::verify_staged_commit_credentials(&self.inner, &commit, &sender)?;
                self.inner
                    .merge_staged_commit(provider, *commit)
                    .map_err(operation_error)
            }
            ProcessedMessageContent::OwnPendingCommit => self
                .inner
                .merge_pending_commit(provider)
                .map_err(operation_error),
            _ => Err(MlsError::Operation(
                "MLS handshake message did not contain a Commit".to_string(),
            )),
        }
    }

    /// Export 32 bytes of epoch-bound secret material.
    pub fn export_secret(
        &self,
        label: &str,
        context: &[u8],
        provider: &impl OpenMlsProvider,
    ) -> Result<[u8; 32], MlsError> {
        let exported = self
            .inner
            .export_secret(provider.crypto(), label, context, 32)
            .map_err(operation_error)?;
        exported
            .try_into()
            .map_err(|bytes: Vec<u8>| MlsError::InvalidExportLength(bytes.len()))
    }

    /// Return the current group epoch.
    pub fn epoch(&self) -> u64 {
        self.inner.epoch().as_u64()
    }

    /// Return the group's stable identifier.
    pub fn group_id(&self) -> &[u8] {
        self.inner.group_id().as_slice()
    }

    /// Join from a Welcome message and its ratchet tree.
    pub fn join(
        welcome: &[u8],
        ratchet_tree: Option<openmls::treesync::RatchetTreeIn>,
        identity: MlsIdentity,
        provider: &impl OpenMlsProvider,
    ) -> Result<Self, MlsError> {
        let input = MlsMessageIn::tls_deserialize_exact(welcome)
            .map_err(|error| MlsError::Wire(error.to_string()))?;
        let welcome = match input.extract() {
            openmls::framing::MlsMessageBodyIn::Welcome(welcome) => welcome,
            _ => return Err(MlsError::Wire("expected MLS Welcome".to_string())),
        };
        let staged = StagedWelcome::new_from_welcome(
            provider,
            &MlsGroupJoinConfig::default(),
            welcome,
            ratchet_tree,
        )
        .map_err(operation_error)?;
        let inner = staged.into_group(provider).map_err(operation_error)?;
        if inner.ciphersuite() != MLS_CIPHERSUITE {
            return Err(MlsError::LegacyCiphersuiteRejected);
        }
        Self::verify_group_members(&inner)?;
        if inner
            .credential()
            .map_err(operation_error)?
            .serialized_content()
            != identity.credential.credential.serialized_content()
        {
            return Err(MlsError::InvalidIdentityCredential);
        }
        Ok(Self {
            inner,
            signer: identity.signer,
        })
    }

    fn verify_group_members(group: &OpenMlsGroup) -> Result<(), MlsError> {
        for member in group.members() {
            verify_basic_credential(
                &member.credential,
                None,
                Some(member.signature_key.as_slice()),
            )?;
        }
        Ok(())
    }

    fn verify_leaf_credential(
        credential: &Credential,
        signature_key: &[u8],
    ) -> Result<Vec<u8>, MlsError> {
        verify_basic_credential(credential, None, Some(signature_key))?;
        Ok(credential.serialized_content().to_vec())
    }

    fn verify_staged_commit_credentials(
        group: &OpenMlsGroup,
        commit: &openmls::group::StagedCommit,
        commit_sender: &Sender,
    ) -> Result<(), MlsError> {
        let mut verified_credentials = Vec::new();
        if let Some(leaf) = commit.update_path_leaf_node() {
            if let Sender::Member(index) = commit_sender {
                let previous = group
                    .member(*index)
                    .ok_or(MlsError::InvalidIdentityCredential)?;
                Self::ensure_identity_unchanged(previous, leaf.credential())?;
            }
            verified_credentials.push(Self::verify_leaf_credential(
                leaf.credential(),
                leaf.signature_key().as_slice(),
            )?);
        }
        for queued in commit.add_proposals() {
            let leaf = queued.add_proposal().key_package().leaf_node();
            verified_credentials.push(Self::verify_leaf_credential(
                leaf.credential(),
                leaf.signature_key().as_slice(),
            )?);
        }
        for queued in commit.update_proposals() {
            let leaf = queued.update_proposal().leaf_node();
            let Sender::Member(index) = queued.sender() else {
                return Err(MlsError::InvalidIdentityCredential);
            };
            let previous = group
                .member(*index)
                .ok_or(MlsError::InvalidIdentityCredential)?;
            Self::ensure_identity_unchanged(previous, leaf.credential())?;
            verified_credentials.push(Self::verify_leaf_credential(
                leaf.credential(),
                leaf.signature_key().as_slice(),
            )?);
        }
        for credential in commit.credentials_to_verify() {
            verify_basic_credential(credential, None, None)?;
            if !verified_credentials
                .iter()
                .any(|encoded| encoded.as_slice() == credential.serialized_content())
            {
                return Err(MlsError::InvalidIdentityCredential);
            }
        }
        Ok(())
    }

    fn ensure_identity_unchanged(
        previous: &Credential,
        replacement: &Credential,
    ) -> Result<(), MlsError> {
        if previous.credential_type() != replacement.credential_type()
            || previous.serialized_content() != replacement.serialized_content()
        {
            return Err(MlsError::IdentityRotationRequired);
        }
        Ok(())
    }
}

fn serialize_message(message: openmls::framing::MlsMessageOut) -> Result<MlsMessage, MlsError> {
    message
        .tls_serialize_detached()
        .map(MlsMessage)
        .map_err(|error| MlsError::Wire(error.to_string()))
}
