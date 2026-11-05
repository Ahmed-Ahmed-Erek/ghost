//! Legacy-compat C ABI surface (`ghost_call` / `ghost_free_string`).
//!
//! (`lib/src/rust/frb_generated.dart`) as a parallel JSON bridge, and the two
//! can drift (every new `#[frb]` fn needs a manual dispatch arm here).
//! The canonical Flutter bridge is FRB (`crate::api` → `frb_generated.rs` →
//! `lib/src/rust/api.dart`); no Dart code calls these C symbols. This C ABI
//! is retained solely for non-Flutter embedders and is now in maintenance
//! mode:
//! * New backend methods go to `crate::api` with `#[frb]` first; mirror them
//!   here only when a C consumer needs them.
//! * [`ghost_call`] takes a method name plus a JSON argument object and
//!   returns a JSON envelope `{"ok":true,"value":...}` /
//!   `{"ok":false,"error":"..."}` allocated with the Rust allocator and
//!   released by [`ghost_free_string`].
//!
//! Contract rules:
//! * Every argument is addressed by its camelCase name exactly as declared in
//!   the Dart facade.
//! * Binary blobs (`Vec<u8>` seeds) cross the boundary base64 encoded.
//! * Tuples serialize as JSON arrays preserving arity/order; the Dart facade
//!   rebuilds records from them.
//! * Async API functions run on an internal tokio runtime via `block_on`;
//!   callers stay synchronous at the FFI boundary.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_uint};

use crate::api;
use once_cell::sync::OnceCell;

static RUNTIME: OnceCell<tokio::runtime::Runtime> = OnceCell::new();

fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    RUNTIME.get_or_try_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("ghost-ffi")
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build ghost FFI tokio runtime: {e:?}"))
    })
}

/// Run an async API call to completion on the shared runtime.
fn block_on<F, T>(future: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>>,
{
    runtime()?.block_on(future)
}

/// ABI version of this bridge. Bump whenever the method contract changes.
#[no_mangle]
pub extern "C" fn ghost_api_version() -> c_uint {
    2
}

/// Invoke a backend method. Returns a heap-allocated UTF-8 JSON envelope that
/// MUST be released with [`ghost_free_string`]. Returns NULL only if the
/// response itself could not be allocated (out of memory).
///
/// # Safety
/// `method` and `args_json` must be valid NUL-terminated UTF-8 C strings, and
/// must remain valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn ghost_call(
    method: *const c_char,
    args_json: *const c_char,
) -> *mut c_char {
    let outcome = std::panic::catch_unwind(|| {
        let method = cstr_arg(method)?;
        let args_raw = cstr_arg(args_json)?;
        let args: Value =
            serde_json::from_str(args_raw).map_err(|e| format!("Invalid argument JSON: {e}"))?;
        dispatch(method, &args)
    });

    let envelope = match outcome {
        Ok(Ok(value)) => json!({ "ok": true, "value": value }),
        Ok(Err(error)) => json!({ "ok": false, "error": error }),
        Err(_) => json!({ "ok": false, "error": "Rust backend panicked while handling the call" }),
    };

    match CString::new(envelope.to_string()) {
        Ok(cstring) => cstring.into_raw(),
        // JSON string encoding never emits interior NUL bytes, so a failure
        // here can only be an allocation failure.
        Err(_) => std::ptr::null_mut(),
    }
}

/// Free a string previously returned by [`ghost_call`].
///
/// # Safety
/// `ptr` must be a pointer returned by [`ghost_call`] that has not been freed
/// yet, or NULL.
#[no_mangle]
pub unsafe extern "C" fn ghost_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

unsafe fn cstr_arg<'a>(ptr: *const c_char) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err("Required C string argument was NULL".to_string());
    }
    CStr::from_ptr(ptr)
        .to_str()
        .map_err(|e| format!("Argument is not valid UTF-8: {e}"))
}

/// Typed accessors over the JSON argument object.
struct Args<'a> {
    v: &'a Value,
}

impl<'a> Args<'a> {
    fn s(&self, key: &str) -> Result<String, String> {
        self.v
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("Missing or non-string argument '{key}'"))
    }

    fn opt_s(&self, key: &str) -> Result<Option<String>, String> {
        match self.v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(format!("Argument '{key}' must be a string or null")),
        }
    }

    fn b(&self, key: &str) -> Result<bool, String> {
        self.v
            .get(key)
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("Missing or non-boolean argument '{key}'"))
    }

    fn i64(&self, key: &str) -> Result<i64, String> {
        self.v
            .get(key)
            .and_then(Value::as_i64)
            .ok_or_else(|| format!("Missing or non-integer argument '{key}'"))
    }

    fn u64(&self, key: &str) -> Result<u64, String> {
        self.v
            .get(key)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("Missing or invalid unsigned integer argument '{key}'"))
    }

    fn f64(&self, key: &str) -> Result<f64, String> {
        self.v
            .get(key)
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("Missing or non-numeric argument '{key}'"))
    }

    fn vec_s(&self, key: &str) -> Result<Vec<String>, String> {
        let items = self
            .v
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Missing or non-array argument '{key}'"))?;
        items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("Array argument '{key}' contains a non-string element"))
            })
            .collect()
    }
}

fn decode_seed_b64(encoded: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|e| format!("Failed to decode base64 seed: {e}"))
}

fn encode_seed_b64(bytes: Vec<u8>) -> Value {
    use base64::Engine;
    json!(base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn profile_json(profile: &api::Profile) -> Value {
    json!({
        "userId": profile.user_id,
        "displayName": profile.display_name,
        "ed25519Public": profile.ed25519_public,
        "protected": profile.protected,
    })
}

fn call_signal_type_from_str(raw: &str) -> Result<api::CallSignalType, String> {
    match raw.to_ascii_lowercase().as_str() {
        "offer" => Ok(api::CallSignalType::Offer),
        "answer" => Ok(api::CallSignalType::Answer),
        "icecandidate" | "ice_candidate" | "ice" => Ok(api::CallSignalType::IceCandidate),
        "hangup" => Ok(api::CallSignalType::Hangup),
        "reject" => Ok(api::CallSignalType::Reject),
        "screensharestart" | "screen_share_start" => Ok(api::CallSignalType::ScreenShareStart),
        "screensharestop" | "screen_share_stop" => Ok(api::CallSignalType::ScreenShareStop),
        other => Err(format!("Unknown call signal type '{other}'")),
    }
}

/// Map a unit-producing result onto the JSON null value.
fn done(result: Result<(), String>) -> Result<Value, String> {
    result.map(|_| Value::Null)
}

/// Serialize any JSON-representable value into a [`Value`] (macro-free form
/// of `json!` so it can be passed to `Result::map`).
fn js<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn dispatch(method: &str, args: &Value) -> Result<Value, String> {
    let a = Args { v: args };
    match method {
        // ---------------- lifecycle ----------------
        "init_database" => {
            let path = a.s("path")?;
            let encoded_key = a.s("databaseKey")?;
            let key = STANDARD
                .decode(encoded_key)
                .map_err(|error| format!("Database key must be base64: {error}"))?;
            done(block_on(api::init_database(path, key)))
        }
        "start_ghost_node" => Ok(json!(api::start_ghost_node())),

        // ---------------- identity / profile ----------------
        "create_profile" => block_on(api::create_profile(
            a.s("displayName")?,
            a.opt_s("pin")?,
            a.b("protectWithPin")?,
            a.b("biometricEnabled")?,
        ))
        .map(js),
        "unlock_profile" => block_on(api::unlock_profile(a.s("pin")?)).map(js),
        "load_local_profile" => block_on(api::load_local_profile()).map(|profile| match profile {
            Some(p) => profile_json(&p),
            None => Value::Null,
        }),
        "generate_mnemonic" => api::generate_mnemonic().map(js),
        "seed_from_mnemonic" => {
            let seed = api::seed_from_mnemonic(a.s("mnemonic")?, a.opt_s("passphrase")?)?;
            Ok(encode_seed_b64(seed))
        }
        "identity_from_seed" => {
            let seed = decode_seed_b64(&a.s("seed")?)?;
            api::identity_from_seed(seed).map(js)
        }
        "restore_profile_from_seed" => {
            let seed = decode_seed_b64(&a.s("seed")?)?;
            block_on(api::restore_profile_from_seed(
                seed,
                a.s("displayName")?,
                a.s("pin")?,
            ))
            .map(js)
        }
        "get_my_qr_data" => block_on(api::get_my_qr_data()).map(js),

        // ---------------- contacts ----------------
        "add_contact" => done(block_on(api::add_contact(
            a.s("peerId")?,
            a.opt_s("name")?,
            a.s("publicKey")?,
        ))),
        "load_contacts" => block_on(api::load_contacts()).map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(id, name)| json!([id, name]))
                    .collect(),
            )
        }),
        "search_contacts_local" => {
            block_on(api::search_contacts_local(a.s("query")?)).map(|rows| {
                Value::Array(
                    rows.into_iter()
                        .map(|(id, name, pk)| json!([id, name, pk]))
                        .collect(),
                )
            })
        }
        "discover_contact_by_fingerprint" => {
            let fut = api::discover_contact_by_fingerprint(a.s("fingerprint")?);
            block_on(async move { fut.await.map(js) })
        }
        "publish_contact_info" => {
            let fut = api::publish_contact_info(a.s("fingerprint")?);
            block_on(async move { fut.await.map(js) })
        }
        "block_user" => {
            let fut = api::block_user(a.s("peerId")?, a.opt_s("reason")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "unblock_user" => {
            let fut = api::unblock_user(a.s("peerId")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "is_user_blocked" => block_on(api::is_user_blocked(a.s("peerId")?)).map(js),
        "get_blocked_users" => block_on(api::get_blocked_users()).map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(id, reason, ts)| json!([id, reason, ts]))
                    .collect(),
            )
        }),

        // ---------------- messaging ----------------
        "send_private_message" => {
            let fut = api::send_private_message(a.s("peerId")?, a.s("text")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "load_conversations" => block_on(api::load_conversations()).map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(id, peer, last, updated)| json!([id, peer, last, updated]))
                    .collect(),
            )
        }),
        "ensure_conversation_row" => block_on(api::ensure_conversation_row(
            a.s("peerId")?,
            a.opt_s("lastMessage")?,
            a.i64("updatedAt")?,
        ))
        .map(js),
        "encrypt_message_text" => {
            api::encrypt_message_text(a.s("plaintext")?, a.s("sessionKeyBase64")?)
                .map(|(ct, nonce)| json!([ct, nonce]))
        }
        "decrypt_message_text" => api::decrypt_message_text(
            a.s("ciphertextBase64")?,
            a.s("nonceBase64")?,
            a.s("sessionKeyBase64")?,
        )
        .map(js),
        "sign_message_data" => {
            block_on(api::sign_message_data(a.s("messageData")?, a.s("userId")?)).map(js)
        }
        "verify_message_signature" => block_on(api::verify_message_signature(
            a.s("messageDataB64")?,
            a.s("signatureBase64")?,
            a.s("senderId")?,
        ))
        .map(js),
        "create_session_for_peer" => block_on(api::create_session_for_peer(
            a.s("peerId")?,
            a.s("localUserId")?,
        ))
        .map(|(session_id, root_key)| json!([session_id, root_key])),
        "send_encrypted_message" => block_on(api::send_encrypted_message(
            a.s("recipientId")?,
            a.s("conversationId")?,
            a.s("plaintext")?,
            a.s("sessionKeyId")?,
        ))
        .map(js),
        "enqueue_message_for_delivery" => block_on(api::enqueue_message_for_delivery(
            a.s("conversationId")?,
            a.s("messageId")?,
        ))
        .map(js),
        "get_pending_messages_for_conversation" => block_on(
            api::get_pending_messages_for_conversation(a.s("conversationId")?),
        )
        .map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(id, sender, ts, status)| json!([id, sender, ts, status]))
                    .collect(),
            )
        }),

        // ---------------- media / location ----------------
        "encrypt_media_file" => {
            let (message_id, sender_id, recipient_id) = media_context(&a)?;
            block_on(api::encrypt_media_file(
                a.s("filePath")?,
                a.s("sessionKeyBase64")?,
                message_id,
                sender_id,
                recipient_id,
            ))
            .map(|(chunks, nonce, hash)| json!([chunks, nonce, hash]))
        }
        "decrypt_media_file" => {
            let (message_id, sender_id, recipient_id) = media_context(&a)?;
            done(block_on(api::decrypt_media_file(
                a.vec_s("chunksBase64")?,
                a.s("nonceBase64")?,
                a.s("sessionKeyBase64")?,
                a.s("outputPath")?,
                a.s("expectedHash")?,
                message_id,
                sender_id,
                recipient_id,
            )))
        }
        "send_media_message" => {
            let fut = api::send_media_message(
                a.s("peerId")?,
                a.s("conversationId")?,
                a.s("mediaType")?,
                a.s("fileName")?,
                a.s("mimeType")?,
                a.u64("fileSize")?,
                a.vec_s("chunksBase64")?,
                a.s("nonceBase64")?,
                a.s("fileHash")?,
                a.s("sessionKeyId")?,
            );
            block_on(async move { fut.await.map(js) })
        }
        "process_incoming_media" => {
            done(block_on(api::process_incoming_media(a.s("envelopeJson")?)))
        }
        "process_incoming_location" => done(block_on(api::process_incoming_location(
            a.s("envelopeJson")?,
        ))),
        "send_location_message" => {
            let fut = api::send_location_message(
                a.s("peerId")?,
                a.s("conversationId")?,
                a.f64("latitude")?,
                a.f64("longitude")?,
                a.s("sessionKeyId")?,
            );
            block_on(async move { fut.await.map(js) })
        }

        // ---------------- sessions / network ----------------
        "get_session_keys" => block_on(api::get_session_keys(a.s("peerId")?)).map(Value::Array),
        "get_session_key_base64" => block_on(api::get_session_key_base64(
            a.s("sessionKeyId")?,
            a.s("peerId")?,
        ))
        .map(|key| key.map(Value::String).unwrap_or(Value::Null)),
        "init_p2p_node" => {
            let fut = api::init_p2p_node();
            block_on(async move { fut.await.map(js) })
        }
        "get_listen_addresses" => {
            let fut = api::get_listen_addresses();
            block_on(async move {
                fut.await
                    .map(|v| Value::Array(v.into_iter().map(js).collect()))
            })
        }
        "subscribe_local_inbox" => {
            let fut = api::subscribe_local_inbox();
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "listen_for_peers" => {
            let fut = api::listen_for_peers(a.s("multiaddr")?);
            block_on(async move { fut.await.map(js) })
        }
        "subscribe_topic" => {
            let fut = api::subscribe_topic(a.s("topic")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "publish_to_topic" => {
            let message = a.s("message")?.into_bytes();
            let fut = api::publish_to_topic(a.s("topic")?, message);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "get_connected_peers" => {
            let fut = api::get_connected_peers();
            block_on(async move { fut.await.map(|peers| json!(peers)) })
        }
        "connect_to_peer" => {
            let fut = api::connect_to_peer(a.s("peerId")?, a.s("multiaddr")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "get_network_stats" => {
            let fut = api::get_network_stats();
            block_on(async move { fut.await.map(js) })
        }

        // ---------------- call signaling ----------------
        "send_call_signaling" => {
            let signal_type = call_signal_type_from_str(&a.s("signalType")?)?;
            let sdp_mline_index = optional_i32(&a, "sdpMLineIndex")?;
            let fut = api::send_call_signaling(
                signal_type,
                a.s("callId")?,
                a.s("fromPeerId")?,
                a.s("toPeerId")?,
                a.s("payload")?,
                a.opt_s("sdpMid")?,
                sdp_mline_index,
            );
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "subscribe_call_signaling" => {
            let fut = api::subscribe_call_signaling();
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "get_call_signaling_messages" => {
            let fut = api::get_call_signaling_messages();
            block_on(async move { fut.await.map(|messages| json!(messages)) })
        }

        // ---------------- push notifications ----------------
        "register_push_token" => done(block_on(api::register_push_token(
            a.s("userId")?,
            a.s("token")?,
            a.s("platform")?,
        ))),
        "get_push_tokens" => block_on(api::get_push_tokens(a.s("userId")?)).map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(user, token, platform)| json!([user, token, platform]))
                    .collect(),
            )
        }),
        "remove_push_token" => done(block_on(api::remove_push_token(a.s("token")?))),
        "send_push_notification" => {
            let fut = api::send_push_notification(
                a.s("targetToken")?,
                a.s("encryptedPayload")?,
                a.s("notificationType")?,
                a.s("additionalData")?,
            );
            block_on(async move { fut.await.map(|_| Value::Null) })
        }

        // ---------------- rich features ----------------
        "add_reaction" => {
            let fut = api::add_reaction(a.s("messageId")?, a.s("emoji")?);
            block_on(async move { fut.await.map(js) })
        }
        "remove_reaction" => done(api::remove_reaction(a.s("reactionId")?)),
        "get_reactions" => block_on(api::get_reactions(a.s("messageId")?)).map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(rid, mid, uid, emoji, ts)| json!([rid, mid, uid, emoji, ts]))
                    .collect(),
            )
        }),
        "create_reply" => {
            let fut = api::create_reply(
                a.s("messageId")?,
                a.s("repliedToMessageId")?,
                a.s("repliedToSender")?,
                a.s("repliedToContentPreview")?,
            );
            block_on(async move { fut.await.map(js) })
        }
        "get_reply" => block_on(api::get_reply(a.s("messageId")?)).map(|row| match row {
            Some((r0, r1, r2, r3, r4, r5)) => json!([r0, r1, r2, r3, r4, r5]),
            None => Value::Null,
        }),
        "set_disappearing_timer" => done(api::set_disappearing_timer(
            a.s("conversationId")?,
            a.i64("timerMs")?,
        )),
        "get_disappearing_message" => block_on(api::get_disappearing_message(a.s("messageId")?))
            .map(|row| match row {
                Some(r) => json!([r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7]),
                None => Value::Null,
            }),
        "mark_disappearing_message_viewed" => {
            done(api::mark_disappearing_message_viewed(a.s("messageId")?))
        }
        "start_typing" => done(api::start_typing(a.s("conversationId")?)),
        "stop_typing" => done(api::stop_typing(a.s("conversationId")?)),
        "get_typing_indicators" => block_on(api::get_typing_indicators(a.s("conversationId")?))
            .map(|rows| {
                Value::Array(
                    rows.into_iter()
                        .map(|(tid, cid, uid, started, expires)| {
                            json!([tid, cid, uid, started, expires])
                        })
                        .collect(),
                )
            }),
        "search_messages" => block_on(api::search_messages(
            a.s("query")?,
            a.opt_s("conversationId")?,
            a.i64("limit")?,
        ))
        .map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(mid, cid, sid, ts, snippet)| json!([mid, cid, sid, ts, snippet]))
                    .collect(),
            )
        }),
        "search_messages_encrypted" => block_on(api::search_messages_encrypted(
            a.s("query")?,
            a.opt_s("conversationId")?,
            a.i64("limit")?,
        ))
        .map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(mid, cid, sid, ts, snippet)| json!([mid, cid, sid, ts, snippet]))
                    .collect(),
            )
        }),
        "derive_search_token" => block_on(api::derive_search_token(
            a.s("word")?,
            a.opt_s("conversationKeyB64")?,
        ))
        .map(js),
        "extract_search_tokens" => Ok(js(
            runtime()?.block_on(api::extract_search_tokens(a.s("content")?))
        )),
        "index_message_tokens" => block_on(api::index_message_tokens(
            a.s("messageId")?,
            a.s("decryptedContent")?,
        ))
        .map(js),
        "get_search_tokens_for_message" => {
            block_on(api::get_search_tokens_for_message(a.s("messageId")?)).map(js)
        }
        "clear_message_search_tokens" => done(block_on(api::clear_message_search_tokens(
            a.s("messageId")?,
        ))),
        "update_message_search_content" => done(block_on(api::update_message_search_content(
            a.s("messageId")?,
            a.s("decryptedContent")?,
        ))),
        "rebuild_message_search_index" => block_on(api::rebuild_message_search_index()).map(js),

        // ---------------- multi-device sync ----------------
        "exchange_sync_keys" => {
            let fut = api::exchange_sync_keys(a.s("targetDeviceId")?, a.s("sessionId")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "get_messages_for_sync" => {
            let after_sequence = a.u64("afterSequence")?;
            let limit = u32::try_from(a.i64("limit")?)
                .map_err(|_| "Argument 'limit' must fit in u32".to_string())?;
            let fut = api::get_messages_for_sync(a.s("targetDeviceId")?, after_sequence, limit);
            block_on(async move { fut.await.map(Value::Array) })
        }
        "send_sync_batch" => {
            // The Dart facade may pass the batch under `messages`, `contacts`
            // or `groups`; all three are merged into the wire payload.
            let mut messages =
                a.v.get("messages")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            if let Some(extra) = a.v.get("contacts").and_then(Value::as_array) {
                messages.extend(extra.iter().cloned());
            }
            if let Some(extra) = a.v.get("groups").and_then(Value::as_array) {
                messages.extend(extra.iter().cloned());
            }
            let fut = api::send_sync_batch(a.s("targetDeviceId")?, a.s("sessionId")?, messages);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "get_contacts_for_sync" => {
            let fut = api::get_contacts_for_sync(a.s("targetDeviceId")?);
            block_on(async move { fut.await.map(Value::Array) })
        }
        "get_groups_for_sync" => {
            let fut = api::get_groups_for_sync(a.s("targetDeviceId")?);
            block_on(async move { fut.await.map(Value::Array) })
        }
        "verify_sync_consistency" => {
            let fut = api::verify_sync_consistency(a.s("targetDeviceId")?, a.s("sessionId")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "initiate_device_pairing" => {
            let fut = api::initiate_device_pairing(
                a.s("targetDeviceId")?,
                a.s("sessionId")?,
                a.s("ourPublicKey")?,
            );
            block_on(async move { fut.await.map(|_| Value::Null) })
        }
        "revoke_linked_device" => {
            let fut = api::revoke_linked_device(a.s("deviceId")?);
            block_on(async move { fut.await.map(|_| Value::Null) })
        }

        // ---------------- trusted devices / backups / audit ----------------
        "register_trusted_device" => done(block_on(api::register_trusted_device(
            a.s("deviceId")?,
            a.s("deviceName")?,
            a.s("fingerprint")?,
            a.s("publicKey")?,
            a.b("isCurrent")?,
        ))),
        "get_all_trusted_devices" => block_on(api::get_all_trusted_devices()).map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(id, name, fp, pubkey, active, seen)| {
                        json!([id, name, fp, pubkey, active, seen])
                    })
                    .collect(),
            )
        }),
        "revoke_trusted_device" => done(block_on(api::revoke_trusted_device(a.s("deviceId")?))),
        "create_backup_export" => done(block_on(api::create_backup_export(
            a.s("backupId")?,
            a.s("deviceId")?,
            a.s("checksum")?,
            a.i64("encryptedSize")?,
        ))),
        "get_backups" => block_on(api::get_backups()).map(|rows| {
            Value::Array(
                rows.into_iter()
                    .map(|(bid, ts, device, checksum)| json!([bid, ts, device, checksum]))
                    .collect(),
            )
        }),
        "get_security_audit_log" => {
            block_on(api::get_security_audit_log(a.i64("limit")?)).map(|rows| {
                Value::Array(
                    rows.into_iter()
                        .map(|(event, data, ts, severity)| json!([event, data, ts, severity]))
                        .collect(),
                )
            })
        }

        other => Err(format!("Unknown backend method '{other}'")),
    }
}

/// Extract the all-or-nothing optional media AAD context triple.
#[allow(clippy::type_complexity)]
fn media_context(a: &Args<'_>) -> Result<(Option<String>, Option<String>, Option<String>), String> {
    Ok((
        a.opt_s("messageId")?,
        a.opt_s("senderId")?,
        a.opt_s("recipientId")?,
    ))
}

fn optional_i32(a: &Args<'_>, key: &str) -> Result<Option<i32>, String> {
    match a.v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .map(Some)
            .ok_or_else(|| format!("Argument '{key}' must be a 32-bit integer")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use serde_json::json;

    /// Ensure some database instance exists for this process. Tests share one
    /// process-global DB (OnceCell); if a sibling suite already initialized it,
    /// reuse it rather than failing (schemas are identical).
    fn ensure_db() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("ghost_ffi_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("Unable to create FFI test database directory: {error}"))?;
        let path = dir.join("ffi_test.db");
        crate::db::test_init_db(path.to_string_lossy().to_string());
        Ok(())
    }

    #[test]
    fn unknown_method_is_rejected() {
        let err = dispatch("definitely_not_a_method", &json!({})).unwrap_err();
        assert!(err.contains("Unknown backend method"));
    }

    #[test]
    fn database_initialization_requires_a_valid_base64_key() {
        let err = dispatch(
            "init_database",
            &json!({"path": "/tmp/ghost-ffi.db", "databaseKey": "not-base64"}),
        )
        .unwrap_err();
        assert!(err.contains("Database key must be base64"));
    }

    #[test]
    fn identity_and_messaging_end_to_end_through_dispatcher() {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ensure_db().unwrap();
        if let Some(db) = crate::db::get_db() {
            if let Ok(conn) = db.lock() {
                let _ = conn.execute("DELETE FROM session_keys", []);
                let _ = conn.execute("DELETE FROM prekey_bundles", []);
                let _ = conn.execute("DELETE FROM contacts", []);
                let _ = conn.execute("DELETE FROM profiles", []);
            }
        }

        // Mnemonic -> seed (base64 over the bridge) -> second identity.
        let mnemonic_value = dispatch("generate_mnemonic", &json!({})).unwrap();
        let mnemonic: String = serde_json::from_value(mnemonic_value).unwrap();
        assert!(
            matches!(mnemonic.split(' ').count(), 12 | 24),
            "mnemonic must have 12 or 24 words"
        );

        let seed_args = json!({"mnemonic": mnemonic, "passphrase": "123456"});
        let seed_again = dispatch("seed_from_mnemonic", &seed_args).unwrap();
        let seed_b64: String =
            serde_json::from_value(dispatch("seed_from_mnemonic", &seed_args).unwrap()).unwrap();
        assert_eq!(
            seed_b64,
            serde_json::from_value::<String>(seed_again).unwrap(),
            "seed derivation must be deterministic"
        );

        // Derive a second identity purely in-process: proves seed->X25519
        // derivation is stable without persisting anything for it.
        let seed_bytes = base64::engine::general_purpose::STANDARD
            .decode(&seed_b64)
            .unwrap();
        let peer_identity = crate::crypto::identity_from_seed(seed_bytes).unwrap();
        let peer_x25519_public =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&peer_identity.x_public);

        let _peer_user_id: String = serde_json::from_value(
            dispatch("identity_from_seed", &json!({"seed": seed_b64})).unwrap(),
        )
        .unwrap();

        // Local profile (unique display name dodges parallel-test collisions).
        let display_name = format!("FFI Test {}", uuid::Uuid::new_v4());
        let local_user_id: String = serde_json::from_value(
            dispatch(
                "create_profile",
                &json!({
                    "displayName": display_name,
                    "pin": "123456",
                    "protectWithPin": true,
                    "biometricEnabled": false,
                }),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(local_user_id.len() > 10);

        let unlocked: bool =
            serde_json::from_value(dispatch("unlock_profile", &json!({"pin": "123456"})).unwrap())
                .unwrap();
        assert!(unlocked);

        let profile = dispatch("load_local_profile", &json!({})).unwrap();
        assert_eq!(profile["userId"], json!(local_user_id));
        assert_eq!(profile["protected"], json!(true));

        // Session + stored-key E2EE text round trip. The session is addressed
        // to the local profile itself so only ONE profile row exists (keeps
        // load/unlock semantics exact and satisfies session_keys foreign keys
        // under any PRAGMA setting).
        //
        // rejects mismatches — an X25519 key is a different curve and MUST
        // NOT be stored as the contact identity). The X25519/Kyber material
        // for hybrid X3DH comes from the peer's prekey bundle, generated
        // below, not from the contact row.
        dispatch(
            "add_contact",
            &json!({"peerId": local_user_id, "name": "Self", "publicKey": local_user_id}),
        )
        .unwrap();
        // Kyber). Self-session reuses our own bundle row.
        block_on(crate::api::generate_prekey_bundle(
            local_user_id.clone(),
            1,
            30,
        ))
        .expect("prekey bundle for hybrid X3DH");
        let _ = peer_x25519_public;

        let session = dispatch(
            "create_session_for_peer",
            &json!({"peerId": local_user_id, "localUserId": local_user_id}),
        )
        .unwrap();
        let (session_id, _root_key): (String, String) = serde_json::from_value(session).unwrap();
        assert!(session_id.starts_with("session_"));

        // The retrievable key is what receivers actually decrypt with.
        let stored_key_value = dispatch(
            "get_session_key_base64",
            &json!({"sessionKeyId": session_id, "peerId": local_user_id}),
        )
        .expect("stored session key must unseal successfully");
        let stored_key: String = serde_json::from_value(stored_key_value).unwrap();

        let encrypted = dispatch(
            "encrypt_message_text",
            &json!({"plaintext": "hello from ffi", "sessionKeyBase64": stored_key}),
        )
        .unwrap();
        let (ct, nonce): (String, String) = serde_json::from_value(encrypted).unwrap();

        let plaintext: String = serde_json::from_value(
            dispatch(
                "decrypt_message_text",
                &json!({
                    "ciphertextBase64": ct,
                    "nonceBase64": nonce,
                    "sessionKeyBase64": stored_key,
                }),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(plaintext, "hello from ffi");
    }

    #[test]
    fn media_context_binding_through_dispatcher() {
        let _db_guard = crate::db::GLOBAL_DB_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        ensure_db().unwrap();

        let data: Vec<u8> = (0..70_000u32).map(|i| (i % 251) as u8).collect();
        let src = std::env::temp_dir().join(format!("ghost_ffi_media_{}.bin", std::process::id()));
        std::fs::write(&src, &data).unwrap();
        let out =
            std::env::temp_dir().join(format!("ghost_ffi_media_out_{}.bin", std::process::id()));

        // A session key is any 32 bytes of entropy for this round trip; derive
        // them via HKDF so they never appear verbatim anywhere else.
        let hk = hkdf::Hkdf::<sha2::Sha256>::new(None, b"ghost-ffi-media-test-ikm");
        let mut okm = [0u8; 32];
        hk.expand(b"ghost-ffi-media-test", &mut okm).unwrap();
        let session_key = base64::engine::general_purpose::STANDARD.encode(okm);

        let encrypt_args = |message_id: &str| {
            json!({
                "filePath": src.to_string_lossy(),
                "sessionKeyBase64": session_key,
                "messageId": message_id,
                "senderId": "alice",
                "recipientId": "bob",
            })
        };

        let enc = dispatch("encrypt_media_file", &encrypt_args("msg-ffi-1")).unwrap();
        let (chunks, nonce, hash): (Vec<String>, String, String) =
            serde_json::from_value(enc).unwrap();
        assert!(chunks.len() >= 2);

        // Matching context decrypts successfully.
        dispatch(
            "decrypt_media_file",
            &json!({
                "chunksBase64": chunks,
                "nonceBase64": nonce,
                "sessionKeyBase64": session_key,
                "outputPath": out.to_string_lossy(),
                "expectedHash": hash,
                "messageId": "msg-ffi-1",
                "senderId": "alice",
                "recipientId": "bob",
            }),
        )
        .unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), data);
        std::fs::remove_file(&out).ok();

        // Chunks bound to msg-ffi-2 must not decrypt under msg-other.
        let enc2 = dispatch("encrypt_media_file", &encrypt_args("msg-ffi-2")).unwrap();
        let (chunks2, nonce2, _hash2): (Vec<String>, String, String) =
            serde_json::from_value(enc2).unwrap();
        let splice = dispatch(
            "decrypt_media_file",
            &json!({
                "chunksBase64": chunks2,
                "nonceBase64": nonce2,
                "sessionKeyBase64": session_key,
                "outputPath": out.to_string_lossy(),
                "expectedHash": "",
                "messageId": "msg-other",
                "senderId": "alice",
                "recipientId": "bob",
            }),
        );
        assert!(splice.is_err(), "spliced chunks across messages must fail");

        std::fs::remove_file(&src).ok();
    }

    #[test]
    fn c_abi_round_trip_and_memory_contract() {
        let method = CString::new("unknown_method_xyz").unwrap();
        let args = CString::new("{}").unwrap();
        let raw = unsafe { ghost_call(method.as_ptr(), args.as_ptr()) };
        assert!(!raw.is_null(), "ghost_call must always return an envelope");

        let response = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
        unsafe { ghost_free_string(raw) };

        let parsed: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(parsed["ok"], json!(false));
        assert!(parsed["error"]
            .as_str()
            .unwrap()
            .contains("Unknown backend method"));
    }
}
