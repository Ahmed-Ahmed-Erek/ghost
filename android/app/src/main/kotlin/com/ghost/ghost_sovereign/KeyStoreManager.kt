package com.ghost.ghost_sovereign

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

object KeyStoreManager {
    private const val KEYSTORE = "AndroidKeyStore"
    private const val DB_KEY_ALIAS = "ghost.keystore.db_key"
    private const val IDENTITY_KEY_ALIAS = "ghost.keystore.identity_key"

    fun getDbKey(): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        if (!ks.containsAlias(DB_KEY_ALIAS)) {
            generateKey(DB_KEY_ALIAS)
        }
        return (ks.getEntry(DB_KEY_ALIAS, null) as KeyStore.SecretKeyEntry).secretKey
    }

    fun getIdentityKey(): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        if (!ks.containsAlias(IDENTITY_KEY_ALIAS)) {
            generateKey(IDENTITY_KEY_ALIAS)
        }
        return (ks.getEntry(IDENTITY_KEY_ALIAS, null) as KeyStore.SecretKeyEntry).secretKey
    }

    fun encryptData(alias: String, plaintext: ByteArray): Pair<ByteArray, ByteArray> {
        val key = getKey(alias)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(plaintext)
        return Pair(iv, ciphertext)
    }

    fun decryptData(alias: String, iv: ByteArray, ciphertext: ByteArray): ByteArray {
        val key = getKey(alias)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv))
        return cipher.doFinal(ciphertext)
    }

    private fun getKey(alias: String): SecretKey {
        val ks = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        return (ks.getEntry(alias, null) as KeyStore.SecretKeyEntry).secretKey
    }

    private fun generateKey(alias: String) {
        val keyGenerator = KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES, KEYSTORE
        )
        val builder = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setInvalidatedByBiometricEnrollment(true)
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.P) {
            builder.setUnlockedDeviceRequired(true)
        }
        // Prefer StrongBox hardware security module when available (Pixel, etc.)
        // isStrongBoxBacked requires API 28+ and hardware support; do not crash if unavailable.
        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.P) {
            try { builder.setIsStrongBoxBacked(true) } catch (_: Exception) { /* fallback to TEE */ }
        }
        keyGenerator.init(builder.build())
        keyGenerator.generateKey()
    }
}
