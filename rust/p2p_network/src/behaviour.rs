use libp2p::swarm::behaviour::toggle::Toggle;
use libp2p::swarm::NetworkBehaviour;
use libp2p::{autonat, dcutr, gossipsub, identify, kad, mdns, relay};

// libp2p's derive may emit an unreachable path for uninhabited ToSwarm types.
// Keep this allowance scoped to the generated NetworkBehaviour implementation.
#[allow(unreachable_code)]
#[derive(NetworkBehaviour)]
pub struct GhostBehaviour {
    pub kademlia: kad::Behaviour<kad::store::MemoryStore>,
    pub gossipsub: gossipsub::Behaviour,
    pub identify: identify::Behaviour,
    pub autonat: autonat::Behaviour,
    /// mDNS is disabled by default and can be enabled for local LAN discovery.
    pub mdns: Toggle<mdns::tokio::Behaviour>,
    // NAT traversal: circuit relay + hole punching.
    pub relay: relay::client::Behaviour,
    pub dcutr: dcutr::Behaviour,
}
