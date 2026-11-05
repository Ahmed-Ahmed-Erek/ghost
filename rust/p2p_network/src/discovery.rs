use libp2p::{
    kad::{store::MemoryStore, Behaviour, QueryId},
    Multiaddr, PeerId,
};
use std::collections::HashMap;

pub struct DiscoveryManager {
    pub active_queries: HashMap<QueryId, String>,
}

impl DiscoveryManager {
    pub fn new() -> Self {
        Self {
            active_queries: HashMap::new(),
        }
    }

    pub fn bootstrap(
        &mut self,
        kademlia: &mut Behaviour<MemoryStore>,
    ) -> Result<QueryId, Box<dyn std::error::Error>> {
        kademlia
            .bootstrap()
            .map_err(|error| Box::new(error) as Box<dyn std::error::Error>)
    }

    pub fn add_address(
        &mut self,
        kademlia: &mut Behaviour<MemoryStore>,
        peer_id: PeerId,
        address: Multiaddr,
    ) {
        kademlia.add_address(&peer_id, address);
    }
}

impl Default for DiscoveryManager {
    fn default() -> Self {
        Self::new()
    }
}
