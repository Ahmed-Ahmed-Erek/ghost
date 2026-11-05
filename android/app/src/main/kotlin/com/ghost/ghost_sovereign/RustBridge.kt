package com.ghost.ghost_sovereign

import android.content.Context
import android.util.Base64
import android.util.Log
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.SecureRandom

object RustBridge {
    private const val TAG = "RustBridge"

    private const val PREFS_NAME = "ghost_secure_prefs"
    private const val DB_KEY_IV = "db_key_iv"
    private const val DB_KEY_CIPHERTEXT = "db_key_ciphertext"

    @Volatile
    private var isInitialized = false

    external fun nativeInit(
        dbPath: String,
        dbKey: ByteArray,
    ): Boolean

    external fun nativeTriggerWakeUp()

    external fun nativeStartNtfyService()

    @Throws(GeneralSecurityException::class)
    fun ensureInitialized(context: Context) {
        if (isInitialized) {
            return
        }

        synchronized(this) {
            if (isInitialized) {
                return
            }

            System.loadLibrary("ghost_sovereign_core")

            val databaseDirectory =
                context.getDatabasePath("ghost_sovereign.db").parentFile
                    ?: throw IOException("Database directory is unavailable")
            if (!databaseDirectory.isDirectory && !databaseDirectory.mkdirs()) {
                throw IOException("Unable to create database directory")
            }
            val dbPath =
                context.getDatabasePath("ghost_sovereign.db").absolutePath

            val dbKey = loadOrCreateDatabaseKey(context)

            try {
                if (!nativeInit(dbPath, dbKey)) {
                    throw GeneralSecurityException("Rust database initialization failed")
                }
                isInitialized = true

                Log.i(
                    TAG,
                    "Rust backend initialized successfully",
                )
            } finally {
                dbKey.fill(0)
            }
        }
    }

    @Throws(GeneralSecurityException::class)
    private fun loadOrCreateDatabaseKey(
        context: Context,
    ): ByteArray {
        val prefs =
            context.getSharedPreferences(
                PREFS_NAME,
                Context.MODE_PRIVATE,
            )

        val storedIv =
            prefs.getString(DB_KEY_IV, null)

        val storedCiphertext =
            prefs.getString(DB_KEY_CIPHERTEXT, null)

        if (storedIv != null && storedCiphertext != null) {
            val iv = Base64.decode(
                storedIv,
                Base64.NO_WRAP,
            )

            val ciphertext = Base64.decode(
                storedCiphertext,
                Base64.NO_WRAP,
            )

            return try {
                GhostSecurityManager.decryptData(
                    iv,
                    ciphertext,
                )
            } finally {
                iv.fill(0)
                ciphertext.fill(0)
            }
        }

        val databaseKey = ByteArray(32)

        SecureRandom().nextBytes(databaseKey)

        return try {
            val encrypted =
                GhostSecurityManager.encryptData(databaseKey)

            val committed =
                prefs.edit()
                    .putString(
                        DB_KEY_IV,
                        Base64.encodeToString(
                            encrypted.first,
                            Base64.NO_WRAP,
                        ),
                    )
                    .putString(
                        DB_KEY_CIPHERTEXT,
                        Base64.encodeToString(
                            encrypted.second,
                            Base64.NO_WRAP,
                        ),
                    )
                    .commit()

            if (!committed) {
                throw GeneralSecurityException(
                    "Failed to persist encrypted database key",
                )
            }

            databaseKey.copyOf()
        } finally {
            databaseKey.fill(0)
        }
    }
}
