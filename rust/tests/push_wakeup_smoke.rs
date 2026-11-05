use base64::engine::Engine;
use std::env;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use ghost_sovereign_core::api::{get_push_tokens, register_push_token, send_push_notification};
use ghost_sovereign_core::db;

#[tokio::test]
async fn push_wakeup_smoke_registers_and_returns_ok() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db_path = dir.path().join("push_wakeup.db");
    db::db_init_with_key(db_path.to_string_lossy().to_string(), &[0x42; 32])
        .expect("encrypted db should initialize");

    let encrypted_key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([0x42u8; 48]);
    db::store_profile(
        "user-push-smoke".to_string(),
        "Smoke User".to_string(),
        "test-pin-hash".to_string(),
        "test-pin-salt".to_string(),
        false,
        "test-ed25519-public".to_string(),
        encrypted_key.clone(),
        "test-x25519-public".to_string(),
        encrypted_key,
        Some("test-kyber-public".to_string()),
        Some(vec![0x42u8; 48]),
        "device-fingerprint".to_string(),
    )
    .expect("smoke profile must exist before registering push tokens");

    let listener = TcpListener::bind("127.0.0.1:0").expect("local listener");
    let addr = listener.local_addr().expect("listener addr");
    let body = Arc::new(Mutex::new(String::new()));
    let body_clone = body.clone();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("listener accept");
        let mut request = String::new();
        let mut buffer = [0u8; 4096];
        let bytes = stream.read(&mut buffer).expect("read request");
        request.push_str(String::from_utf8_lossy(&buffer[..bytes]).as_ref());
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK");
        *body_clone.lock().unwrap() = request;
    });

    let old_fcm = env::var("FCM_SERVER_KEY").ok();
    let old_apns_team = env::var("APNS_TEAM_ID").ok();
    let old_apns_key = env::var("APNS_KEY_ID").ok();
    let old_apns_bundle = env::var("APNS_BUNDLE_ID").ok();
    let old_apns_key_pem = env::var("APNS_PRIVATE_KEY").ok();
    let old_apns_endpoint = env::var("GHOST_PUSH_APNS_ENDPOINT").ok();
    let old_fcm_endpoint = env::var("GHOST_PUSH_FCM_ENDPOINT").ok();

    env::set_var("FCM_SERVER_KEY", "test-fcm-server-key");
    env::set_var("APNS_TEAM_ID", "TEAM");
    env::set_var("APNS_KEY_ID", "KEY");
    env::set_var("APNS_BUNDLE_ID", "com.ghost.ghost-sovereign");
    env::set_var(
        "APNS_PRIVATE_KEY",
        "-----BEGIN PRIVATE KEY-----\nMIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg9YEs/vPDTIO1Z6re\nvX2yZvr3TpJFew9CmWlm/17gKKWhRANCAAT9qAFyzPuMRpEU+92Nsj8rU4fx7OPU\nDT9IHLt4jDNNLUSVTWOdOqC7oRS4Wy7kM0gLns+BxwNoIoxifKgjTwhp\n-----END PRIVATE KEY-----",
    );
    env::set_var(
        "GHOST_PUSH_APNS_ENDPOINT",
        format!("http://{addr}/3/device"),
    );
    env::set_var("GHOST_PUSH_FCM_ENDPOINT", format!("http://{addr}/fcm/send"));

    let result = async {
        register_push_token(
            "user-push-smoke".to_string(),
            "1234567890abcdef".repeat(4),
            "ios".to_string(),
        )
        .await
        .expect("registration should succeed");
        register_push_token(
            "user-push-smoke".to_string(),
            "1234567890abcdef".repeat(4),
            "ios".to_string(),
        )
        .await
        .expect("repeat registration should update the existing token");
        let tokens = get_push_tokens("user-push-smoke".to_string())
            .await
            .expect("registered token should be readable");
        assert_eq!(tokens.len(), 1);
        send_push_notification(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            "".to_string(),
            "message".to_string(),
            "".to_string(),
        )
        .await
    }
    .await;

    assert!(
        result.is_ok(),
        "smoke request should succeed with env-gated endpoint"
    );
    let request = body.lock().unwrap().clone();
    assert!(request.contains("POST") || request.contains("HTTP/1.1"));

    match old_fcm {
        Some(value) => env::set_var("FCM_SERVER_KEY", value),
        None => env::remove_var("FCM_SERVER_KEY"),
    }
    match old_apns_team {
        Some(value) => env::set_var("APNS_TEAM_ID", value),
        None => env::remove_var("APNS_TEAM_ID"),
    }
    match old_apns_key {
        Some(value) => env::set_var("APNS_KEY_ID", value),
        None => env::remove_var("APNS_KEY_ID"),
    }
    match old_apns_bundle {
        Some(value) => env::set_var("APNS_BUNDLE_ID", value),
        None => env::remove_var("APNS_BUNDLE_ID"),
    }
    match old_apns_key_pem {
        Some(value) => env::set_var("APNS_PRIVATE_KEY", value),
        None => env::remove_var("APNS_PRIVATE_KEY"),
    }
    match old_apns_endpoint {
        Some(value) => env::set_var("GHOST_PUSH_APNS_ENDPOINT", value),
        None => env::remove_var("GHOST_PUSH_APNS_ENDPOINT"),
    }
    match old_fcm_endpoint {
        Some(value) => env::set_var("GHOST_PUSH_FCM_ENDPOINT", value),
        None => env::remove_var("GHOST_PUSH_FCM_ENDPOINT"),
    }

    server.join().expect("server thread");
}
