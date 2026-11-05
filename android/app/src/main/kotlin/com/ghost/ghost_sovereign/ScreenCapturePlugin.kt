package com.ghost.ghost_sovereign

import android.content.Context
import android.content.Intent
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.plugin.common.MethodChannel.MethodCallHandler
import io.flutter.plugin.common.MethodChannel.Result

/**
 * Rejects the legacy capture endpoint instead of returning a camera stream as
 * if it were screen content. Android sharing is owned by flutter_webrtc's
 * getDisplayMedia implementation, which connects ScreenCapturerAndroid to its
 * VideoSource observer and registers the resulting VideoTrack with WebRTC.
 */
class ScreenCapturePlugin(
    context: Context,
    flutterEngine: FlutterEngine,
    private val lifecycle: Lifecycle
) : MethodCallHandler, DefaultLifecycleObserver {

    private val methodChannel = MethodChannel(
        flutterEngine.dartExecutor.binaryMessenger,
        "ghost_sovereign/screen_capture"
    )

    init {
        methodChannel.setMethodCallHandler(this)
        lifecycle.addObserver(this)
    }

    override fun onMethodCall(call: MethodCall, result: Result) {
        when (call.method) {
            "startCapture" -> result.error(
                "USE_WEBRTC_DISPLAY_CAPTURE",
                "Use flutter_webrtc getDisplayMedia to create a WebRTC screen track",
                null
            )
            "stopCapture" -> result.success(false)
            "isCapturing" -> result.success(false)
            else -> result.notImplemented()
        }
    }

    override fun onDestroy(owner: LifecycleOwner) {
        methodChannel.setMethodCallHandler(null)
        lifecycle.removeObserver(this)
    }

    fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) = Unit
}
