use crate::protocol::MessageEnvelope;
use libp2p::PeerId;

#[derive(Debug, Clone)]
pub enum NetworkEvent {
    PeerDiscovered {
        peer_id: PeerId,
        addresses: Vec<libp2p::Multiaddr>,
    },
    PeerConnected {
        peer_id: PeerId,
    },
    PeerDisconnected {
        peer_id: PeerId,
    },
    MessageReceived {
        topic: String,
        envelope: MessageEnvelope,
    },
    BootstrapComplete,
    KtMirrorDiverged {
        mirror_id: Vec<u8>,
        expected_size: u64,
        received_size: u64,
    },
    KtMirrorUpdated {
        mirror_id: Vec<u8>,
        tree_size: u64,
    },
}
