use crate::error::{CryptoError, Result};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const SPQR_KDF_INFO: &[u8] = b"GHOST-SPQR-BRAID-2026";
const MAX_SPQR_EPOCH_GAP: u64 = 4096;
const SPQR_BRAID_STATE_VERSION: u8 = 2;
pub(crate) const SPQR_FRAME_TAG: u8 = 0x45;
pub(crate) const SPQR_HEADER_LEN: usize = 2321;

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct SpqrBraidState {
    #[serde(default)]
    version: u8,
    pub(crate) send_root: [u8; 32],
    pub(crate) recv_root: [u8; 32],
    pub(crate) send_epoch: u64,
    pub(crate) recv_epoch: u64,
    recv_seen_epochs: Vec<u64>,
    #[serde(default)]
    recv_pending_roots: Vec<PendingRecvRoot>,
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
struct PendingRecvRoot {
    epoch: u64,
    shared_secret: [u8; 32],
    authenticated_header: Vec<u8>,
}

impl SpqrBraidState {
    pub fn new(initial_root: [u8; 32]) -> Self {
        Self {
            version: SPQR_BRAID_STATE_VERSION,
            send_root: initial_root,
            recv_root: initial_root,
            send_epoch: 0,
            recv_epoch: 0,
            recv_seen_epochs: Vec::new(),
            recv_pending_roots: Vec::new(),
        }
    }

    pub(crate) fn validate_state(&self) -> Result<()> {
        if self.version != SPQR_BRAID_STATE_VERSION {
            return Err(CryptoError::SerializationError(
                "Unsupported persisted SPQR braid state version".to_string(),
            ));
        }
        let newest_allowed = self
            .recv_epoch
            .checked_add(MAX_SPQR_EPOCH_GAP)
            .ok_or_else(|| CryptoError::SerializationError("SPQR epoch exhausted".to_string()))?;
        let oldest_allowed = self.recv_epoch.saturating_sub(MAX_SPQR_EPOCH_GAP);
        if self.recv_pending_roots.len() > MAX_SPQR_EPOCH_GAP as usize
            || self.recv_seen_epochs.len() > (MAX_SPQR_EPOCH_GAP as usize * 2 + 1)
        {
            return Err(CryptoError::SerializationError(
                "Persisted SPQR epoch window exceeds its limit".to_string(),
            ));
        }
        let mut seen = std::collections::HashSet::with_capacity(self.recv_seen_epochs.len());
        for epoch in &self.recv_seen_epochs {
            if *epoch < oldest_allowed || *epoch > newest_allowed || !seen.insert(*epoch) {
                return Err(CryptoError::SerializationError(
                    "Invalid persisted SPQR replay window".to_string(),
                ));
            }
        }
        let mut pending = std::collections::HashSet::with_capacity(self.recv_pending_roots.len());
        for entry in &self.recv_pending_roots {
            if entry.epoch <= self.recv_epoch
                || entry.epoch > newest_allowed
                || !seen.contains(&entry.epoch)
                || !pending.insert(entry.epoch)
                || entry.authenticated_header.len() != SPQR_HEADER_LEN
                || entry.authenticated_header.first() != Some(&SPQR_FRAME_TAG)
                || entry.authenticated_header.get(1..9)
                    != Some(entry.epoch.to_be_bytes().as_slice())
            {
                return Err(CryptoError::SerializationError(
                    "Invalid persisted SPQR pending root".to_string(),
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn next_send_root(
        &self,
        shared_secret: &[u8],
        epoch: u64,
        authenticated_header: &[u8],
    ) -> Result<[u8; 32]> {
        if epoch
            != self.send_epoch.checked_add(1).ok_or_else(|| {
                CryptoError::RatchetFailed("SPQR sending epoch exhausted".to_string())
            })?
        {
            return Err(CryptoError::RatchetFailed(
                "SPQR sending epoch is not consecutive".to_string(),
            ));
        }
        derive_root(&self.send_root, shared_secret, epoch, authenticated_header)
    }

    pub(crate) fn validate_recv_epoch(&self, epoch: u64) -> Result<()> {
        let oldest_allowed = self.recv_epoch.saturating_sub(MAX_SPQR_EPOCH_GAP);
        let newest_allowed = self
            .recv_epoch
            .checked_add(MAX_SPQR_EPOCH_GAP)
            .ok_or_else(|| CryptoError::RatchetFailed("SPQR epoch exhausted".to_string()))?;
        if epoch == 0 || epoch < oldest_allowed || epoch > newest_allowed {
            return Err(CryptoError::RatchetFailed(format!(
                "SPQR epoch {epoch} is outside the accepted window"
            )));
        }
        if self.recv_seen_epochs.contains(&epoch) {
            return Err(CryptoError::RatchetFailed(format!(
                "Replayed SPQR epoch {epoch}"
            )));
        }
        Ok(())
    }

    pub(crate) fn mark_recv_epoch(
        &mut self,
        epoch: u64,
        shared_secret: &[u8],
        authenticated_header: &[u8],
    ) -> Result<bool> {
        let is_latest = self
            .recv_seen_epochs
            .iter()
            .copied()
            .max()
            .map(|latest| epoch > latest)
            .unwrap_or(true);
        self.recv_seen_epochs.push(epoch);
        self.recv_pending_roots.push(PendingRecvRoot {
            epoch,
            shared_secret: shared_secret.try_into().map_err(|_| {
                CryptoError::RatchetFailed("Invalid SPQR shared-secret length".to_string())
            })?,
            authenticated_header: authenticated_header.to_vec(),
        });
        while let Some(next_epoch) = self.recv_epoch.checked_add(1) {
            let Some(index) = self
                .recv_pending_roots
                .iter()
                .position(|entry| entry.epoch == next_epoch)
            else {
                break;
            };
            let pending = self.recv_pending_roots.remove(index);
            self.recv_root = derive_root(
                &self.recv_root,
                &pending.shared_secret,
                pending.epoch,
                &pending.authenticated_header,
            )?;
            self.recv_epoch = next_epoch;
        }
        let oldest_allowed = self.recv_epoch.saturating_sub(MAX_SPQR_EPOCH_GAP);
        self.recv_seen_epochs
            .retain(|seen_epoch| *seen_epoch >= oldest_allowed);
        Ok(is_latest)
    }
}

fn derive_root(
    current_root: &[u8; 32],
    shared_secret: &[u8],
    epoch: u64,
    authenticated_header: &[u8],
) -> Result<[u8; 32]> {
    let mut info = Zeroizing::new(Vec::with_capacity(
        SPQR_KDF_INFO.len() + 8 + authenticated_header.len(),
    ));
    info.extend_from_slice(SPQR_KDF_INFO);
    info.extend_from_slice(&epoch.to_be_bytes());
    info.extend_from_slice(authenticated_header);
    let hk = Hkdf::<Sha256>::new(Some(current_root), shared_secret);
    let mut next_root = [0u8; 32];
    hk.expand(&info, &mut next_root)
        .map_err(|_| CryptoError::HkdfFailed)?;
    Ok(next_root)
}


#[cfg(test)]
mod tests {
    use super::*;

    fn authenticated_header(epoch: u64) -> Vec<u8> {
        let mut header = vec![0u8; SPQR_HEADER_LEN];
        header[0] = SPQR_FRAME_TAG;
        header[1..9].copy_from_slice(&epoch.to_be_bytes());
        header
    }

    #[test]
    fn pending_epoch_is_replay_protected_across_state_restore() {
        let initial_root = [17u8; 32];
        let mut state = SpqrBraidState::new(initial_root);
        let header = authenticated_header(2);

        assert!(state.validate_recv_epoch(2).is_ok());
        assert!(state.mark_recv_epoch(2, &[2u8; 32], &header).unwrap());
        assert_eq!(state.recv_epoch, 0);
        assert_eq!(state.recv_pending_roots.len(), 1);

        let encoded = serde_json::to_vec(&state).unwrap();
        let mut restored: SpqrBraidState = serde_json::from_slice(&encoded).unwrap();
        restored.validate_state().unwrap();
        assert!(restored.validate_recv_epoch(2).is_err());

        let first_header = authenticated_header(1);
        assert!(!restored
            .mark_recv_epoch(1, &[1u8; 32], &first_header)
            .unwrap());
        assert_eq!(restored.recv_epoch, 2);
        assert!(restored.recv_pending_roots.is_empty());

        let root_after_first =
            derive_root(&initial_root, &[1u8; 32], 1, &first_header).unwrap();
        let expected_root =
            derive_root(&root_after_first, &[2u8; 32], 2, &header).unwrap();
        assert_eq!(restored.recv_root, expected_root);
        assert!(restored.validate_recv_epoch(1).is_err());
        assert!(restored.validate_recv_epoch(2).is_err());
    }

    #[test]
    fn persisted_pending_root_rejects_header_epoch_mismatch() {
        let mut state = SpqrBraidState::new([23u8; 32]);
        let header = authenticated_header(3);
        state.mark_recv_epoch(3, &[3u8; 32], &header).unwrap();
        state.recv_pending_roots[0].authenticated_header[8] ^= 1;

        assert!(state.validate_state().is_err());
    }

    #[test]
    fn receive_epoch_window_enforces_inclusive_boundaries() {
        let mut state = SpqrBraidState::new([29u8; 32]);
        state.recv_epoch = 5000;

        assert!(state.validate_recv_epoch(904).is_ok());
        assert!(state.validate_recv_epoch(9096).is_ok());
        assert!(state.validate_recv_epoch(903).is_err());
        assert!(state.validate_recv_epoch(9097).is_err());
        assert!(state.validate_recv_epoch(0).is_err());
    }
}
