use p2p_network::{MessageEnvelope, NetworkEvent, P2PCommand, P2PConfig, P2PNode};
use std::error::Error;
use std::time::Duration;
use tokio::io::{self, AsyncBufReadExt, BufReader};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    // Initialize logging
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    println!("==================================================");
    println!("     Ghost Sovereign P2P Chat Node Example        ");
    println!("==================================================");

    // Get configuration from CLI or use defaults
    let args: Vec<String> = std::env::args().collect();
    let listen_addr = if args.len() > 1 {
        args[1].clone()
    } else {
        "/ip4/127.0.0.1/tcp/0".to_string()
    };

    let mut config = P2PConfig {
        listen_address: listen_addr,
        gossipsub_heartbeat: Duration::from_millis(500),
        ..Default::default()
    };

    // If a bootstrap address is provided as the second argument
    if args.len() > 2 {
        println!("Adding bootstrap peer: {}", args[2]);
        config.bootstrap_peers.push(args[2].clone());
    }

    // 1. Create the P2P node
    let (node, mut event_rx, command_tx) =
        P2PNode::new(config, libp2p::identity::Keypair::generate_ed25519())?;
    let local_peer_id = node.peer_id;
    println!("My PeerID: {}", local_peer_id);

    // 2. Spawn the background node runner
    tokio::spawn(async move {
        node.run().await;
    });

    // 3. Subscribe to the global chat topic
    let topic_name = "ghost-global-chat";
    command_tx.send(P2PCommand::Subscribe {
        topic: topic_name.to_string(),
    })?;
    println!("Subscribed to Gossipsub topic: '{}'", topic_name);

    println!("Chat node is running. Type your messages and press Enter to send.");
    println!("--------------------------------------------------");

    // 4. Spawn keyboard input reader task
    let command_tx_clone = command_tx.clone();
    let sender_id = local_peer_id.to_string();
    tokio::spawn(async move {
        let stdin = io::stdin();
        let mut reader = BufReader::new(stdin).lines();

        while let Ok(Some(line)) = reader.next_line().await {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }

            // Create a simple MessageEnvelope simulating double-ratchet/signatures
            let envelope = MessageEnvelope {
                message_id: uuid::Uuid::new_v4().to_string(),
                sender_id: sender_id.clone(),
                sequence_number: 0,
                previous_chain_length: 0,
                ephemeral_dh_pub: [0u8; 32],
                payload: line.as_bytes().to_vec(),
                signature: vec![0u8; 64],
            };

            if let Err(e) = command_tx_clone.send(P2PCommand::Publish {
                topic: "ghost-global-chat".to_string(),
                envelope,
            }) {
                eprintln!("Failed to send publish command: {:?}", e);
            }
        }
    });

    // 5. Read network events in the main thread
    while let Some(event) = event_rx.recv().await {
        match event {
            NetworkEvent::MessageReceived { topic, envelope } => {
                if let Ok(msg_text) = String::from_utf8(envelope.payload) {
                    println!("\n[{}] {}: {}", topic, envelope.sender_id, msg_text);
                }
            }
            NetworkEvent::PeerConnected { peer_id } => {
                println!("\n*** Peer connected: {} ***", peer_id);
            }
            NetworkEvent::PeerDisconnected { peer_id } => {
                println!("\n*** Peer disconnected: {} ***", peer_id);
            }
            NetworkEvent::PeerDiscovered { peer_id, addresses } => {
                println!("\n*** Peer discovered: {} at {:?} ***", peer_id, addresses);
            }
            NetworkEvent::BootstrapComplete => {
                println!("\n*** Kademlia bootstrap finished successfully ***");
            }
            NetworkEvent::KtMirrorDiverged {
                mirror_id,
                expected_size,
                received_size,
            } => {
                println!(
                    "\n*** KT mirror diverged: {:?} (expected {}, received {}) ***",
                    String::from_utf8_lossy(&mirror_id),
                    expected_size,
                    received_size
                );
            }
            NetworkEvent::KtMirrorUpdated {
                mirror_id,
                tree_size,
            } => {
                println!(
                    "\n*** KT mirror updated: {:?} at tree size {} ***",
                    String::from_utf8_lossy(&mirror_id),
                    tree_size
                );
            }
        }
    }

    Ok(())
}
