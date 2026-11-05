use crate::error::Result;
use crate::ratchet::DoubleRatchet;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionMessage {
    pub ephemeral_pub: [u8; 32],
    pub sequence_number: u32,
    pub previous_chain_length: u32,
    pub ciphertext: Vec<u8>,
}

pub struct SecureSession {
    pub peer_id: String,
    pub ratchet: DoubleRatchet,
}

impl SecureSession {
    pub fn new(
        peer_id: String,
        shared_root_key: [u8; 32],
        is_alice: bool,
        remote_dh_pub: Option<[u8; 32]>,
    ) -> Result<Self> {
        let ratchet = DoubleRatchet::new(shared_root_key, is_alice, remote_dh_pub)?;
        Ok(Self { peer_id, ratchet })
    }

    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<SessionMessage> {
        let associated_data = self.peer_id.as_bytes();
        let (ciphertext, seq, prev_len) = self.ratchet.encrypt(plaintext, associated_data)?;

        Ok(SessionMessage {
            ephemeral_pub: self.ratchet.d_h_pub.to_bytes(),
            sequence_number: seq,
            previous_chain_length: prev_len,
            ciphertext,
        })
    }

    pub fn decrypt(&mut self, msg: &SessionMessage) -> Result<Vec<u8>> {
        let associated_data = self.peer_id.as_bytes();
        self.ratchet.decrypt(
            &msg.ciphertext,
            &msg.ephemeral_pub,
            msg.sequence_number,
            msg.previous_chain_length,
            associated_data,
        )
    }
}
