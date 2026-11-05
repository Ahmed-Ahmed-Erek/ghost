use libp2p::{multiaddr::Protocol, Multiaddr, PeerId};
use std::{sync::OnceLock, time::Duration};

/// Bootstrap nodes are supplied by the deployment through
/// `GHOST_BOOTSTRAP_PEERS` as comma-separated `/ip4|ip6/.../p2p/<PeerId>`
/// multiaddresses. No project-operated public nodes are currently published.
pub const DEFAULT_BOOTSTRAP_PEERS: &[&str] = &[];

fn parse_bootstrap_peers(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|peer| !peer.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Clone, Debug)]
pub struct P2PConfig {
    pub listen_address: String,
    pub bootstrap_peers: Vec<String>,
    pub relay_peers: Vec<String>,
    pub enable_mdns: bool,
    pub gossipsub_heartbeat: Duration,
    pub protocol_version: String,
}

impl Default for P2PConfig {
    fn default() -> Self {
        let bootstrap_peers = std::env::var("GHOST_BOOTSTRAP_PEERS")
            .ok()
            .or_else(|| option_env!("GHOST_BOOTSTRAP_PEERS").map(str::to_owned))
            .map_or_else(
                || parse_bootstrap_peers(""),
                |peers| parse_bootstrap_peers(&peers),
            );
        if bootstrap_peers.is_empty() {
            static EMPTY_BOOTSTRAP_WARNING: OnceLock<()> = OnceLock::new();
            EMPTY_BOOTSTRAP_WARNING.get_or_init(|| {
                log::warn!(
                    "Node will only reach peers via explicit QR/dial. Expected for QR-only mode, NOT for global DHT."
                );
            });
        }

        Self {
            listen_address: "/ip4/0.0.0.0/tcp/0".to_string(),
            bootstrap_peers,
            relay_peers: std::env::var("GHOST_RELAY_PEERS")
                .ok()
                .or_else(|| option_env!("GHOST_RELAY_PEERS").map(str::to_owned))
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|peer| !peer.is_empty())
                .map(str::to_owned)
                .collect(),
            enable_mdns: false,
            gossipsub_heartbeat: Duration::from_secs(1),
            protocol_version: "/ghost/p2p/1.0.0".to_string(),
        }
    }
}

impl P2PConfig {
    /// Create config with defaults but override bootstrap peers.
    pub fn with_bootstrap_peers(peers: Vec<String>) -> Self {
        Self {
            bootstrap_peers: peers,
            ..Default::default()
        }
    }

    /// Create config for local/dev testing without joining the global DHT.
    pub fn local_only() -> Self {
        Self {
            bootstrap_peers: Vec::new(),
            relay_peers: Vec::new(),
            enable_mdns: false,
            ..Default::default()
        }
    }

    /// Create config for LAN discovery (explicit mDNS opt-in).
    pub fn with_mdns_enabled() -> Self {
        Self {
            enable_mdns: true,
            ..Default::default()
        }
    }
}

/// Parse and validate a bootstrap multiaddress containing its expected PeerId.
pub fn parse_bootstrap_peer(value: &str) -> Result<(PeerId, Multiaddr), String> {
    let mut address: Multiaddr = value
        .trim()
        .parse()
        .map_err(|error| format!("invalid bootstrap multiaddress: {error}"))?;
    match address.pop() {
        Some(Protocol::P2p(peer_id)) => Ok((peer_id, address)),
        _ => Err("bootstrap multiaddress must end in /p2p/<PeerId>".to_string()),
    }
}

/// Turn a configured relay multiaddress into the address used to request a
/// client reservation from that relay.
pub fn relay_circuit_address(value: &str) -> Result<Multiaddr, String> {
    let (peer_id, mut address) = parse_bootstrap_peer(value)?;
    address.push(Protocol::P2p(peer_id));
    address.push(Protocol::P2pCircuit);
    Ok(address)
}

#[cfg(test)]
mod tests {
    use super::parse_bootstrap_peers;

    #[test]
    fn empty_bootstrap_peer_configuration_produces_no_peers() {
        assert!(parse_bootstrap_peers("").is_empty());
        assert!(parse_bootstrap_peers(" ,  , ").is_empty());
    }
}
