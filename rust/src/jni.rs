use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jbyteArray, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use log::{error, info, warn};
use std::sync::OnceLock;
use tokio::runtime::Runtime;
use zeroize::Zeroizing;

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

fn safe_get_string(
    env: &mut JNIEnv,
    input: &JString,
) -> Result<String, String> {
    env.get_string(input)
        .map(|java_string| java_string.into())
        .map_err(|error| format!("JNI string error: {error}"))
}

fn ensure_runtime() -> Result<(), String> {
    if RUNTIME.get().is_none() {
        let runtime =
            Runtime::new().map_err(|error| {
                format!("Failed to create Tokio runtime: {error}")
            })?;

        if RUNTIME.set(runtime).is_err() {
            return Err(
                "Tokio runtime was initialized concurrently"
                    .to_string(),
            );
        }
    }

    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_com_ghost_ghost_1sovereign_RustBridge_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    db_path: JString,
    db_key: jbyteArray,
) -> jboolean {
    let path = match safe_get_string(
        &mut env,
        &db_path,
    ) {
        Ok(value) => value,
        Err(error) => {
            error!("Database path conversion failed: {error}");
            return JNI_FALSE;
        }
    };

    let key_bytes =
        match env.convert_byte_array(&db_key) {
            Ok(bytes) => bytes,
            Err(error) => {
                error!(
                    "Database key conversion failed: {error}"
                );
                return JNI_FALSE;
            }
        };

    if key_bytes.len() != 32 {
        error!(
            "Database key must contain exactly 32 bytes"
        );
        return JNI_FALSE;
    }
    let key_bytes = Zeroizing::new(key_bytes);

    if let Err(error) = ensure_runtime() {
        error!("Rust runtime initialization failed: {error}");
        return JNI_FALSE;
    }

    let Some(runtime) = RUNTIME.get() else {
        error!("Rust runtime is unavailable");
        return JNI_FALSE;
    };

    if let Err(error) =
        runtime.block_on(crate::api::init_database_with_key_bytes(path, &key_bytes))
    {
        error!("Database initialization failed: {error}");
        JNI_FALSE
    } else {
        info!("Database initialization completed");
        JNI_TRUE
    }
}

#[no_mangle]
pub extern "system" fn Java_com_ghost_ghost_1sovereign_RustBridge_nativeTriggerWakeUp(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(notify) =
        crate::network::p2p::WAKE_NOTIFY.get()
    {
        notify.notify_one();
    } else {
        warn!("P2P wake notification handle is not initialized");
    }
}

/// Deprecated NTFY entry point — kept for ABI compat but no longer starts NTFY.
/// FCM wake-up (FIREBASE_JSON_B64) + P2P polling is the production path.
/// This stub logs and returns immediately; no network is started.
#[no_mangle]
pub extern "system" fn Java_com_ghost_ghost_1sovereign_RustBridge_nativeStartNtfyService(
    _env: JNIEnv,
    _class: JClass,
) {
    warn!("nativeStartNtfyService is deprecated — NTFY/UnifiedPush removed, FCM wake-up + P2P polling is active. No-op.");
}
