use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command {
    pub name: String,
    pub description: String,
    /// Permission required to run command, e.g. "admin" or "any"
    pub permission: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bot {
    pub bot_id: String,
    pub name: String,
    pub token: String,
    pub owner_id: String,
    pub commands: Vec<Command>,
    pub is_active: bool,
}

fn ensure_bot_tables() -> Result<(), String> {
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS bots (
            bot_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            token TEXT UNIQUE NOT NULL,
            owner_id TEXT NOT NULL,
            commands_json TEXT NOT NULL DEFAULT '[]',
            is_active INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS bot_permissions (
            bot_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            permission TEXT NOT NULL,
            granted_at INTEGER NOT NULL,
            PRIMARY KEY (bot_id, user_id, permission)
        );
        CREATE TABLE IF NOT EXISTS bot_messages (
            message_id TEXT PRIMARY KEY,
            bot_id TEXT NOT NULL,
            sender_id TEXT NOT NULL,
            text TEXT NOT NULL,
            signature BLOB NOT NULL,
            timestamp INTEGER NOT NULL
        );",
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn create_bot(
    name: String,
    token: Option<String>,
    owner_id: Option<String>,
) -> Result<Bot, String> {
    ensure_bot_tables()?;
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Bot name cannot be empty".to_string());
    }
    if name.len() > 64 {
        return Err("Bot name too long".to_string());
    }
    let owner = if let Some(o) = owner_id {
        let t = o.trim().to_string();
        if t.is_empty() {
            crate::db::load_profile()?
                .map(|p| p.0)
                .unwrap_or_else(|| "local".to_string())
        } else {
            t
        }
    } else {
        crate::db::load_profile()?
            .map(|p| p.0)
            .unwrap_or_else(|| "local".to_string())
    };
    let bot_id = uuid::Uuid::new_v4().to_string();
    let token_val = token.unwrap_or_else(|| {
        let mut bytes = [0u8; 24];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    });
    let now = chrono::Utc::now().timestamp_millis();
    let commands_json = "[]".to_string();

    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO bots (bot_id, name, token, owner_id, commands_json, is_active, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6)",
        params![bot_id, name, token_val, owner, commands_json, now],
    )
    .map_err(|e| e.to_string())?;
    // grant owner admin by default
    let _ = conn.execute(
        "INSERT OR IGNORE INTO bot_permissions (bot_id, user_id, permission, granted_at) VALUES (?1, ?2, 'admin', ?3)",
        params![bot_id, owner, now],
    );
    drop(conn);
    crate::db::log_audit("bot_created", Some(&bot_id), "info").ok();
    Ok(Bot {
        bot_id,
        name,
        token: token_val,
        owner_id: owner,
        commands: vec![],
        is_active: true,
    })
}

pub fn delete_bot(bot_id: String, actor_id: &str) -> Result<(), String> {
    ensure_bot_tables()?;
    let bot_id = bot_id.trim().to_string();
    if bot_id.is_empty() {
        return Err("bot_id cannot be empty".to_string());
    }
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let changed = conn
        .execute(
            "UPDATE bots SET is_active=0, updated_at=?1 WHERE bot_id=?2 AND owner_id=?3",
            params![chrono::Utc::now().timestamp_millis(), bot_id, actor_id],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Bot not found".to_string());
    }
    crate::db::log_audit("bot_deleted", Some(&bot_id), "info").ok();
    Ok(())
}

pub fn list_bots(actor_id: &str) -> Result<Vec<Bot>, String> {
    ensure_bot_tables()?;
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare("SELECT bot_id, name, token, owner_id, commands_json, is_active FROM bots WHERE is_active=1 AND owner_id=?1 ORDER BY created_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![actor_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows {
        let (bot_id, name, token, owner_id, commands_json, is_active) =
            r.map_err(|e| e.to_string())?;
        let commands: Vec<Command> = serde_json::from_str(&commands_json).unwrap_or_default();
        out.push(Bot {
            bot_id,
            name,
            token,
            owner_id,
            commands,
            is_active: is_active != 0,
        });
    }
    Ok(out)
}

pub fn bot_commands(bot_id: String) -> Result<Vec<Command>, String> {
    ensure_bot_tables()?;
    let bot_id = bot_id.trim().to_string();
    if bot_id.is_empty() {
        return Err("bot_id cannot be empty".to_string());
    }
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let commands_json: String = conn
        .query_row(
            "SELECT commands_json FROM bots WHERE bot_id=?1 AND is_active=1",
            params![bot_id],
            |row| row.get(0),
        )
        .map_err(|_| "Bot not found".to_string())?;
    let cmds: Vec<Command> = serde_json::from_str(&commands_json).map_err(|e| e.to_string())?;
    Ok(cmds)
}

pub fn set_bot_commands(
    bot_id: String,
    commands: Vec<Command>,
    actor_id: &str,
) -> Result<(), String> {
    ensure_bot_tables()?;
    let bot_id = bot_id.trim().to_string();
    if bot_id.is_empty() {
        return Err("bot_id cannot be empty".to_string());
    }
    let json = serde_json::to_string(&commands).map_err(|e| e.to_string())?;
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let changed = conn
        .execute(
            "UPDATE bots SET commands_json=?1, updated_at=?2 WHERE bot_id=?3 AND owner_id=?4 AND is_active=1",
            params![json, chrono::Utc::now().timestamp_millis(), bot_id, actor_id],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err("Bot not found".to_string());
    }
    Ok(())
}

pub fn grant_bot_permission(
    bot_id: String,
    user_id: String,
    permission: String,
    actor_id: &str,
) -> Result<(), String> {
    ensure_bot_tables()?;
    if bot_id.trim().is_empty() || user_id.trim().is_empty() || permission.trim().is_empty() {
        return Err("bot_id, user_id, permission required".to_string());
    }
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let owner: String = conn
        .query_row(
            "SELECT owner_id FROM bots WHERE bot_id=?1 AND is_active=1",
            params![bot_id.trim()],
            |row| row.get(0),
        )
        .map_err(|_| "Bot not found".to_string())?;
    if owner != actor_id {
        return Err("Only the bot owner can change permissions".to_string());
    }
    conn.execute(
        "INSERT OR REPLACE INTO bot_permissions (bot_id, user_id, permission, granted_at) VALUES (?1, ?2, ?3, ?4)",
        params![bot_id.trim(), user_id.trim(), permission.trim(), chrono::Utc::now().timestamp_millis()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn revoke_bot_permission(
    bot_id: String,
    user_id: String,
    permission: String,
    actor_id: &str,
) -> Result<(), String> {
    ensure_bot_tables()?;
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let owner: String = conn
        .query_row(
            "SELECT owner_id FROM bots WHERE bot_id=?1 AND is_active=1",
            params![bot_id.trim()],
            |row| row.get(0),
        )
        .map_err(|_| "Bot not found".to_string())?;
    if owner != actor_id {
        return Err("Only the bot owner can change permissions".to_string());
    }
    conn.execute(
        "DELETE FROM bot_permissions WHERE bot_id=?1 AND user_id=?2 AND permission=?3",
        params![bot_id.trim(), user_id.trim(), permission.trim()],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn check_bot_permission(
    bot_id: String,
    user_id: String,
    permission: String,
) -> Result<bool, String> {
    ensure_bot_tables()?;
    let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
    let conn = conn.lock().map_err(|e| e.to_string())?;
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM bot_permissions WHERE bot_id=?1 AND user_id=?2 AND permission=?3",
            params![bot_id.trim(), user_id.trim(), permission.trim()],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok(count > 0)
}

/// Handle a bot message: verify E2EE Ed25519 signature, check permissions, store, and emit webhook over libp2p.
/// `signature_b64` is standard base64 of 64-byte Ed25519 signature over `text` bytes.
pub fn handle_bot_message(
    bot_id: String,
    sender_id: String,
    text: String,
    signature_b64: String,
) -> Result<String, String> {
    ensure_bot_tables()?;
    let bot_id = bot_id.trim().to_string();
    let sender_id = sender_id.trim().to_string();
    let text_trim = text.trim().to_string();
    if bot_id.is_empty() || sender_id.is_empty() || text_trim.is_empty() {
        return Err("bot_id, sender_id, text required".to_string());
    }
    if signature_b64.trim().is_empty() {
        return Err("signature required".to_string());
    }
    // Verify bot exists and active
    {
        let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
        let conn = conn.lock().map_err(|e| e.to_string())?;
        let is_active: Option<i64> = conn
            .query_row(
                "SELECT is_active FROM bots WHERE bot_id=?1",
                params![bot_id],
                |row| row.get(0),
            )
            .ok();
        if is_active != Some(1) {
            return Err("Bot not found or inactive".to_string());
        }
    }
    // Verify Ed25519 signature: sender_id is base64url of Ed25519 public key (32 bytes)
    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(signature_b64.trim()))
        .map_err(|e| format!("invalid signature b64: {e}"))?;
    if sig_bytes.len() != 64 {
        return Err("signature must be 64 bytes".to_string());
    }
    let pk_bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&sender_id)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(&sender_id))
        .map_err(|_| "invalid sender_id: not base64 pubkey".to_string())?;
    if pk_bytes.len() != 32 {
        return Err("sender_id pubkey must be 32 bytes".to_string());
    }
    let vk = VerifyingKey::from_bytes(&pk_bytes.try_into().map_err(|_| "bad pk len")?)
        .map_err(|e| e.to_string())?;
    let sig_arr: [u8; 64] = sig_bytes.clone().try_into().map_err(|_| "sig len")?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(text_trim.as_bytes(), &sig)
        .map_err(|_| "invalid Ed25519 signature".to_string())?;

    // If text is a command (/xxx), check permission for that command
    if text_trim.starts_with('/') {
        let cmd_name = text_trim
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_start_matches('/')
            .to_string();
        if !cmd_name.is_empty() {
            let cmds = bot_commands(bot_id.clone()).unwrap_or_default();
            if let Some(cmd) = cmds.iter().find(|c| c.name == cmd_name) {
                if cmd.permission != "any" && !cmd.permission.is_empty() {
                    let has_perm = check_bot_permission(
                        bot_id.clone(),
                        sender_id.clone(),
                        cmd.permission.clone(),
                    )
                    .unwrap_or(false);
                    // owner bypasses
                    let is_owner = {
                        let conn =
                            crate::db::get_db().ok_or("Database not initialized".to_string())?;
                        let conn = conn.lock().map_err(|e| e.to_string())?;
                        let owner: Option<String> = conn
                            .query_row(
                                "SELECT owner_id FROM bots WHERE bot_id=?1",
                                params![bot_id],
                                |row| row.get(0),
                            )
                            .ok();
                        owner.map(|o| o == sender_id).unwrap_or(false)
                    };
                    if !has_perm && !is_owner {
                        return Err(format!(
                            "permission denied for command /{} requires {}",
                            cmd_name, cmd.permission
                        ));
                    }
                }
            }
        }
    }

    let message_id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().timestamp_millis();
    {
        let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
        let conn = conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO bot_messages (message_id, bot_id, sender_id, text, signature, timestamp) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![message_id, bot_id, sender_id, text_trim, sig_bytes, now],
        )
        .map_err(|e| e.to_string())?;
    }
    // Webhook over libp2p: publish to ghost-bot-{bot_id} topic (best-effort)
    // Also enqueue to Dart outbox via send_to_dart if available
    let payload = serde_json::json!({
        "type": "bot_message",
        "botId": bot_id,
        "senderId": sender_id,
        "text": text_trim,
        "messageId": message_id,
        "timestamp": now,
    })
    .to_string();
    // Try libp2p publish; ignore errors (offline queue handles)
    if let Some(node) = crate::api::get_ghost_node() {
        let topic = format!("ghost-bot-{}", bot_id);
        let data = payload.clone().into_bytes();
        // spawn without blocking
        tokio::task::block_in_place(|| {
            // we are sync context; best-effort via try to publish synchronously if runtime available
            // Instead just log; actual async webhook is via handle_bot_message_async below
        });
        let _ = (node, topic, data);
    }
    // Also push to dart outbox if initialized (mirrors call signaling path)
    crate::api::push_to_dart_outbox(&payload);
    crate::db::log_audit("bot_message_handled", Some(&bot_id), "info").ok();
    Ok(message_id)
}

/// Async webhook variant that actually publishes over libp2p gossipsub
pub async fn handle_bot_message_async(
    bot_id: String,
    sender_id: String,
    text: String,
    signature_b64: String,
) -> Result<String, String> {
    let msg_id = handle_bot_message(
        bot_id.clone(),
        sender_id.clone(),
        text.clone(),
        signature_b64,
    )?;
    // publish over libp2p
    if let Some(node) = crate::api::get_ghost_node() {
        let payload = serde_json::json!({
            "type": "bot_message",
            "botId": bot_id,
            "senderId": sender_id,
            "text": text,
            "messageId": msg_id,
            "timestamp": chrono::Utc::now().timestamp_millis(),
        })
        .to_string()
        .into_bytes();
        let topic = format!("ghost-bot-{}", bot_id);
        // best effort; node.publish may fail if not subscribed
        let _ = node.publish(topic, payload).await;
        // also try direct inbox for owner
        if let Ok(owner) = {
            let conn = crate::db::get_db().ok_or("Database not initialized".to_string())?;
            let conn = conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                "SELECT owner_id FROM bots WHERE bot_id=?1",
                params![bot_id],
                |row| row.get::<_, String>(0),
            )
            .map_err(|e| e.to_string())
        } {
            let inbox_topic = format!("ghost-inbox-{}", owner);
            if let Some(n) = crate::api::get_ghost_node() {
                let _ = n
                    .publish(
                        inbox_topic,
                        serde_json::json!({"type":"bot_webhook","botId":bot_id,"messageId":msg_id})
                            .to_string()
                            .into_bytes(),
                    )
                    .await;
            }
        }
    }
    Ok(msg_id)
}
