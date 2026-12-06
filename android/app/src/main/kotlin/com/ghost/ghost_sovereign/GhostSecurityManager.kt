package com.ghost.ghost_sovereign

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import com.google.android.play.core.integrity.IntegrityManagerFactory
import com.google.android.play.core.integrity.IntegrityTokenRequest
import com.google.android.gms.tasks.Tasks
import java.io.File
import java.net.ServerSocket
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.system.exitProcess

object GhostSecurityManager {
    private const val KEYSTORE_PROVIDER = "AndroidKeyStore"
    private const val MASTER_KEY_ALIAS = "ghost.keystore.master_key_v1"
    private const val GCM_TAG_LENGTH = 128

    // Real Play Integrity — authoritative signal. Local heuristics are defense-in-depth.
    // NOTE: Cloud project number must be set via BuildConfig or manifest metadata.
    // For dev builds, allowlist via `ghost.development.whitelisted` system property.
    private fun playIntegrityEnforced(): Boolean {
        return try {
            BuildConfig.GHOST_PLAY_INTEGRITY_ENABLED
        } catch (_: Exception) {
            false
        }
    }

    fun verify(context: Context): Boolean {
        if (!playIntegrityEnforced()) return true
        if (isDevelopmentWhitelisted(context)) return true
        if (isDeviceRooted() || isEmulator() || isFridaRunning()) return false
        return !isPlayIntegrityFailed(context)
    }

    fun isDevelopmentWhitelisted(context: Context): Boolean {
        return try {
            val isCi = System.getenv("CI") == "true" || System.getenv("GITHUB_ACTIONS") == "true"
            val isDebug = BuildConfig.DEBUG
            isDebug && isCi
        } catch (_: Exception) { false }
    }

    /**
     * Real Play Integrity verification — must be called with Application context
     * after app start (e.g., from RustBridge or MainActivity).
     * Returns true if device **fails** integrity (should block messaging), false if passes.
     * Fails closed: on API unavailable / network failure, returns true unless whitelisted.
     */
    fun verifyIntegrityAsync(context: Context, onResult: (Boolean) -> Unit) {
        if (!playIntegrityEnforced()) {
            onResult(false)
            return
        }
        if (isDevelopmentWhitelisted(context)) {
            onResult(false)
            return
        }
        try {
            val manager = IntegrityManagerFactory.create(context)
            val cloudProjectNumber = try { BuildConfig.GHOST_CLOUD_PROJECT_NUMBER } catch (_: Exception) { 0L }
            val request = IntegrityTokenRequest.builder()
                .setCloudProjectNumber(cloudProjectNumber)
                .build()
            manager.requestIntegrityToken(request)
                .addOnSuccessListener { response ->
                    val token = response.token()
                    if (token.isNullOrEmpty()) {
                        Log.e("GhostSecurity", "Play Integrity: empty token — failing closed")
                        onResult(true)
                    } else {
                        Log.e("GhostSecurity", "Play Integrity token cannot be verified server-side without the verifier contract — failing closed")
                        onResult(true)
                    }
                }
                .addOnFailureListener { e ->
                    Log.e("GhostSecurity", "Play Integrity API failed: ${e.message}", e)
                    val shouldFailClosed = !isDevelopmentWhitelisted(context)
                    if (shouldFailClosed) {
                        Log.e("GhostSecurity", "Failing closed due to Integrity API failure")
                    }
                    onResult(shouldFailClosed)
                }
        } catch (e: Exception) {
            Log.e("GhostSecurity", "Play Integrity setup failed: ${e.message}", e)
            onResult(!isDevelopmentWhitelisted(context))
        }
    }

    /**
     * Synchronous Play Integrity check for use in background Award — blocks up to 5s.
     * Used by `enforceDeviceIntegrity` when context is available. Fails closed.
     */
    fun isPlayIntegrityFailed(context: Context): Boolean {
        if (!playIntegrityEnforced()) return false
        if (isDevelopmentWhitelisted(context)) return false
        return try {
            val manager = IntegrityManagerFactory.create(context)
            val cloudProjectNumber = try { BuildConfig.GHOST_CLOUD_PROJECT_NUMBER } catch (_: Exception) { 0L }
            val request = IntegrityTokenRequest.builder().setCloudProjectNumber(cloudProjectNumber).build()
            val task = manager.requestIntegrityToken(request)
            val response = Tasks.await(task, 5, TimeUnit.SECONDS)
            val token = response.token()
            if (token.isNullOrEmpty()) {
                Log.e("GhostSecurity", "Play Integrity: empty token — failing closed")
                true
            } else {
                Log.e("GhostSecurity", "Play Integrity token cannot be verified server-side without the verifier contract — failing closed")
                true
            }
        } catch (e: Exception) {
            Log.e("GhostSecurity", "Play Integrity sync check failed: ${e.message}", e)
            !isDevelopmentWhitelisted(context)
        }
    }

    // REMOVED: unconditional stub that returned false — now fails closed via context-aware check.
    // All callers must use isPlayIntegrityFailed(context) or verifyIntegrityAsync(context).
    // If Context unavailable, we fail closed unless explicitly whitelisted for CI/dev.

    private fun isDeviceRooted(): Boolean {
        return try {
            val suPaths = listOf(
                "/system/bin/su", "/system/xbin/su", "/system/sbin/su",
                "/sbin/su", "/vendor/bin/su", "/su/bin/su", "/data/local/xbin/su",
                "/data/local/bin/su", "/data/local/su", "/system/sd/xbin/su",
                "/system/bin/failsafe/su"
            )
            // P1-9: Do NOT rely on `pm list packages` via shell (requires root, unreliable,
            // and bypassable). Instead check for existence of known root APK files and
            // system properties. Play Integrity remains the source of truth.
            val rootApkPaths = listOf(
                "/system/app/Superuser.apk", "/system/app/SuperUser.apk",
                "/system/app/Magisk.apk", "/data/app/com.topjohnwu.magisk*"
            )
            val hasRootApk = rootApkPaths.any { path ->
                // Wildcard check for magisk: any matching dir exists
                if (path.contains("*")) File("/data/app").listFiles()?.any { it.name.startsWith("com.topjohnwu.magisk") } == true else File(path).exists()
            }
            val buildTags = Build.TAGS?.contains("test-keys") == true
            suPaths.any { File(it).exists() } ||
            hasRootApk ||
            buildTags ||
            File("/system/bin/sh").canWrite() ||
            File("/system/xbin/sh").canWrite()
        } catch (e: Exception) {
            false
        }
    }
    
    private fun isEmulator(): Boolean {
        return try {
            // P1-9: Remove false-positive `com.android.vending` check — many real devices
            // have Play Store, but CI emulators also have it, and some AOSP devices do not.
            Build.FINGERPRINT.contains("generic") ||
            Build.FINGERPRINT.contains("unknown") ||
            Build.MODEL.contains("google_sdk") ||
            Build.MODEL.contains("Emulator") ||
            Build.MODEL.contains("Android SDK built for") ||
            Build.MANUFACTURER.contains("Genymotion") ||
            (Build.BRAND == "generic" && Build.DEVICE == "generic") ||
            "goldfish" == Build.HARDWARE ||
            "ranchu" == Build.HARDWARE ||
            File("/sys/qemu_trace").exists() ||
            File("/system/bin/qemu-props").exists() ||
            System.getProperty("ro.kernel.qemu") == "1" ||
            System.getProperty("ro.hardware").orEmpty().contains("goldfish") ||
            System.getProperty("ro.hardware").orEmpty().contains("ranchu")
        } catch (e: Exception) {
            false
        }
    }
    
    private fun isFridaRunning(): Boolean {
        return try {
            val fridaPorts = intArrayOf(27042, 27043, 27044, 27045)
            val fridaFiles = listOf(
                "/data/local/tmp/frida-server",
                "/data/local/tmp/frida",
                "/data/local/frida-server",
                "/system/bin/frida-server",
                "/system/xbin/frida-server"
            )
            fridaFiles.any { File(it).exists() } ||
            fridaPorts.any { port ->
                try {
                    java.net.Socket().use { socket ->
                        socket.connect(java.net.InetSocketAddress("127.0.0.1", port), 100)
                    }
                    true
                } catch (_: Exception) {
                    false
                }
            }
        } catch (e: Exception) {
            false
        }
    }
    
    private fun isPackageInstalled(packageName: String): Boolean {
        return try {
            val process = Runtime.getRuntime().exec(arrayOf("pm", "list", "packages", packageName))
            val output = process.inputStream.bufferedReader().readText()
            process.waitFor()
            output.contains(packageName)
        } catch (e: Exception) {
            false
        }
    }

    private fun killProcessSafely(): Nothing {
        android.os.Process.killProcess(android.os.Process.myPid())
        exitProcess(1)
    }

    /**
     * Decryption must never mint a replacement key. A missing or invalidated
     * Android Keystore alias means the wrapped database key cannot be opened;
     * fail closed and preserve the encrypted database for recovery.
     */
    internal fun requireExistingMasterKey(aliasExists: Boolean) {
        if (!aliasExists) {
            throw GeneralSecurityException(
                "Database master key is missing; refusing to generate a replacement for existing encrypted data",
            )
        }
    }

    internal fun getExistingMasterKey(): SecretKey {
        val keyStore = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        requireExistingMasterKey(keyStore.containsAlias(MASTER_KEY_ALIAS))
        val entry = keyStore.getEntry(MASTER_KEY_ALIAS, null) as? KeyStore.SecretKeyEntry
            ?: throw GeneralSecurityException("Database master key entry is unavailable")
        return entry.secretKey
    }

    @Synchronized
    fun getOrGenerateMasterKey(): SecretKey {
        var keyStore = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        if (!keyStore.containsAlias(MASTER_KEY_ALIAS)) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                try {
                    generateMasterKey(useStrongBox = true)
                } catch (e: android.security.keystore.StrongBoxUnavailableException) {
                    // StrongBox is optional hardware. Retry only this specific failure
                    // in Android Keystore's TEE; never fall back to software keys.
                    Log.w(
                        "GhostSecurity",
                        "StrongBox unavailable for the database master key; retrying with Android Keystore TEE.",
                        e,
                    )
                    keyStore = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
                    // A failed StrongBox request may still have created the alias.
                    // Never delete an existing alias: it may protect user data.
                    if (!keyStore.containsAlias(MASTER_KEY_ALIAS)) {
                        generateMasterKey(useStrongBox = false)
                    }
                }
            } else {
                generateMasterKey(useStrongBox = false)
            }
        }

        keyStore = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        return (keyStore.getEntry(MASTER_KEY_ALIAS, null) as KeyStore.SecretKeyEntry).secretKey
    }

    private fun generateMasterKey(useStrongBox: Boolean) {
        val keyGenerator = KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES,
            KEYSTORE_PROVIDER,
        )
        val builder = KeyGenParameterSpec.Builder(
            MASTER_KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setInvalidatedByBiometricEnrollment(true)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            // Android documents key-access bugs for this flag on Android 12–14.
            // Keep the device-unlocked restriction on API 28–30 and API 35+ only.
            if (
                Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM
            ) {
                builder.setUnlockedDeviceRequired(true)
            }
            if (useStrongBox) {
                builder.setIsStrongBoxBacked(true)
            }
        }

        keyGenerator.init(builder.build())
        keyGenerator.generateKey()
    }

    fun encryptData(plaintext: ByteArray): Pair<ByteArray, ByteArray> {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, getOrGenerateMasterKey())
        return Pair(cipher.iv, cipher.doFinal(plaintext))
    }

    fun decryptData(iv: ByteArray, ciphertext: ByteArray): ByteArray {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, getExistingMasterKey(), GCMParameterSpec(GCM_TAG_LENGTH, iv))
        return cipher.doFinal(ciphertext)
    }
}
