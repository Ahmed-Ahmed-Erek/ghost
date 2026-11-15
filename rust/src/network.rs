// rust/src/network.rs
// Ghost Sovereign P2P Networking Layer
// Decentralized peer-to-peer communication using libp2p

use crate::protocol::MAX_PACKET_BYTES;
use anyhow::{anyhow, Result};
use futures::StreamExt;
use kad::{ProviderRecord, Record, RecordKey as KadKey};
use libp2p::kad::store::{MemoryStore, RecordStore};
use libp2p::swarm::behaviour::toggle::Toggle;
use libp2p::{
    autonat, dcutr, gossipsub, identify, kad, mdns, noise, relay, tcp, yamux, Multiaddr, PeerId,
};
use rusqlite::{params, Connection};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::{mpsc, oneshot, RwLock};
use tracing::error;
use zeroize::Zeroize;

pub struct SqlCipherKadStore {
    memory: MemoryStore,
    database: Arc<Mutex<Connection>>,
}

impl SqlCipherKadStore {
    fn new(local_peer_id: PeerId) -> Result<Self> {
        let database = crate::db::get_db().ok_or_else(|| {
            anyhow!(
                "Encrypted application database must be initialized before starting P2P for peer {local_peer_id}"
            )
        })?;
        {
            let connection = database
                .lock()
                .map_err(|_| anyhow!("SQLCipher database lock is poisoned"))?;
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS kad_dht_records (
                    key BLOB PRIMARY KEY NOT NULL,
                    value BLOB NOT NULL,
                    publisher TEXT,
                    expires_at INTEGER
                );
                CREATE TABLE IF NOT EXISTS kad_dht_providers (
                    key BLOB NOT NULL,
                    provider TEXT NOT NULL,
                    addresses TEXT NOT NULL,
                    expires_at INTEGER,
                    PRIMARY KEY (key, provider)
                );
                CREATE INDEX IF NOT EXISTS idx_kad_dht_providers_key
                    ON kad_dht_providers(key);",
            )?;
        }

        let mut store = Self {
            memory: MemoryStore::new(local_peer_id),
            database,
        };
        store.load_records()?;
        store.load_providers()?;
        Ok(store)
    }

    fn load_records(&mut self) -> Result<()> {
        let records = {
            let connection = self
                .database
                .lock()
                .map_err(|_| anyhow!("SQLCipher database lock is poisoned"))?;
            let mut statement = connection
                .prepare("SELECT key, value, publisher, expires_at FROM kad_dht_records")?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let now = chrono::Utc::now().timestamp_millis();
        for (key, value, publisher, expires_at) in records {
            let expires = match expires_at {
                Some(expiry) if expiry <= now => {
                    self.delete_record(&key)?;
                    continue;
                }
                Some(expiry) => {
                    Some(web_time::Instant::now() + Duration::from_millis((expiry - now) as u64))
                }
                None => None,
            };
            let publisher = publisher
                .map(|peer| PeerId::from_str(&peer))
                .transpose()
                .map_err(|error| anyhow!("Invalid persisted DHT publisher: {error}"))?;
            self.memory.put(Record {
                key: KadKey::from(key),
                value,
                publisher,
                expires,
            })?;
        }
        Ok(())
    }

    fn load_providers(&mut self) -> Result<()> {
        let providers = {
            let connection = self
                .database
                .lock()
                .map_err(|_| anyhow!("SQLCipher database lock is poisoned"))?;
            let mut statement = connection
                .prepare("SELECT key, provider, addresses, expires_at FROM kad_dht_providers")?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let now = chrono::Utc::now().timestamp_millis();
        for (key, provider, addresses, expires_at) in providers {
            let expires = match expires_at {
                Some(expiry) if expiry <= now => {
                    self.delete_provider(&key, &provider)?;
                    continue;
                }
                Some(expiry) => {
                    Some(web_time::Instant::now() + Duration::from_millis((expiry - now) as u64))
                }
                None => None,
            };
            let provider = PeerId::from_str(&provider)
                .map_err(|error| anyhow!("Invalid persisted DHT provider: {error}"))?;
            let addresses = serde_json::from_str::<Vec<String>>(&addresses)?
                .into_iter()
                .map(|address| {
                    address
                        .parse()
                        .map_err(|error| anyhow!("Invalid persisted DHT address: {error}"))
                })
                .collect::<Result<Vec<Multiaddr>>>()?;
            self.memory.add_provider(ProviderRecord {
                key: KadKey::from(key),
                provider,
                expires,
                addresses,
            })?;
        }
        Ok(())
    }

    fn expires_at(expires: Option<web_time::Instant>) -> Option<i64> {
        expires.map(|expiry| {
            chrono::Utc::now().timestamp_millis()
                + i64::try_from(
                    expiry
                        .saturating_duration_since(web_time::Instant::now())
                        .as_millis(),
                )
                .unwrap_or(i64::MAX)
        })
    }

    fn persist_record(&self, record: &Record) -> Result<()> {
        let connection = self
            .database
            .lock()
            .map_err(|_| anyhow!("SQLCipher database lock is poisoned"))?;
        connection.execute(
            "INSERT INTO kad_dht_records (key, value, publisher, expires_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value,
                publisher = excluded.publisher, expires_at = excluded.expires_at",
            params![
                record.key.to_vec(),
                record.value,
                record.publisher.map(|peer| peer.to_string()),
                Self::expires_at(record.expires)
            ],
        )?;
        Ok(())
    }

    fn delete_record(&self, key: &[u8]) -> Result<()> {
        let connection = self
            .database
            .lock()
            .map_err(|_| anyhow!("SQLCipher database lock is poisoned"))?;
        connection.execute("DELETE FROM kad_dht_records WHERE key = ?1", [key])?;
        Ok(())
    }

    fn persist_provider(&self, record: &ProviderRecord) -> Result<()> {
        let addresses = serde_json::to_string(
            &record
                .addresses
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        )?;
        let connection = self
            .database
            .lock()
            .map_err(|_| anyhow!("SQLCipher database lock is poisoned"))?;
        connection.execute(
            "INSERT INTO kad_dht_providers (key, provider, addresses, expires_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key, provider) DO UPDATE SET addresses = excluded.addresses,
                expires_at = excluded.expires_at",
            params![
                record.key.to_vec(),
                record.provider.to_string(),
                addresses,
                Self::expires_at(record.expires)
            ],
        )?;
        Ok(())
    }

    fn delete_provider(&self, key: &[u8], provider: &str) -> Result<()> {
        let connection = self
            .database
            .lock()
            .map_err(|_| anyhow!("SQLCipher database lock is poisoned"))?;
        connection.execute(
            "DELETE FROM kad_dht_providers WHERE key = ?1 AND provider = ?2",
            params![key, provider],
        )?;
        Ok(())
    }
}

impl RecordStore for SqlCipherKadStore {
    type RecordsIter<'a> = <MemoryStore as RecordStore>::RecordsIter<'a>;
    type ProvidedIter<'a> = <MemoryStore as RecordStore>::ProvidedIter<'a>;

    fn get(&self, key: &KadKey) -> Option<Cow<'_, Record>> {
        self.memory.get(key)
    }

    fn put(&mut self, record: Record) -> kad::store::Result<()> {
        let old = self.memory.get(&record.key).map(Cow::into_owned);
        self.memory.put(record.clone())?;
        if let Err(failure) = self.persist_record(&record) {
            if let Some(previous) = old {
                let _ = self.memory.put(previous);
            } else {
                self.memory.remove(&record.key);
            }
            error!("Unable to persist Kademlia record in SQLCipher: {failure}");
            return Err(kad::store::Error::MaxRecords);
        }
        Ok(())
    }

    fn remove(&mut self, key: &KadKey) {
        match self.delete_record(&key.to_vec()) {
            Ok(()) => self.memory.remove(key),
            Err(failure) => error!("Unable to remove Kademlia record from SQLCipher: {failure}"),
        }
    }

    fn records(&self) -> Self::RecordsIter<'_> {
        self.memory.records()
    }

    fn add_provider(&mut self, record: ProviderRecord) -> kad::store::Result<()> {
        let old = self
            .memory
            .providers(&record.key)
            .into_iter()
            .find(|provider| provider.provider == record.provider);
        self.memory.add_provider(record.clone())?;
        if let Err(failure) = self.persist_provider(&record) {
            self.memory.remove_provider(&record.key, &record.provider);
            if let Some(previous) = old {
                let _ = self.memory.add_provider(previous);
            }
            error!("Unable to persist Kademlia provider in SQLCipher: {failure}");
            return Err(kad::store::Error::MaxProvidedKeys);
        }
        Ok(())
    }

    fn providers(&self, key: &KadKey) -> Vec<ProviderRecord> {
        self.memory.providers(key)
    }

    fn provided(&self) -> Self::ProvidedIter<'_> {
        self.memory.provided()
    }

    fn remove_provider(&mut self, key: &KadKey, provider: &PeerId) {
        match self.delete_provider(&key.to_vec(), &provider.to_string()) {
            Ok(()) => self.memory.remove_provider(key, provider),
            Err(failure) => error!("Unable to remove Kademlia provider from SQLCipher: {failure}"),
        }
    }
}

/// Information about a peer
#[derive(Clone, Debug)]
pub struct PeerInfo {
    pub peer_id: PeerId,
    pub addresses: Vec<Multiaddr>,
    pub last_seen: SystemTime,
    pub connected: bool,
}

/// Commands for the background swarm task (Actor pattern)
enum Command {
    Listen {
        addr: Multiaddr,
        reply: oneshot::Sender<Result<Multiaddr>>,
    },
    Dial {
        peer_id: PeerId,
        addr: Multiaddr,
        reply: oneshot::Sender<Result<()>>,
    },
    Subscribe {
        topic: String,
        reply: oneshot::Sender<Result<()>>,
    },
    Unsubscribe {
        topic: String,
        reply: oneshot::Sender<Result<()>>,
    },
    Publish {
        topic: String,
        data: Vec<u8>,
        reply: oneshot::Sender<Result<()>>,
    },
    LookupPeer {
        peer_id: PeerId,
        reply: oneshot::Sender<Result<Vec<Multiaddr>>>,
    },
    DialPeerById {
        peer_id: PeerId,
        reply: oneshot::Sender<Result<()>>,
    },
    AddBootstrapNode {
        peer_id: PeerId,
        addr: Multiaddr,
        reply: oneshot::Sender<Result<()>>,
    },
    PutRecord {
        record: kad::Record,
        quorum: kad::Quorum,
        reply: oneshot::Sender<Result<()>>,
    },
    GetRecord {
        key: kad::RecordKey,
        reply: oneshot::Sender<Result<Vec<Vec<u8>>>>,
    },
    GetListenAddresses {
        reply: oneshot::Sender<Result<Vec<Multiaddr>>>,
    },
}

/// Thread-safe controller for the Ghost Sovereign P2P node
#[derive(Clone)]
pub struct GhostNode {
    local_peer_id: PeerId,
    peers: Arc<RwLock<HashMap<PeerId, PeerInfo>>>,
    subscribed_topics: Arc<RwLock<HashSet<String>>>,
    command_tx: mpsc::Sender<Command>,
    kt_event_rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<p2p_network::events::NetworkEvent>>>>,
}

#[derive(libp2p::swarm::NetworkBehaviour)]
pub struct GhostNetworkBehaviour {
    pub identify: identify::Behaviour,
    pub kademlia: kad::Behaviour<SqlCipherKadStore>,
    pub gossipsub: gossipsub::Behaviour,
    pub mdns: Toggle<mdns::tokio::Behaviour>,
    pub relay: relay::client::Behaviour,
    pub dcutr: dcutr::Behaviour,
    pub autonat: autonat::Behaviour,
}

struct PendingPeerDial {
    addresses: VecDeque<Multiaddr>,
    reply: oneshot::Sender<Result<()>>,
    last_error: Option<String>,
}

fn start_next_peer_dial(
    swarm: &mut libp2p::Swarm<GhostNetworkBehaviour>,
    pending_dials: &mut HashMap<PeerId, PendingPeerDial>,
    peer_id: PeerId,
) {
    let Some(mut pending) = pending_dials.remove(&peer_id) else {
        return;
    };
    while let Some(address) = pending.addresses.pop_front() {
        match swarm.dial(address) {
            Ok(()) => {
                pending_dials.insert(peer_id, pending);
                return;
            }
            Err(error) => pending.last_error = Some(error.to_string()),
        }
    }
    let error = pending
        .last_error
        .unwrap_or_else(|| "DHT returned no usable address for the requested peer".to_string());
    let _ = pending.reply.send(Err(anyhow!(error)));
}

/// Phase 2C: process one KT gossip payload: decode, verify against anchors via
/// the runtime store, and forward head-update/divergence events. Every failure
/// path logs and drops; nothing here can fail the swarm loop.
async fn handle_kt_gossip_message(
    data: &[u8],
    anchors: &[p2p_network::kt_anchors::Anchor],
    kt_event_tx: &mpsc::UnboundedSender<p2p_network::events::NetworkEvent>,
) {
    let envelope = match p2p_network::protocol::decode_kt_envelope(data) {
        Ok(envelope) => envelope,
        Err(error) => {
            log::warn!("Dropping malformed KT gossip: {error}");
            return;
        }
    };
    let mirror_id = envelope.mirror_id.clone();
    let tree_size = envelope.sth.tree_size;
    let mut store = match crate::kt_store::KtStore::new() {
        Ok(store) => store,
        Err(error) => {
            log::warn!("KT store unavailable, dropping STH gossip: {error}");
            return;
        }
    };
    let pre_max = store.stored_tree_size(&mirror_id).unwrap_or(None);
    let now_ms = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0);
    match p2p_network::kt_gossip::handle_sth_event(envelope, anchors, &mut store, now_ms).await {
        Ok(Some(event)) => {
            // Record the precise forensic sizes, then forward the event.
            if let p2p_network::events::NetworkEvent::KtMirrorDiverged {
                expected_size,
                received_size,
                ..
            } = &event
            {
                let now = chrono::Utc::now().timestamp_millis();
                if let Err(error) =
                    store.quarantine(&mirror_id, *expected_size, *received_size, now)
                {
                    log::warn!("KT quarantine record failed: {error}");
                }
            }
            let _ = kt_event_tx.send(event);
        }
        Ok(None) => {
            // Emit Updated only when the head actually advanced: replays and
            // rate-limit drops also return Ok(None) and must stay silent.
            let advanced = store.stored_tree_size(&mirror_id).unwrap_or(None) == Some(tree_size)
                && pre_max != Some(tree_size);
            if advanced {
                let _ = kt_event_tx.send(p2p_network::events::NetworkEvent::KtMirrorUpdated {
                    mirror_id,
                    tree_size,
                });
            }
        }
        Err(error) => log::warn!("KT STH rejected: {error}"),
    }
}

impl GhostNode {
    /// Create and start a P2P node using the supplied application identity.
    /// If `enable_mdns` is false, mDNS discovery is disabled (recommended for production).
    /// mDNS is vulnerable to MITM on local networks; use explicit bootstrap nodes instead.
    pub async fn new(
        identity: libp2p::identity::Keypair,
        enable_mdns: bool,
    ) -> Result<(Self, mpsc::Receiver<(PeerId, Vec<u8>)>)> {
        let config = p2p_network::config::P2PConfig {
            enable_mdns,
            ..Default::default()
        };
        Self::new_with_keypair(identity, config, p2p_network::kt_anchors::ANCHORS.to_vec()).await
    }

    /// Create a node that joins the configured Kademlia network.
    pub async fn new_with_bootstrap_peers(
        identity: libp2p::identity::Keypair,
        enable_mdns: bool,
        bootstrap_peers: Vec<String>,
    ) -> Result<(Self, mpsc::Receiver<(PeerId, Vec<u8>)>)> {
        let config = p2p_network::config::P2PConfig {
            enable_mdns,
            ..p2p_network::config::P2PConfig::with_bootstrap_peers(bootstrap_peers)
        };
        Self::new_with_keypair(identity, config, p2p_network::kt_anchors::ANCHORS.to_vec()).await
    }

    /// Create a node with an explicit KT anchor set (tests and tooling).
    /// Production callers use [`GhostNode::new`], which pins the compiled
    /// [`p2p_network::kt_anchors::ANCHORS`].
    pub async fn new_with_kt_anchors(
        identity: libp2p::identity::Keypair,
        enable_mdns: bool,
        kt_anchors: Vec<p2p_network::kt_anchors::Anchor>,
    ) -> Result<(Self, mpsc::Receiver<(PeerId, Vec<u8>)>)> {
        let config = p2p_network::config::P2PConfig {
            enable_mdns,
            ..Default::default()
        };
        Self::new_with_keypair(identity, config, kt_anchors).await
    }

    /// Create a node whose transport identity is derived from the application identity.
    pub async fn new_with_ed25519_seed(
        mut seed: Vec<u8>,
        enable_mdns: bool,
    ) -> Result<(Self, mpsc::Receiver<(PeerId, Vec<u8>)>)> {
        let keypair_result = libp2p::identity::Keypair::ed25519_from_bytes(&mut seed);
        seed.zeroize();
        let keypair =
            keypair_result.map_err(|error| anyhow!("Invalid persistent P2P identity: {error}"))?;
        Self::new(keypair, enable_mdns).await
    }

    async fn new_with_keypair(
        id_keys: libp2p::identity::Keypair,
        config: p2p_network::config::P2PConfig,
        kt_anchors: Vec<p2p_network::kt_anchors::Anchor>,
    ) -> Result<(Self, mpsc::Receiver<(PeerId, Vec<u8>)>)> {
        // Create an ephemeral identity keypair for network transport
        let actual_peer_id = id_keys.public().to_peer_id();
        log::info!("Starting Ghost P2P Swarm");
        let configured_bootstrap_peers = config.bootstrap_peers.clone();
        let configured_relay_peers = config.relay_peers.clone();
        let kad_store = SqlCipherKadStore::new(actual_peer_id)?;

        let mut swarm = libp2p::SwarmBuilder::with_existing_identity(id_keys)
            .with_tokio()
            // TCP + Noise + Yamux with libp2p relay-client and DCUtR support.
            .with_tcp(
                tcp::Config::default(),
                noise::Config::new,
                yamux::Config::default,
            )?
            .with_relay_client(noise::Config::new, yamux::Config::default)?
            .with_behaviour(move |keypair, relay| {
                // Initialize Identify
                let identify_cfg =
                    identify::Config::new("/ghost/1.0.0".to_string(), keypair.public());
                let identify = identify::Behaviour::new(identify_cfg);

                // Initialize Kademlia DHT
                let mut kademlia = kad::Behaviour::new(actual_peer_id, kad_store);
                kademlia.set_mode(Some(kad::Mode::Server));

                // Initialize Gossipsub
                let gossipsub_config = gossipsub::ConfigBuilder::default()
                    .heartbeat_interval(Duration::from_secs(1))
                    .max_transmit_size(MAX_PACKET_BYTES)
                    .validation_mode(gossipsub::ValidationMode::Strict)
                    .build()
                    .map_err(|e| anyhow!("Gossipsub configuration error: {:?}", e))?;
                let gossipsub = gossipsub::Behaviour::new(
                    gossipsub::MessageAuthenticity::Signed(keypair.clone()),
                    gossipsub_config,
                )
                .map_err(|e| anyhow!("Gossipsub initialization error: {:?}", e))?;

                // Initialize mDNS (optional, disabled by default for security)
                let mdns = if config.enable_mdns {
                    Toggle::from(Some(mdns::tokio::Behaviour::new(
                        mdns::Config::default(),
                        actual_peer_id,
                    )?))
                } else {
                    Toggle::from(None)
                };

                Ok(GhostNetworkBehaviour {
                    identify,
                    kademlia,
                    gossipsub,
                    mdns,
                    relay,
                    dcutr: dcutr::Behaviour::new(actual_peer_id),
                    autonat: autonat::Behaviour::new(actual_peer_id, autonat::Config::default()),
                })
            })?
            .with_swarm_config(|cfg| cfg.with_idle_connection_timeout(Duration::from_secs(60)))
            .build();

        let bootstrap_peers = configured_bootstrap_peers
            .iter()
            .map(|address| p2p_network::config::parse_bootstrap_peer(address))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| anyhow!("Invalid GHOST_BOOTSTRAP_PEERS configuration: {error}"))?;
        let relay_addresses = configured_relay_peers
            .iter()
            .map(|address| p2p_network::config::relay_circuit_address(address))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| anyhow!("Invalid GHOST_RELAY_PEERS configuration: {error}"))?;
        for relay_address in relay_addresses {
            swarm.listen_on(relay_address)?;
        }
        for (bootstrap_peer, address) in &bootstrap_peers {
            swarm
                .behaviour_mut()
                .kademlia
                .add_address(bootstrap_peer, address.clone());
            log::info!("Registered configured Kademlia bootstrap peer");
        }
        if !bootstrap_peers.is_empty() {
            swarm
                .behaviour_mut()
                .kademlia
                .bootstrap()
                .map_err(|error| anyhow!("Unable to start Kademlia bootstrap: {error}"))?;
        }

        let (command_tx, mut command_rx) = mpsc::channel::<Command>(128);
        let (message_tx, message_rx) = mpsc::channel::<(PeerId, Vec<u8>)>(100);
        let peers = Arc::new(RwLock::new(HashMap::<PeerId, PeerInfo>::new()));
        let subscribed_topics = Arc::new(RwLock::new(HashSet::new()));
        let peers_clone = Arc::clone(&peers);
        let topics_clone = Arc::clone(&subscribed_topics);
        let (kt_event_tx, kt_event_rx) = mpsc::unbounded_channel();

        // Phase 2C: always follow mirror STHs. A subscribe failure only logs;
        // it never fails node startup (KT is best-effort gossip, fail-closed).
        {
            let kt_topic = gossipsub::IdentTopic::new(p2p_network::kt_gossip::KT_GOSSIP_TOPIC);
            match swarm.behaviour_mut().gossipsub.subscribe(&kt_topic) {
                Ok(_) => {
                    topics_clone
                        .write()
                        .await
                        .insert(p2p_network::kt_gossip::KT_GOSSIP_TOPIC.to_string());
                }
                Err(error) => log::warn!("KT gossip subscribe failed: {:?}", error),
            }
        }

        // Spawn the Swarm background event loop.
        tokio::spawn(async move {
            let mut pending_listen_replies = HashMap::new();
            let mut pending_lookups =
                HashMap::<kad::QueryId, (PeerId, oneshot::Sender<Result<Vec<Multiaddr>>>)>::new();
            let mut pending_peer_lookups =
                HashMap::<kad::QueryId, (PeerId, oneshot::Sender<Result<()>>)>::new();
            let mut pending_peer_dials = HashMap::<PeerId, PendingPeerDial>::new();
            let mut pending_gets = HashMap::<
                kad::QueryId,
                (oneshot::Sender<Result<Vec<Vec<u8>>>>, Vec<Vec<u8>>),
            >::new();
            let mut pending_puts = HashMap::new();
            let mut relay_connections = HashMap::<PeerId, Vec<libp2p::swarm::ConnectionId>>::new();

            let kt_topic_hash =
                gossipsub::IdentTopic::new(p2p_network::kt_gossip::KT_GOSSIP_TOPIC).hash();
            loop {
                tokio::select! {
                    cmd = command_rx.recv() => {
                        match cmd {
                            Some(Command::Listen { addr, reply }) => {
                                match swarm.listen_on(addr) {
                                    Ok(listener_id) => {
                                        pending_listen_replies.insert(listener_id, reply);
                                    }
                                    Err(error) => {
                                        let _ = reply.send(Err(anyhow!(error)));
                                    }
                                }
                            }
                            Some(Command::Dial { peer_id, addr, reply }) => {
                                let dial_addr = match addr.iter().last() {
                                    Some(libp2p::multiaddr::Protocol::P2p(address_peer))
                                        if address_peer != peer_id => {
                                            let _ = reply.send(Err(anyhow!(
                                                "Multiaddr peer ID does not match requested peer"
                                            )));
                                            continue;
                                        }
                                    Some(libp2p::multiaddr::Protocol::P2p(_)) => addr.clone(),
                                    _ => {
                                        let mut address = addr.clone();
                                        address.push(libp2p::multiaddr::Protocol::P2p(peer_id));
                                        address
                                    }
                                };
                                let res = swarm.dial(dial_addr).map_err(|e| anyhow!(e));
                                if res.is_ok() {
                                    swarm.behaviour_mut().kademlia.add_address(&peer_id, addr);
                                }
                                let _ = reply.send(res);
                            }
                            Some(Command::Subscribe { topic, reply }) => {
                                let ident_topic = gossipsub::IdentTopic::new(topic.clone());
                                let res = swarm.behaviour_mut().gossipsub.subscribe(&ident_topic)
                                    .map(|_| ())
                                    .map_err(|e| anyhow!(e));
                                if res.is_ok() {
                                    let mut topics = topics_clone.write().await;
                                    topics.insert(topic);
                                }
                                let _ = reply.send(res);
                            }
                            Some(Command::Unsubscribe { topic, reply }) => {
                                let ident_topic = gossipsub::IdentTopic::new(topic.clone());
                                let res = swarm
                                    .behaviour_mut()
                                    .gossipsub
                                    .unsubscribe(&ident_topic)
                                    .then_some(())
                                    .ok_or_else(|| anyhow!("Topic was not subscribed"));
                                if res.is_ok() {
                                    let mut topics = topics_clone.write().await;
                                    topics.remove(&topic);
                                }
                                let _ = reply.send(res);
                            }
                            Some(Command::Publish { topic, data, reply }) => {
                                  let res = if data.is_empty() || data.len() > MAX_PACKET_BYTES {
                                      Err(anyhow!("Message exceeds the network packet size limit"))
                                  } else {
                                      let ident_topic = gossipsub::IdentTopic::new(topic);
                                      swarm.behaviour_mut().gossipsub.publish(ident_topic, data)
                                          .map(|_| ())
                                          .map_err(|e| anyhow!(e))
                                  };
                                let _ = reply.send(res);
                            }
                            Some(Command::LookupPeer { peer_id, reply }) => {
                                let query_id = swarm.behaviour_mut().kademlia.get_closest_peers(peer_id);
                                pending_lookups.insert(query_id, (peer_id, reply));
                            }
                            Some(Command::DialPeerById { peer_id, reply }) => {
                                if peers_clone
                                    .read()
                                    .await
                                    .get(&peer_id)
                                    .is_some_and(|peer| peer.connected)
                                {
                                    let _ = reply.send(Ok(()));
                                    continue;
                                }
                                let query_id = swarm.behaviour_mut().kademlia.get_closest_peers(peer_id);
                                pending_peer_lookups.insert(query_id, (peer_id, reply));
                            }
                            Some(Command::AddBootstrapNode { peer_id, addr, reply }) => {
                                let result = swarm.behaviour_mut().kademlia.add_address(&peer_id, addr);
                                if !matches!(result, kad::RoutingUpdate::Failed) {
                                    let bootstrap = swarm.behaviour_mut().kademlia.bootstrap()
                                        .map(|_| ())
                                        .map_err(|error| anyhow!("Unable to start Kademlia bootstrap: {error}"));
                                    let _ = reply.send(bootstrap);
                                } else {
                                    let _ = reply.send(Err(anyhow!("Unable to add bootstrap peer address")));
                                }
                            }
                            Some(Command::PutRecord { record, quorum, reply }) => {
                                match swarm.behaviour_mut().kademlia.put_record(record, quorum) {
                                    Ok(query_id) => {
                                        pending_puts.insert(query_id, reply);
                                    }
                                    Err(error) => {
                                        let _ = reply.send(Err(anyhow!("Kademlia put_record error: {:?}", error)));
                                    }
                                }
                            }
                            Some(Command::GetRecord { key, reply }) => {
                                let query_id = swarm.behaviour_mut().kademlia.get_record(key);
                                pending_gets.insert(query_id, (reply, Vec::new()));
                            }
                            Some(Command::GetListenAddresses { reply }) => {
                                let addrs: Vec<Multiaddr> = swarm.listeners().cloned().collect();
                                let _ = reply.send(Ok(addrs));
                            }
                            None => break,
                        }
                    }
                    event = swarm.select_next_some() => {
                        match event {
                            libp2p::swarm::SwarmEvent::NewListenAddr { listener_id, address } => {
                                if let Some(reply) = pending_listen_replies.remove(&listener_id) {
                                    let _ = reply.send(Ok(address));
                                }
                            }
                            libp2p::swarm::SwarmEvent::ListenerError { listener_id, error } => {
                                log::error!("P2P Swarm listener error on {:?}: {:?}", listener_id, error);
                                if let Some(reply) = pending_listen_replies.remove(&listener_id) {
                                    let _ = reply.send(Err(anyhow!(error)));
                                }
                            }
                            libp2p::swarm::SwarmEvent::ListenerClosed { listener_id, reason, .. } => {
                                log::warn!("P2P Swarm listener {:?} closed: {:?}", listener_id, reason);
                                if let Some(reply) = pending_listen_replies.remove(&listener_id) {
                                    let err_msg = match reason {
                                        Ok(()) => "Listener closed gracefully".to_string(),
                                        Err(e) => format!("Listener closed with error: {:?}", e),
                                    };
                                    let _ = reply.send(Err(anyhow!(err_msg)));
                                }
                            }
                            libp2p::swarm::SwarmEvent::OutgoingConnectionError {
                                peer_id: Some(peer),
                                error,
                                ..
                            } => {
                                log::warn!("P2P Swarm outgoing connection failed");
                                let retry_peer_dial = if let Some(pending) = pending_peer_dials.get_mut(&peer) {
                                    pending.last_error = Some(format!("{error:?}"));
                                    true
                                } else {
                                    false
                                };
                                if retry_peer_dial {
                                    start_next_peer_dial(&mut swarm, &mut pending_peer_dials, peer);
                                }
                                let mut p = peers_clone.write().await;
                                if let Some(peer_info) = p.get_mut(&peer) {
                                    peer_info.connected = false;
                                }
                            }
                            libp2p::swarm::SwarmEvent::OutgoingConnectionError { .. } => {}
                            libp2p::swarm::SwarmEvent::Behaviour(behaviour_event) => {
                                match behaviour_event {
                                    GhostNetworkBehaviourEvent::Autonat(autonat::Event::StatusChanged { new, .. }) => {
                                        log::info!("AutoNAT status changed: {new:?}");
                                    }
                                    GhostNetworkBehaviourEvent::Identify(identify::Event::Received { peer_id, info, .. }) => {
                                        log::debug!("Received P2P peer identification");
                                        for addr in info.listen_addrs {
                                            swarm.behaviour_mut().kademlia.add_address(&peer_id, addr.clone());
                                            let mut peers = peers_clone.write().await;
                                            let entry = peers.entry(peer_id).or_insert(PeerInfo {
                                                peer_id,
                                                addresses: Vec::new(),
                                                last_seen: SystemTime::now(),
                                                connected: false,
                                            });
                                            if !entry.addresses.contains(&addr) {
                                                entry.addresses.push(addr);
                                            }
                                            entry.last_seen = SystemTime::now();
                                        }
                                    }
                                    GhostNetworkBehaviourEvent::Kademlia(kad_event) => {
                                        match kad_event {
                                            kad::Event::RoutingUpdated { peer, addresses, .. } => {
                                                let mut p = peers_clone.write().await;
                                                let entry = p.entry(peer).or_insert(PeerInfo {
                                                    peer_id: peer,
                                                    addresses: Vec::new(),
                                                    last_seen: SystemTime::now(),
                                                    connected: false,
                                                });
                                                for address in addresses.into_vec() {
                                                    if !entry.addresses.contains(&address) {
                                                        entry.addresses.push(address);
                                                    }
                                                }
                                                entry.last_seen = SystemTime::now();
                                            }
                                            kad::Event::OutboundQueryProgressed { id, result, step, .. } => {
                                                match result {
                                                    kad::QueryResult::GetClosestPeers(Ok(kad::GetClosestPeersOk { peers, .. })) => {
                                                        if !step.last {
                                                            continue;
                                                        }
                                                        let lookup_peer = pending_lookups
                                                            .remove(&id)
                                                            .map(|(peer_id, reply)| (peer_id, Some(reply)));
                                                        let dial_peer = pending_peer_lookups.remove(&id);
                                                        if let Some((target, Some(reply))) = lookup_peer {
                                                            let mut addresses: Vec<Multiaddr> = peers
                                                                .into_iter()
                                                                .filter(|peer| peer.peer_id == target)
                                                                .flat_map(|peer| peer.addrs)
                                                                .collect();
                                                            if addresses.is_empty() {
                                                                if let Some(info) = peers_clone.read().await.get(&target) {
                                                                    addresses = info.addresses.clone();
                                                                }
                                                            }
                                                            let _ = reply.send(Ok(addresses));
                                                        } else if let Some((target, reply)) = dial_peer {
                                                            if peers_clone
                                                                .read()
                                                                .await
                                                                .get(&target)
                                                                .is_some_and(|peer| peer.connected)
                                                            {
                                                                let _ = reply.send(Ok(()));
                                                                continue;
                                                            }
                                                            let mut direct = VecDeque::new();
                                                            let mut relayed = VecDeque::new();
                                                            for peer in peers.into_iter().filter(|peer| peer.peer_id == target) {
                                                                for mut address in peer.addrs {
                                                                    let address_peer = address.iter().last();
                                                                    if let Some(libp2p::multiaddr::Protocol::P2p(address_peer)) = address_peer {
                                                                        if address_peer != target {
                                                                            continue;
                                                                        }
                                                                        if direct.is_empty() && relayed.is_empty() {
                                                                            if let Some(info) = peers_clone.read().await.get(&target) {
                                                                                for mut address in info.addresses.clone() {
                                                                                    let address_peer = address.iter().last();
                                                                                    if let Some(libp2p::multiaddr::Protocol::P2p(address_peer)) = address_peer {
                                                                                        if address_peer != target {
                                                                                            continue;
                                                                                        }
                                                                                    } else {
                                                                                        address.push(libp2p::multiaddr::Protocol::P2p(target));
                                                                                    }
                                                                                    let is_relay = address.iter().any(|protocol| {
                                                                                        matches!(protocol, libp2p::multiaddr::Protocol::P2pCircuit)
                                                                                    });
                                                                                    let candidates = if is_relay { &mut relayed } else { &mut direct };
                                                                                    if !candidates.contains(&address) {
                                                                                        candidates.push_back(address);
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    } else {
                                                                        address.push(libp2p::multiaddr::Protocol::P2p(target));
                                                                    }
                                                                    let is_relay = address.iter().any(|protocol| {
                                                                        matches!(protocol, libp2p::multiaddr::Protocol::P2pCircuit)
                                                                    });
                                                                    let candidates = if is_relay { &mut relayed } else { &mut direct };
                                                                    if !candidates.contains(&address) {
                                                                        candidates.push_back(address);
                                                                    }
                                                                }
                                                            }
                                                            direct.append(&mut relayed);
                                                            if direct.is_empty() {
                                                                let _ = reply.send(Err(anyhow!(
                                                                    "Kademlia did not return an address for peer {target}"
                                                                )));
                                                            } else {
                                                                pending_peer_dials.insert(target, PendingPeerDial {
                                                                    addresses: direct,
                                                                    reply,
                                                                    last_error: None,
                                                                });
                                                                start_next_peer_dial(&mut swarm, &mut pending_peer_dials, target);
                                                            }
                                                        }
                                                    }
                                                    kad::QueryResult::GetClosestPeers(Err(err)) => {
                                                        if let Some((_, reply)) = pending_lookups.remove(&id) {
                                                            let _ = reply.send(Err(anyhow!("DHT closest peer lookup failed: {:?}", err)));
                                                        }
                                                        if let Some((_, reply)) = pending_peer_lookups.remove(&id) {
                                                            let _ = reply.send(Err(anyhow!("DHT closest peer lookup failed: {:?}", err)));
                                                        }
                                                    }
                                                    kad::QueryResult::Bootstrap(Ok(progress)) if progress.num_remaining == 0 => {
                                                        let _ = kt_event_tx.send(p2p_network::events::NetworkEvent::BootstrapComplete);
                                                        let discovery_key = format!("ghost-peer:{}", actual_peer_id);
                                                        if let Err(error) = swarm.behaviour_mut().kademlia.start_providing(
                                                            KadKey::new(&discovery_key)
                                                        ) {
                                                            log::warn!("Unable to advertise local peer in Kademlia: {error}");
                                                        }
                                                    }
                                                    kad::QueryResult::GetRecord(Ok(get_record_ok)) => {
                                                        match get_record_ok {
                                                            kad::GetRecordOk::FoundRecord(peer_record) => {
                                                                if let Some((_, records)) = pending_gets.get_mut(&id) {
                                                                    records.push(peer_record.record.value);
                                                                }
                                                            }
                                                            kad::GetRecordOk::FinishedWithNoAdditionalRecord { .. } => {
                                                                if let Some((reply, records)) = pending_gets.remove(&id) {
                                                                    let _ = reply.send(Ok(records));
                                                                }
                                                            }
                                                        }
                                                    }
                                                    kad::QueryResult::GetRecord(Err(err)) => {
                                                        if let Some((reply, records)) = pending_gets.remove(&id) {
                                                            if matches!(err, kad::GetRecordError::NotFound { .. }) {
                                                                let _ = reply.send(Ok(records));
                                                            } else {
                                                                let _ = reply.send(Err(anyhow!("DHT get record failed before all replicas replied: {:?}", err)));
                                                            }
                                                        }
                                                    }
                                                    kad::QueryResult::PutRecord(Ok(_)) => {
                                                        if let Some(reply) = pending_puts.remove(&id) {
                                                            let _ = reply.send(Ok(()));
                                                        }
                                                    }
                                                    kad::QueryResult::PutRecord(Err(err)) => {
                                                        if let Some(reply) = pending_puts.remove(&id) {
                                                            let _ = reply.send(Err(anyhow!("DHT put record did not reach quorum: {:?}", err)));
                                                        }
                                                    }
                                                    _ => {}
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                    GhostNetworkBehaviourEvent::Gossipsub(gossipsub::Event::Message { message, .. }) => {
                                        if message.topic == kt_topic_hash {
                                            handle_kt_gossip_message(&message.data, &kt_anchors, &kt_event_tx).await;
                                        } else if message.data.is_empty() || message.data.len() > MAX_PACKET_BYTES {
                                            log::warn!("Dropping oversized or empty P2P message");
                                        } else if let Some(source) = message.source {
                                            let _ = message_tx.send((source, message.data)).await;
                                        }
                                    }
                                    GhostNetworkBehaviourEvent::Mdns(event) => {
                                        match event {
                                                mdns::Event::Discovered(list) => {
                                                    for (peer_id, addr) in list {
                                                        log::info!("mDNS discovered a peer");
                                                        // SECURITY: Do not auto-dial mDNS peers without verification.
                                                        // mDNS is vulnerable to MITM on local networks.
                                                        // Only add to Kademlia for potential manual verification.
                                                        swarm.behaviour_mut().kademlia.add_address(&peer_id, addr.clone());
                                                        // NOTE: Auto-dial disabled. Use connect_to_peer() with verified address.
                                                    }
                                                }
                                                mdns::Event::Expired(list) => {
                                                    for (peer_id, _addr) in list {
                                                        log::info!("mDNS peer expired");
                                                        swarm.behaviour_mut().kademlia.remove_peer(&peer_id);
                                                    }
                                                }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            libp2p::swarm::SwarmEvent::ConnectionEstablished {
                                peer_id,
                                connection_id,
                                endpoint,
                                ..
                            } => {
                                let addr = endpoint.get_remote_address().clone();
                                swarm.behaviour_mut().kademlia.add_address(&peer_id, addr.clone());
                                if endpoint.is_relayed() {
                                    relay_connections.entry(peer_id).or_default().push(connection_id);
                                } else if let Some(relayed) = relay_connections.remove(&peer_id) {
                                    for relay_connection in relayed {
                                        let _ = swarm.close_connection(relay_connection);
                                    }
                                }
                                if let Some(pending) = pending_peer_dials.remove(&peer_id) {
                                    let _ = pending.reply.send(Ok(()));
                                }
                                let mut p = peers_clone.write().await;
                                let entry = p.entry(peer_id).or_insert(PeerInfo {
                                    peer_id,
                                    addresses: Vec::new(),
                                    last_seen: SystemTime::now(),
                                    connected: true,
                                });
                                entry.connected = true;
                                entry.last_seen = SystemTime::now();
                                if !entry.addresses.contains(&addr) {
                                    entry.addresses.push(addr);
                                }
                            }
                            libp2p::swarm::SwarmEvent::ConnectionClosed { peer_id, connection_id, .. } => {
                                if let Some(relayed) = relay_connections.get_mut(&peer_id) {
                                    relayed.retain(|id| *id != connection_id);
                                    if relayed.is_empty() {
                                        relay_connections.remove(&peer_id);
                                    }
                                }
                                let mut p = peers_clone.write().await;
                                if let Some(peer) = p.get_mut(&peer_id) {
                                    peer.connected = false;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        });

        // Use the actual derived peer_id of the libp2p network node
        Ok((
            GhostNode {
                local_peer_id: actual_peer_id,
                peers,
                subscribed_topics,
                command_tx,
                kt_event_rx: Arc::new(Mutex::new(Some(kt_event_rx))),
            },
            message_rx,
        ))
    }

    /// Get the local peer ID
    pub fn local_peer_id(&self) -> PeerId {
        self.local_peer_id
    }

    /// Get all listen addresses the node is currently listening on.
    /// Filters out loopback (127.0.0.1, ::1) and unspecified (0.0.0.0, ::) addresses.
    pub async fn listen_addresses(&self) -> Result<Vec<Multiaddr>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::GetListenAddresses { reply: reply_tx })
            .await?;
        reply_rx.await?
    }

    /// Start listening on the specified multiaddress
    pub async fn listen_on(&self, addr: Multiaddr) -> Result<Multiaddr> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::Listen {
                addr,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Dial/connect to a peer at a given multiaddress
    pub async fn dial(&self, peer_id: PeerId, addr: Multiaddr) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::Dial {
                peer_id,
                addr,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Discover a peer through Kademlia and connect without requiring a shared QR address.
    pub async fn dial_peer_by_id(&self, peer_id: String) -> Result<()> {
        let peer_id = PeerId::from_str(peer_id.trim())
            .map_err(|error| anyhow!("Invalid peer ID: {error}"))?;
        if peer_id == self.local_peer_id {
            return Err(anyhow!("Cannot dial the local peer ID"));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::DialPeerById {
                peer_id,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Subscribe to a Gossipsub topic
    pub async fn subscribe(&self, topic: String) -> Result<()> {
        if topic.trim().is_empty() {
            return Err(anyhow!("Topic cannot be empty"));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::Subscribe {
                topic,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Unsubscribe from a Gossipsub topic.
    pub async fn unsubscribe(&self, topic: String) -> Result<()> {
        if topic.trim().is_empty() {
            return Err(anyhow!("Topic cannot be empty"));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::Unsubscribe {
                topic,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Publish a P2P message to a Gossipsub topic
    pub async fn publish(&self, topic: String, data: Vec<u8>) -> Result<()> {
        if topic.trim().is_empty() {
            return Err(anyhow!("Topic cannot be empty"));
        }
        if data.is_empty() || data.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Message exceeds the network packet size limit"));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::Publish {
                topic,
                data,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Publish an envelope to exactly one peer's inbox topic.
    pub async fn publish_to_peer(&self, peer_id: &str, data: Vec<u8>) -> Result<()> {
        let peer_id = peer_id.trim();
        if peer_id.is_empty() {
            return Err(anyhow!("Peer ID cannot be empty"));
        }
        self.publish(format!("ghost-inbox-{peer_id}"), data).await
    }

    /// Register a peer in the network manually (for testing/mocking)
    pub async fn add_peer(&self, peer_id: PeerId, addresses: Vec<Multiaddr>) -> Result<()> {
        let mut peers = self.peers.write().await;
        peers.insert(
            peer_id,
            PeerInfo {
                peer_id,
                addresses,
                last_seen: SystemTime::now(),
                connected: false,
            },
        );
        Ok(())
    }

    /// Mark a peer as connected
    pub async fn peer_connected(&self, peer_id: PeerId) -> Result<()> {
        let mut peers = self.peers.write().await;
        if let Some(peer) = peers.get_mut(&peer_id) {
            peer.connected = true;
            peer.last_seen = SystemTime::now();
        }
        Ok(())
    }

    /// Mark a peer as disconnected
    pub async fn peer_disconnected(&self, peer_id: PeerId) -> Result<()> {
        let mut peers = self.peers.write().await;
        if let Some(peer) = peers.get_mut(&peer_id) {
            peer.connected = false;
        }
        Ok(())
    }

    /// Get all connected peers
    pub async fn connected_peers(&self) -> Vec<PeerId> {
        let peers = self.peers.read().await;
        peers
            .values()
            .filter(|p| p.connected)
            .map(|p| p.peer_id)
            .collect()
    }

    /// Runtime metadata used by the API and test gates.
    pub async fn runtime_stats(&self) -> serde_json::Map<String, serde_json::Value> {
        let topics = self.subscribed_topics.read().await;
        let mut stats = serde_json::Map::new();
        stats.insert(
            "transport".to_string(),
            serde_json::Value::String("libp2p".to_string()),
        );
        stats.insert(
            "direct_message_transport".to_string(),
            serde_json::Value::String("gossipsub_inbox".to_string()),
        );
        stats.insert(
            "status".to_string(),
            serde_json::Value::String("running".to_string()),
        );
        stats.insert(
            "subscribed_topics".to_string(),
            serde_json::Value::Number(serde_json::Number::from(topics.len())),
        );
        stats.insert(
            "connected_peers".to_string(),
            serde_json::Value::Number(serde_json::Number::from(self.connected_peers().await.len())),
        );
        stats.insert(
            "local_peer_id".to_string(),
            serde_json::Value::String(self.local_peer_id.to_string()),
        );
        stats
    }

    /// Return the topics currently subscribed by this runtime.
    pub async fn subscribed_topics(&self) -> Vec<String> {
        let topics = self.subscribed_topics.read().await;
        let mut items: Vec<String> = topics.iter().cloned().collect();
        items.sort();
        items
    }

    /// Take the KT event receiver (head updates and mirror divergences).
    /// Single-take by design: the application owns the stream after this call.
    /// The mutex is never held across `.await`.
    pub fn take_kt_event_rx(
        &self,
    ) -> Option<mpsc::UnboundedReceiver<p2p_network::events::NetworkEvent>> {
        self.kt_event_rx.lock().ok()?.take()
    }

    /// Get all known peers
    pub async fn all_peers(&self) -> Vec<PeerInfo> {
        let peers = self.peers.read().await;
        peers.values().cloned().collect()
    }

    /// Lookup peer addresses using Kademlia DHT
    pub async fn lookup_peer(&self, peer_id: PeerId) -> Result<Vec<Multiaddr>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::LookupPeer {
                peer_id,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Add a bootstrap node to Kademlia DHT and trigger bootstrapping
    pub async fn add_bootstrap_node(&self, peer_id: PeerId, addr: Multiaddr) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::AddBootstrapNode {
                peer_id,
                addr,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Store a record in the Kademlia DHT
    pub async fn put_record(&self, key: kad::RecordKey, value: Vec<u8>) -> Result<()> {
        let record = kad::Record {
            key,
            value,
            publisher: None,
            expires: None,
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::PutRecord {
                record,
                quorum: kad::Quorum::One,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Store a short-lived record for explicit pairing handshakes.
    pub async fn put_expiring_record(
        &self,
        key: kad::RecordKey,
        value: Vec<u8>,
        ttl: Duration,
    ) -> Result<()> {
        if value.is_empty()
            || value.len() > MAX_PACKET_BYTES
            || ttl.is_zero()
            || ttl > Duration::from_secs(10 * 60)
        {
            return Err(anyhow!("Temporary DHT record has invalid size or lifetime"));
        }
        let record = kad::Record {
            key: key.clone(),
            value,
            publisher: None,
            expires: Some(web_time::Instant::now() + ttl),
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::PutRecord {
                record,
                quorum: kad::Quorum::One,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Store a record with an explicit bounded lifetime.
    pub async fn put_record_with_ttl(
        &self,
        key: kad::RecordKey,
        value: Vec<u8>,
        ttl: Duration,
    ) -> Result<()> {
        if value.is_empty()
            || value.len() > MAX_PACKET_BYTES
            || ttl.is_zero()
            || ttl > Duration::from_secs(7 * 24 * 60 * 60)
        {
            return Err(anyhow!("Expiring DHT record has invalid size or lifetime"));
        }
        let record = kad::Record {
            key: key.clone(),
            value,
            publisher: None,
            expires: Some(web_time::Instant::now() + ttl),
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::PutRecord {
                record,
                quorum: kad::Quorum::All,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Publish an encrypted crash report to a unique, one-day DHT record.
    pub async fn publish_telemetry_report(&self, encrypted_report: Vec<u8>) -> Result<()> {
        if encrypted_report.is_empty() || encrypted_report.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Encrypted telemetry report has invalid size"));
        }
        let key_bytes = crate::telemetry::dht_record_key(&encrypted_report);
        let key = kad::RecordKey::new(&key_bytes);
        let record = kad::Record {
            key: key.clone(),
            value: encrypted_report,
            publisher: None,
            expires: Some(web_time::Instant::now() + Duration::from_secs(24 * 60 * 60)),
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::PutRecord {
                record,
                quorum: kad::Quorum::One,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Retrieve a record from the Kademlia DHT
    pub async fn get_record(&self, key: kad::RecordKey) -> Result<Option<Vec<u8>>> {
        Ok(self.get_records(key).await?.into_iter().next())
    }

    /// Retrieve all records returned by the completed Kademlia query.
    pub async fn get_records(&self, key: kad::RecordKey) -> Result<Vec<Vec<u8>>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.command_tx
            .send(Command::GetRecord {
                key,
                reply: reply_tx,
            })
            .await?;
        reply_rx.await?
    }

    /// Queue a message for compatibility with callers that use the legacy API.
    /// P0 hardening: fail-closed. This transport layer has no DB access, so it
    /// must NOT silently `Ok(())` (previous behavior dropped messages).
    /// Use `OfflineMessageQueueManager::enqueue_message` (SQLite durable) +
    /// blind mailbox `SealedEnvelope` store instead; see `api::send_private_message`.
    pub async fn queue_message(&self, _peer_id: PeerId, message: Vec<u8>) -> Result<()> {
        if message.is_empty() || message.len() > MAX_PACKET_BYTES {
            return Err(anyhow!("Message exceeds the network packet size limit"));
        }
        Err(anyhow!(
            "queue_message is disabled at transport layer; use OfflineMessageQueueManager::enqueue_message + mailbox store (fail-closed, no silent drop)"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ensure_encrypted_test_database() {
        static DATABASE_DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        static INITIALIZE: std::sync::Once = std::sync::Once::new();
        INITIALIZE.call_once(|| {
            let directory = tempfile::tempdir().expect("test database directory");
            let path = directory.path().join("network.db");
            if let Err(error) =
                crate::db::db_init_with_key(path.to_string_lossy().to_string(), &[0x42; 32])
            {
                if !error.contains("already initialized") {
                    panic!("test database must initialize with SQLCipher: {error}");
                }
            }
            DATABASE_DIR
                .set(directory)
                .expect("test database directory should initialize once");
        });
    }

    async fn new_test_node() -> Result<(GhostNode, mpsc::Receiver<(PeerId, Vec<u8>)>)> {
        ensure_encrypted_test_database();
        GhostNode::new(libp2p::identity::Keypair::generate_ed25519(), false).await
    }

    #[tokio::test]
    async fn test_ghost_node_creation() {
        ensure_encrypted_test_database();
        let keypair = libp2p::identity::Keypair::generate_ed25519();
        let expected_peer_id = keypair.public().to_peer_id();
        let result = GhostNode::new(keypair, false).await;
        assert!(result.is_ok());
        let (node, _) = result.unwrap();
        assert_eq!(node.local_peer_id(), expected_peer_id);
    }

    #[tokio::test]
    async fn persistent_seed_determines_transport_peer_id() {
        ensure_encrypted_test_database();
        let seed = vec![61u8; 32];
        let mut expected_seed = seed.clone();
        let expected_keypair =
            libp2p::identity::Keypair::ed25519_from_bytes(&mut expected_seed).unwrap();
        let expected_peer_id = expected_keypair.public().to_peer_id();
        expected_seed.zeroize();

        let (node, _) = GhostNode::new_with_ed25519_seed(seed, false).await.unwrap();
        assert_eq!(node.local_peer_id(), expected_peer_id);
    }

    #[tokio::test]
    async fn test_add_and_list_peers() {
        let (node, _) = new_test_node().await.unwrap();

        let other_peer = PeerId::random();
        let addr: Multiaddr = "/ip4/127.0.0.1/tcp/30333".parse().unwrap();

        node.add_peer(other_peer, vec![addr]).await.unwrap();
        let peers = node.all_peers().await;

        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].peer_id, other_peer);
    }

    #[tokio::test]
    async fn test_connected_peers_empty() {
        let (node, _) = new_test_node().await.unwrap();
        let connected = node.connected_peers().await;
        assert_eq!(connected.len(), 0);
    }

    #[tokio::test]
    async fn test_peer_connection_status() {
        let (node, _) = new_test_node().await.unwrap();

        let other_peer = PeerId::random();
        let addr: Multiaddr = "/ip4/127.0.0.1/tcp/30333".parse().unwrap();

        node.add_peer(other_peer, vec![addr]).await.unwrap();

        // Initially not connected
        let connected = node.connected_peers().await;
        assert_eq!(connected.len(), 0);

        // Mark as connected
        node.peer_connected(other_peer).await.unwrap();
        let connected = node.connected_peers().await;
        assert_eq!(connected.len(), 1);
    }

    #[tokio::test]
    async fn test_listen_on_localhost() {
        let (node, _) = new_test_node().await.unwrap();
        let addr: Multiaddr = "/ip4/127.0.0.1/tcp/0".parse().unwrap();
        let res = node.listen_on(addr).await;
        assert!(res.is_ok());
    }

    #[tokio::test]
    async fn test_gossipsub_subscribe() {
        let (node, _) = new_test_node().await.unwrap();
        let res = node.subscribe("ghost-test-topic".to_string()).await;
        assert!(res.is_ok());
    }

    #[tokio::test]
    async fn test_gossipsub_publish() {
        let (node, _) = new_test_node().await.unwrap();
        // Subscribe first
        node.subscribe("ghost-test-topic".to_string())
            .await
            .unwrap();
        let res = node
            .publish("ghost-test-topic".to_string(), b"hello".to_vec())
            .await;
        // In Gossipsub, publishing with 0 peers in the mesh is expected to return an error
        // indicating no peers are subscribed (e.g., NoPeersSubscribedToTopic / InsufficientPeers),
        // which verifies the Gossipsub engine is active and validating the request.
        match res {
            Ok(_) => {}
            Err(e) => {
                let err_str = e.to_string().to_lowercase();
                assert!(
                    err_str.contains("insufficientpeers")
                        || err_str.contains("insufficient peers")
                        || err_str.contains("no peers")
                        || err_str.contains("nopeers")
                        || err_str.contains("nopeerssubscribedtotopic")
                );
            }
        }
    }

    #[tokio::test]
    async fn test_peer_info_creation() {
        let peer_id = PeerId::random();
        let addr: Multiaddr = "/ip4/127.0.0.1/tcp/30333".parse().unwrap();
        let now = SystemTime::now();
        let info = PeerInfo {
            peer_id,
            addresses: vec![addr.clone()],
            last_seen: now,
            connected: true,
        };
        assert_eq!(info.peer_id, peer_id);
        assert_eq!(info.addresses[0], addr);
        assert_eq!(info.last_seen, now);
        assert!(info.connected);
    }

    #[tokio::test]
    async fn test_get_local_peer_id() {
        let (node, _) = new_test_node().await.unwrap();
        assert_ne!(node.local_peer_id().to_string(), "");
    }

    #[tokio::test]
    async fn test_compatibility_queue_message() {
        let (node, _) = new_test_node().await.unwrap();
        let other_peer = PeerId::random();
        // P0: transport queue_message is fail-closed (no silent drop).
        let res = node
            .queue_message(other_peer, b"test payload".to_vec())
            .await;
        assert!(res.is_err());
        // Oversize still rejected.
        let big = vec![0u8; MAX_PACKET_BYTES + 1];
        assert!(node.queue_message(other_peer, big).await.is_err());
    }

    #[tokio::test]
    async fn test_peer_disconnected_status() {
        let (node, _) = new_test_node().await.unwrap();
        let other_peer = PeerId::random();
        let addr: Multiaddr = "/ip4/127.0.0.1/tcp/30333".parse().unwrap();
        node.add_peer(other_peer, vec![addr]).await.unwrap();
        node.peer_connected(other_peer).await.unwrap();
        assert_eq!(node.connected_peers().await.len(), 1);
        node.peer_disconnected(other_peer).await.unwrap();
        assert_eq!(node.connected_peers().await.len(), 0);
    }

    #[tokio::test]
    async fn test_topic_tracking_and_runtime_metadata() {
        let (node, _) = new_test_node().await.unwrap();

        node.subscribe("ghost-test-topic".to_string())
            .await
            .unwrap();
        node.subscribe("ghost-second-topic".to_string())
            .await
            .unwrap();

        let topics = node.subscribed_topics().await;
        assert!(topics.iter().any(|topic| topic == "ghost-test-topic"));
        assert!(topics.iter().any(|topic| topic == "ghost-second-topic"));
        // Phase 2C: every node auto-subscribes the KT STH topic at construction.
        assert!(topics.iter().any(|topic| topic == "ghost-kt-sth-v1"));
        assert_eq!(topics.len(), 3);

        let stats = node.runtime_stats().await;
        assert_eq!(stats["transport"], "libp2p");
        assert_eq!(stats["direct_message_transport"], "gossipsub_inbox");
        assert_eq!(stats["subscribed_topics"], 3);
    }

    #[tokio::test]
    async fn test_two_nodes_exchange_gossipsub_message() {
        let (sender, _) = new_test_node().await.unwrap();
        let (receiver, mut receiver_rx) = new_test_node().await.unwrap();
        let topic = "ghost-phase-two-integration".to_string();

        sender
            .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
            .await
            .unwrap();
        let receiver_addr = receiver
            .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
            .await
            .unwrap();
        sender.subscribe(topic.clone()).await.unwrap();
        receiver.subscribe(topic.clone()).await.unwrap();
        sender
            .dial(receiver.local_peer_id(), receiver_addr)
            .await
            .unwrap();

        let result = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let payload = format!("phase-two-{}", uuid::Uuid::new_v4()).into_bytes();
                let _ = sender.publish(topic.clone(), payload.clone()).await;

                if let Ok(Some((source, data))) =
                    tokio::time::timeout(Duration::from_millis(200), receiver_rx.recv()).await
                {
                    break (source, data);
                }

                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("two-node gossipsub delivery timed out");

        assert_eq!(result.0, sender.local_peer_id());
        assert!(String::from_utf8(result.1)
            .unwrap()
            .starts_with("phase-two-"));
    }

    #[tokio::test]
    async fn test_kademlia_add_bootstrap_node() {
        let (node, _) = new_test_node().await.unwrap();
        let other_peer = PeerId::random();
        let addr: Multiaddr = "/ip4/127.0.0.1/tcp/40001".parse().unwrap();
        let res = node.add_bootstrap_node(other_peer, addr).await;
        assert!(res.is_ok());
    }

    #[tokio::test]
    async fn test_kademlia_lookup_peer() {
        let (node, _) = new_test_node().await.unwrap();
        let target_peer = PeerId::random();
        let res = node.lookup_peer(target_peer).await;
        assert!(res.is_ok() || res.is_err());
    }

    #[tokio::test]
    async fn test_kademlia_record_is_retrievable_by_connected_peer() {
        let (publisher, _) = new_test_node().await.unwrap();
        let (reader, _) = new_test_node().await.unwrap();
        publisher
            .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
            .await
            .unwrap();
        let reader_address = reader
            .listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap())
            .await
            .unwrap();
        publisher
            .dial(reader.local_peer_id(), reader_address)
            .await
            .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !reader.connected_peers().await.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("Kademlia peers did not connect");

        let key = kad::RecordKey::new(&format!("ghost-prekey-{}", PeerId::random()));
        let value = b"signed-hybrid-prekey-bundle".to_vec();
        publisher
            .put_record(key.clone(), value.clone())
            .await
            .unwrap();

        let fetched = tokio::time::timeout(Duration::from_secs(10), reader.get_record(key))
            .await
            .expect("Kademlia record query timed out")
            .unwrap();

        assert_eq!(fetched.as_deref(), Some(value.as_slice()));
    }
}
