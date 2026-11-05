use crate::behaviour::{GhostBehaviour, GhostBehaviourEvent};
use crate::config::{parse_bootstrap_peer, relay_circuit_address, P2PConfig};
use crate::events::NetworkEvent;
use crate::protocol::{decode_message_envelope, MessageEnvelope, MAX_MESSAGE_ENVELOPE_BYTES};
use futures::StreamExt;
use libp2p::kad::store::MemoryStore;
use libp2p::swarm::behaviour::toggle::Toggle;
use libp2p::{
    autonat, dcutr, gossipsub, identify, kad, mdns, noise, tcp, yamux, Multiaddr, PeerId, Swarm,
    SwarmBuilder,
};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{error, info};

#[derive(Debug, Clone)]
pub enum P2PCommand {
    Publish {
        topic: String,
        envelope: MessageEnvelope,
    },
    Subscribe {
        topic: String,
    },
}

pub struct P2PNode {
    pub peer_id: PeerId,
    swarm: Swarm<GhostBehaviour>,
    event_sender: mpsc::UnboundedSender<NetworkEvent>,
    command_receiver: mpsc::UnboundedReceiver<P2PCommand>,
    relay_connections: HashMap<PeerId, Vec<libp2p::swarm::ConnectionId>>,
}

impl P2PNode {
    #[allow(clippy::type_complexity)]
    pub fn new(
        config: P2PConfig,
        local_key: libp2p::identity::Keypair,
    ) -> Result<
        (
            Self,
            mpsc::UnboundedReceiver<NetworkEvent>,
            mpsc::UnboundedSender<P2PCommand>,
        ),
        Box<dyn std::error::Error>,
    > {
        let peer_id = PeerId::from(local_key.public());
        info!("Local Peer ID: {:?}", peer_id);
        let bootstrap_peers = config
            .bootstrap_peers
            .iter()
            .map(|peer| parse_bootstrap_peer(peer))
            .collect::<Result<Vec<_>, _>>()?;
        let relay_addresses = config
            .relay_peers
            .iter()
            .map(|peer| relay_circuit_address(peer))
            .collect::<Result<Vec<_>, _>>()?;

        let (event_sender, event_receiver) = mpsc::unbounded_channel();
        let (command_sender, command_receiver) = mpsc::unbounded_channel();

        let mut swarm = SwarmBuilder::with_existing_identity(local_key)
            .with_tokio()
            .with_tcp(
                tcp::Config::default(),
                noise::Config::new,
                yamux::Config::default,
            )?
            .with_relay_client(noise::Config::new, yamux::Config::default)?
            .with_behaviour(|key, relay_client| {
                // Gossipsub setup
                let gossipsub_config = gossipsub::ConfigBuilder::default()
                    .heartbeat_interval(config.gossipsub_heartbeat)
                    .max_transmit_size(MAX_MESSAGE_ENVELOPE_BYTES)
                    .validation_mode(gossipsub::ValidationMode::Strict)
                    .build()?;
                let gossipsub = gossipsub::Behaviour::new(
                    gossipsub::MessageAuthenticity::Signed(key.clone()),
                    gossipsub_config,
                )?;

                // Kademlia DHT — active for global discovery (server mode).
                let store = MemoryStore::new(peer_id);
                let mut kademlia = kad::Behaviour::new(peer_id, store);
                kademlia.set_mode(Some(kad::Mode::Server));

                // Identify setup
                let identify = identify::Behaviour::new(identify::Config::new(
                    config.protocol_version.clone(),
                    key.public(),
                ));

                // mDNS is opt-in for local LAN discovery.
                let mdns = if config.enable_mdns {
                    Toggle::from(Some(mdns::tokio::Behaviour::new(
                        mdns::Config::default(),
                        peer_id,
                    )?))
                } else {
                    Toggle::from(None)
                };

                Ok(GhostBehaviour {
                    kademlia,
                    gossipsub,
                    identify,
                    autonat: autonat::Behaviour::new(peer_id, autonat::Config::default()),
                    mdns,
                    relay: relay_client,
                    dcutr: dcutr::Behaviour::new(peer_id),
                })
            })?
            .with_swarm_config(|c| c.with_idle_connection_timeout(Duration::from_secs(60)))
            .build();

        // Listen before bootstrapping so Identify can advertise usable addresses.
        let listen_addr: Multiaddr = config.listen_address.parse()?;
        swarm.listen_on(listen_addr)?;
        for relay_address in relay_addresses {
            swarm.listen_on(relay_address)?;
        }
        for (bootstrap_peer, address) in bootstrap_peers {
            swarm
                .behaviour_mut()
                .kademlia
                .add_address(&bootstrap_peer, address.clone());
            info!("Registered configured Kademlia bootstrap peer {bootstrap_peer}");
        }
        if !config.bootstrap_peers.is_empty() {
            swarm.behaviour_mut().kademlia.bootstrap()?;
        }

        Ok((
            Self {
                peer_id,
                swarm,
                event_sender,
                command_receiver,
                relay_connections: HashMap::new(),
            },
            event_receiver,
            command_sender,
        ))
    }

    pub fn subscribe(&mut self, topic_name: &str) -> Result<(), Box<dyn std::error::Error>> {
        let topic = gossipsub::IdentTopic::new(topic_name);
        self.swarm.behaviour_mut().gossipsub.subscribe(&topic)?;
        Ok(())
    }

    pub fn publish(
        &mut self,
        topic_name: &str,
        envelope: MessageEnvelope,
    ) -> Result<(), Box<dyn std::error::Error>> {
        envelope.validate()?;
        let topic = gossipsub::IdentTopic::new(topic_name);
        let serialized = serde_json::to_vec(&envelope)?;
        if serialized.len() > MAX_MESSAGE_ENVELOPE_BYTES {
            return Err("serialized message envelope exceeds size limit".into());
        }
        self.swarm
            .behaviour_mut()
            .gossipsub
            .publish(topic, serialized)?;
        Ok(())
    }

    pub async fn run(mut self) {
        loop {
            tokio::select! {
                event = self.swarm.select_next_some() => {
                    self.handle_swarm_event(event).await;
                }
                Some(cmd) = self.command_receiver.recv() => {
                    self.handle_command(cmd).await;
                }
            }
        }
    }

    async fn handle_command(&mut self, cmd: P2PCommand) {
        match cmd {
            P2PCommand::Publish { topic, envelope } => {
                if let Err(e) = self.publish(&topic, envelope) {
                    error!("Publish error: {:?}", e);
                }
            }
            P2PCommand::Subscribe { topic } => {
                if let Err(e) = self.subscribe(&topic) {
                    error!("Subscribe error: {:?}", e);
                }
            }
        }
    }

    async fn handle_swarm_event(&mut self, event: libp2p::swarm::SwarmEvent<GhostBehaviourEvent>) {
        use libp2p::swarm::SwarmEvent;
        match event {
            SwarmEvent::Behaviour(GhostBehaviourEvent::Mdns(mdns::Event::Discovered(list))) => {
                for (peer_id, addr) in list {
                    info!("mDNS discovered peer: {:?} at {:?}", peer_id, addr);
                    self.swarm
                        .behaviour_mut()
                        .kademlia
                        .add_address(&peer_id, addr.clone());
                    let _ = self.event_sender.send(NetworkEvent::PeerDiscovered {
                        peer_id,
                        addresses: vec![addr],
                    });
                }
            }
            SwarmEvent::Behaviour(GhostBehaviourEvent::Gossipsub(gossipsub::Event::Message {
                message,
                ..
            })) => {
                if let Ok(envelope) = decode_message_envelope(&message.data) {
                    let _ = self.event_sender.send(NetworkEvent::MessageReceived {
                        topic: message.topic.to_string(),
                        envelope,
                    });
                }
            }
            SwarmEvent::Behaviour(GhostBehaviourEvent::Kademlia(
                kad::Event::OutboundQueryProgressed {
                    result: kad::QueryResult::Bootstrap(Ok(progress)),
                    ..
                },
            )) => {
                if progress.num_remaining == 0 {
                    info!("Kademlia bootstrap completed");
                    let _ = self.event_sender.send(NetworkEvent::BootstrapComplete);
                    let discovery_key = format!("ghost-peer:{}", self.peer_id);
                    if let Err(error) = self
                        .swarm
                        .behaviour_mut()
                        .kademlia
                        .start_providing(kad::RecordKey::new(&discovery_key))
                    {
                        error!("Unable to advertise local peer in Kademlia: {error}");
                    }
                }
            }
            SwarmEvent::Behaviour(GhostBehaviourEvent::Autonat(
                autonat::Event::StatusChanged { new, .. },
            )) => {
                info!("AutoNAT status changed: {new:?}");
            }
            SwarmEvent::ConnectionEstablished {
                peer_id,
                connection_id,
                endpoint,
                ..
            } => {
                info!("Connected to peer: {:?}", peer_id);
                if endpoint.is_relayed() {
                    self.relay_connections
                        .entry(peer_id)
                        .or_default()
                        .push(connection_id);
                } else if let Some(relay_connections) = self.relay_connections.remove(&peer_id) {
                    for relay_connection in relay_connections {
                        let _ = self.swarm.close_connection(relay_connection);
                    }
                }
                let _ = self
                    .event_sender
                    .send(NetworkEvent::PeerConnected { peer_id });
            }
            SwarmEvent::ConnectionClosed { peer_id, .. } => {
                info!("Disconnected from peer: {:?}", peer_id);
                let _ = self
                    .event_sender
                    .send(NetworkEvent::PeerDisconnected { peer_id });
            }
            _ => {}
        }
    }
}
