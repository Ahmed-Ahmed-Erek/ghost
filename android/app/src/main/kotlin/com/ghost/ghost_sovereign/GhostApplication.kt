package com.ghost.ghost_sovereign

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Intent
import android.os.Build
import android.util.Log

class GhostApplication : Application() {
    companion object {
        private const val TAG = "GhostApplication"
        lateinit var instance: GhostApplication
            private set
    }

    override fun onCreate() {
        super.onCreate()
        instance = this
        Log.i(TAG, "Ghost Sovereign initializing")
        createNotificationChannels()
        try {
            RustBridge.ensureInitialized(this)
        } catch (e: Exception) {
            Log.e(TAG, "Initialization failed, exiting", e)
            throw RuntimeException("Rust initialization failed", e)
        }
        startForegroundService()
    }

    private fun createNotificationChannels() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val manager = getSystemService(NotificationManager::class.java)
            
            // WHY: migrate from old "ghost_ntfy_channel" to "ghost_foreground_v1"
            manager.deleteNotificationChannel("ghost_ntfy_channel")
            
            val channel = NotificationChannel(
                GhostForegroundService.CHANNEL_ID,
                "Ghost Network",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "P2P network background service"
                setShowBadge(false)
                enableVibration(false)
                setSound(null, null)
            }
            manager.createNotificationChannel(channel)
        }
    }

    private fun startForegroundService() {
        val intent = Intent(this, GhostForegroundService::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            startForegroundService(intent)
        } else {
            startService(intent)
        }
    }
}
