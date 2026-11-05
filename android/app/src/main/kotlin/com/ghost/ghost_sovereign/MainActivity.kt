package com.ghost.ghost_sovereign

import android.content.Intent
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.view.WindowManager
import androidx.lifecycle.Lifecycle
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.EventChannel
import io.flutter.plugin.common.MethodChannel
import java.util.Locale

class MainActivity : FlutterActivity() {
    private val channelName = "ghost_sovereign/flag_secure"
    private val speechChannelName = "ghost_sovereign/speech"
    private val speechEventsName = "ghost_sovereign/speech_events"
    private val integrityChannelName = "ghost_sovereign/integrity"

    private var recognizer: SpeechRecognizer? = null
    private var eventSink: EventChannel.EventSink? = null

    private var screenCapturePlugin: ScreenCapturePlugin? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)

        // Initialize screen capture plugin
        screenCapturePlugin = ScreenCapturePlugin(this, flutterEngine, lifecycle)

        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, channelName).setMethodCallHandler { call, result ->
            if (call.method == "setFlagSecure") {
                val enable = (call.argument<Boolean>("enable") ?: true)
                runOnUiThread {
                    if (enable) {
                        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    } else {
                        window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    }
                }
                result.success(null)
            } else {
                result.notImplemented()
            }
        }

        // Flutter invokes this after startup once the native channel is registered.
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, integrityChannelName).setMethodCallHandler { call, result ->
            if (call.method == "verifyIntegrity") {
                GhostSecurityManager.verifyIntegrityAsync(this) { failed ->
                    runOnUiThread {
                        result.success(!failed)
                    }
                }
            } else {
                result.notImplemented()
            }
        }

        EventChannel(flutterEngine.dartExecutor.binaryMessenger, speechEventsName).setStreamHandler(
            object : EventChannel.StreamHandler {
                override fun onListen(arguments: Any?, events: EventChannel.EventSink?) {
                    eventSink = events
                }

                override fun onCancel(arguments: Any?) {
                    eventSink = null
                }
            }
        )

        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, speechChannelName).setMethodCallHandler { call, result ->
            when (call.method) {
                "isAvailable" -> result.success(SpeechRecognizer.isRecognitionAvailable(this))
                "availableLocales" -> {
                    val tags = Locale.getAvailableLocales().map { it.toLanguageTag() }.distinct().sorted()
                    result.success(tags)
                }
                "startListening" -> {
                    if (!SpeechRecognizer.isRecognitionAvailable(this)) {
                        result.error("UNAVAILABLE", "No speech recognizer on this device", null)
                        return@setMethodCallHandler
                    }
                    val localeId = (call.argument<String>("localeId") ?: "en")
                    val partial = (call.argument<Boolean>("partialResults") ?: true)
                    startRecognition(localeId, partial, result)
                }
                "stopListening" -> {
                    try {
                        recognizer?.stopListening()
                        result.success(true)
                    } catch (e: Exception) {
                        result.error("STOP_FAILED", e.message, null)
                    }
                }
                "cancelListening" -> {
                    try {
                        recognizer?.cancel()
                        destroyRecognizer()
                        result.success(true)
                    } catch (e: Exception) {
                        result.error("CANCEL_FAILED", e.message, null)
                    }
                }
                else -> result.notImplemented()
            }
        }
    }

    private fun startRecognition(localeId: String, partial: Boolean, result: MethodChannel.Result) {
        destroyRecognizer()
        val speechRecognizer = SpeechRecognizer.createSpeechRecognizer(this)
        recognizer = speechRecognizer
        speechRecognizer.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) {}
            override fun onBeginningOfSpeech() {}
            override fun onRmsChanged(rmsdB: Float) {}
            override fun onBufferReceived(buffer: ByteArray?) {}
            override fun onEndOfSpeech() {}
            override fun onPartialResults(partialResults: Bundle?) {
                if (!partial) return
                val text = partialResults
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull() ?: return
                val conf = partialResults
                    .getFloatArray(SpeechRecognizer.CONFIDENCE_SCORES)
                    ?.firstOrNull()?.toDouble() ?: -1.0
                eventSink?.success(
                    mapOf(
                        "type" to "partial",
                        "text" to text,
                        "confidence" to conf,
                        "language" to localeId,
                    )
                )
            }

            override fun onResults(results: Bundle?) {
                val text = results
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull().orEmpty()
                val conf = results
                    ?.getFloatArray(SpeechRecognizer.CONFIDENCE_SCORES)
                    ?.firstOrNull()?.toDouble() ?: -1.0
                eventSink?.success(
                    mapOf(
                        "type" to "final",
                        "text" to text,
                        "confidence" to conf,
                        "language" to localeId,
                    )
                )
            }

            override fun onError(error: Int) {
                eventSink?.success(mapOf("type" to "error", "error" to speechErrorText(error)))
            }

            override fun onEvent(eventType: Int, params: Bundle?) {}
        })
        try {
            val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
                putExtra(
                    RecognizerIntent.EXTRA_LANGUAGE_MODEL,
                    RecognizerIntent.LANGUAGE_MODEL_FREE_FORM,
                )
                putExtra(RecognizerIntent.EXTRA_LANGUAGE, toJavaLocaleTag(localeId))
                putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, partial)
                putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
            }
            speechRecognizer.startListening(intent)
            result.success(true)
        } catch (e: Exception) {
            destroyRecognizer()
            result.error("START_FAILED", e.message, null)
        }
    }

    private fun destroyRecognizer() {
        try {
            recognizer?.destroy()
        } catch (_: Exception) {
        }
        recognizer = null
    }

    private fun toJavaLocaleTag(tag: String): String {
        // Accept 'en', 'en-US', 'ar_EG' → valid Java locale tag.
        return tag.trim().replace('_', '-').ifEmpty { "en" }
    }

    private fun speechErrorText(error: Int): String {
        return when (error) {
            SpeechRecognizer.ERROR_AUDIO -> "audio error"
            SpeechRecognizer.ERROR_CLIENT -> "client error"
            SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "missing RECORD_AUDIO permission"
            SpeechRecognizer.ERROR_NETWORK -> "network error"
            SpeechRecognizer.ERROR_NETWORK_TIMEOUT -> "network timeout"
            SpeechRecognizer.ERROR_NO_MATCH -> "no speech recognized"
            SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "recognizer busy"
            SpeechRecognizer.ERROR_SERVER -> "server error"
            SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "no speech input"
            else -> "recognition error $error"
        }
    }

    override fun onDestroy() {
        destroyRecognizer()
        screenCapturePlugin = null
        eventSink = null
        super.onDestroy()
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        screenCapturePlugin?.onActivityResult(requestCode, resultCode, data)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // P0: prevent screenshots / recents preview by default (Signal-grade)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
}
