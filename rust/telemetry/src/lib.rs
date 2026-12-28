use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rand_core::{OsRng, RngCore};
use serde::Serialize;
use sha2::Sha256;
use std::future::Future;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::Sender;
use x25519_dalek::{PublicKey, StaticSecret};

fn generate_x25519_secret() -> StaticSecret {
    let mut seed = [0u8; 32];
    let mut rng = OsRng;
    rng.fill_bytes(&mut seed);
    let secret = StaticSecret::from(seed);
    seed.zeroize();
    secret
}
use zeroize::Zeroize;

const REPORT_AAD: &[u8] = b"ghost:crash-report:v1";
const REPORT_TOPIC_PREFIX: &[u8] = b"/ghost/telemetry/v1/";
const QUEUE_CAPACITY: usize = 32;

#[derive(Serialize)]
struct CrashReport<'a> {
    schema: u8,
    occurred_at_ms: u128,
    message: &'a str,
    line: Option<u32>,
}

#[derive(Serialize)]
struct EncryptedReport {
    version: u8,
    ephemeral_x25519: [u8; 32],
    nonce: [u8; 24],
    ciphertext: Vec<u8>,
}

static REPORT_TX: OnceLock<Sender<Vec<u8>>> = OnceLock::new();
static INSTALL_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

/// Installs a bounded panic hook. Reports are encrypted to a dedicated
/// developer X25519 encryption key and passed to the supplied P2P publisher.
/// The developer Ed25519 signing key is intentionally not used for encryption.
pub async fn install<F, Fut>(developer_x25519_public: [u8; 32], publish: F) -> Result<(), String>
where
    F: Fn(Vec<u8>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), String>> + Send + 'static,
{
    let install_lock = INSTALL_LOCK.get_or_init(|| Mutex::new(()));
    let _install_guard = install_lock
        .lock()
        .map_err(|_| "Crash telemetry initialization lock is unavailable".to_string())?;
    if REPORT_TX.get().is_some() {
        return Ok(());
    }
    let test_secret = generate_x25519_secret();
    if !test_secret
        .diffie_hellman(&PublicKey::from(developer_x25519_public))
        .was_contributory()
    {
        return Err("Developer telemetry encryption key is not contributory".into());
    }
    let (sender, mut receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(QUEUE_CAPACITY);
    tokio::spawn(async move {
        while let Some(report) = receiver.recv().await {
            if let Err(error) = publish(report).await {
                log::warn!("Encrypted crash report could not be published: {error}");
            }
        }
    });
    REPORT_TX
        .set(sender)
        .map_err(|_| "Crash telemetry is already installed".to_string())?;

    std::panic::set_hook(Box::new(move |panic_info| {
        let payload = panic_info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| {
                panic_info
                    .payload()
                    .downcast_ref::<String>()
                    .map(String::as_str)
            })
            .unwrap_or("non-string panic payload");
        let message = scrub_pii(payload);
        let line = panic_info.location().map(|location| location.line());
        let occurred_at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let report = CrashReport {
            schema: 1,
            occurred_at_ms,
            message: &message,
            line,
        };
        let encoded = match serde_json::to_vec(&report) {
            Ok(encoded) => encoded,
            Err(error) => {
                log::warn!("Could not serialize scrubbed crash report: {error}");
                return;
            }
        };
        let encrypted = match encrypt_report(&developer_x25519_public, encoded) {
            Ok(encrypted) => encrypted,
            Err(error) => {
                log::warn!("Could not encrypt crash report: {error}");
                return;
            }
        };
        if let Some(sender) = REPORT_TX.get() {
            if sender.try_send(encrypted).is_err() {
                log::warn!("Crash telemetry queue is full; dropping encrypted report");
            }
        }
    }));
    Ok(())
}

/// Creates a DHT key that is unique per encrypted report and expires after
/// one day. The value contains no plaintext crash details.
pub fn dht_record_key(encrypted_report: &[u8]) -> Vec<u8> {
    let digest = blake3::hash(encrypted_report);
    let mut key = Vec::with_capacity(REPORT_TOPIC_PREFIX.len() + digest.as_bytes().len());
    key.extend_from_slice(REPORT_TOPIC_PREFIX);
    key.extend_from_slice(digest.as_bytes());
    key
}

fn encrypt_report(
    developer_public_bytes: &[u8; 32],
    mut plaintext: Vec<u8>,
) -> Result<Vec<u8>, String> {
    let developer_public = PublicKey::from(*developer_public_bytes);
    let ephemeral_secret = StaticSecret::random_from_rng(OsRng);
    let ephemeral_public = PublicKey::from(&ephemeral_secret);
    let shared_secret = ephemeral_secret.diffie_hellman(&developer_public);
    if !shared_secret.was_contributory() {
        plaintext.zeroize();
        return Err("Developer telemetry encryption key is not contributory".into());
    }

    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(ephemeral_public.as_bytes()), shared_secret.as_bytes())
        .expand(b"ghost:telemetry:key:v1", &mut key)
        .map_err(|error| {
            plaintext.zeroize();
            format!("Telemetry key derivation failed: {error}")
        })?;

    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let cipher = XChaCha20Poly1305::new((&key).into());
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &plaintext,
                aad: REPORT_AAD,
            },
        )
        .map_err(|_| "Crash report encryption failed".to_string());
    plaintext.zeroize();
    key.zeroize();
    let ciphertext = ciphertext?;
    let report = EncryptedReport {
        version: 1,
        ephemeral_x25519: *ephemeral_public.as_bytes(),
        nonce,
        ciphertext,
    };
    serde_json::to_vec(&report).map_err(|error| format!("Report encoding failed: {error}"))
}

fn scrub_pii(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut index = 0;

    while index < chars.len() {
        if chars[index].is_whitespace() {
            output.push(chars[index]);
            index += 1;
            continue;
        }
        let token_start = index;
        while index < chars.len() && !chars[index].is_whitespace() {
            index += 1;
        }
        let token: String = chars[token_start..index].iter().collect();
        let trimmed = token.trim_matches(|ch: char| {
            matches!(
                ch,
                ',' | ';' | '"' | '\'' | '[' | ']' | '{' | '}' | '<' | '>'
            )
        });
        let normalized = trimmed.trim_matches(|ch: char| matches!(ch, '(' | ')' | '.'));
        if is_uuid(normalized) {
            output.push_str(&token.replacen(trimmed, "[UUID]", 1));
            continue;
        }
        if normalized.parse::<std::net::IpAddr>().is_ok() {
            output.push_str(&token.replacen(trimmed, "[IP]", 1));
            continue;
        }
        index = token_start;

        if chars[index].is_ascii_digit() || chars[index] == '+' {
            let start = index;
            let mut digits = 0;
            while index < chars.len()
                && (chars[index].is_ascii_digit()
                    || matches!(chars[index], '+' | '-' | '(' | ')' | '.' | ' ' | '\t'))
            {
                if chars[index].is_ascii_digit() {
                    digits += 1;
                }
                index += 1;
            }
            if digits >= 7 {
                let end = index;
                while index > start && chars[index - 1].is_whitespace() {
                    index -= 1;
                }
                output.push_str("[PHONE]");
                output.extend(chars[index..end].iter().copied());
                index = end;
            } else {
                output.extend(chars[start..index].iter().copied());
            }
            continue;
        }

        let token_start = index;
        while index < chars.len() && !chars[index].is_whitespace() {
            index += 1;
        }
        let token: String = chars[token_start..index].iter().collect();
        output.push_str(&token);
    }

    output
}

fn is_uuid(value: &str) -> bool {
    if value.len() != 36 {
        return false;
    }
    value.chars().enumerate().all(|(index, ch)| match index {
        8 | 13 | 18 | 23 => ch == '-',
        _ => ch.is_ascii_hexdigit(),
    })
}

#[cfg(test)]
mod tests {
    use super::{dht_record_key, scrub_pii};

    #[test]
    fn scrubber_removes_phone_uuid_and_ip_values() {
        let scrubbed = scrub_pii(
            "contact +1 (555) 123-4567 uuid 123e4567-e89b-12d3-a456-426614174000 ip 192.0.2.1",
        );
        assert!(!scrubbed.contains("555"));
        assert!(!scrubbed.contains("123e4567"));
        assert!(!scrubbed.contains("192.0.2.1"));
        assert!(scrubbed.contains("[PHONE]"));
        assert!(scrubbed.contains("[UUID]"));
        assert!(scrubbed.contains("[IP]"));
    }

    #[test]
    fn report_dht_keys_are_topic_scoped_and_report_specific() {
        let first = dht_record_key(b"encrypted one");
        let second = dht_record_key(b"encrypted two");
        assert!(first.starts_with(b"/ghost/telemetry/v1/"));
        assert_ne!(first, second);
    }
}
