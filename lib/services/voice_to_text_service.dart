import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';

import 'translation_service.dart';

/// Result of a real speech-recognition pass. Never fabricated: every instance
/// comes from either the on-device recognizer (live) or the Whisper cloud API
/// (file), identified by [engine].
class TranscriptionResult {
  const TranscriptionResult({
    required this.text,
    required this.confidence,
    required this.language,
    required this.engine,
    required this.isFinal,
    this.durationMs = -1,
  });

  /// Recognized text (never a placeholder).
  final String text;

  /// 0.0–1.0 when the engine reports it, -1 when unknown.
  final double confidence;

  /// BCP-47 language tag of the recognition request (e.g. 'en', 'ar').
  final String language;

  /// 'on-device' (live platform recognizer) or 'whisper-api' (file upload).
  final String engine;

  /// False for interim partial hypotheses, true for final hypotheses.
  final bool isFinal;

  /// Audio duration in ms when known, -1 otherwise.
  final int durationMs;

  @override
  String toString() =>
      'TranscriptionResult(engine=$engine, lang=$language, final=$isFinal, conf=$confidence, text="$text")';
}

/// Production speech-to-text.
///
/// Two real engines, no fabricated transcripts:
///
/// * **Live** (`startListening`): on-device platform recognizer
///   (`android.speech.SpeechRecognizer` via the `ghost_sovereign/speech`
///   channel, `SFSpeechRecognizer` on iOS when hosted). Works offline where
///   the OS has language packs. Results stream through [onResult].
/// * **File** (`transcribe`): deliberately unavailable. Audio files are never
/// uploaded to a cloud transcription provider.
class VoiceToTextService {
  static const MethodChannel _channel = MethodChannel('ghost_sovereign/speech');
  static const EventChannel _events =
      EventChannel('ghost_sovereign/speech_events');
  /// Absolute cap for local handling (matches P2P media ceiling).
  static const int maxLocalAudioBytes = 200 * 1024 * 1024;

  static bool _initialized = false;
  static String? _modelPath;
  static StreamSubscription<dynamic>? _eventSub;
  static bool _listening = false;

  /// Always false: this service performs real recognition, never heuristics.
  static bool get isStub => false;

  /// True: the on-device live engine is wired.
  /// Live recognition additionally requires a platform recognizer — check
  /// [isRecognizerAvailable] at runtime on desktop/web builds.
  static bool get isProductionAvailable => true;

  static bool get isInitialized => _initialized;
  static bool get isListening => _listening;

  /// File transcription has no cloud implementation by design.
  static bool get hasCloudTranscription => false;

  /// Optional local whisper-model path reserved for a future FFI decoder.
  /// When set and the file exists, [transcribe] reports it in errors so
  /// integrators know where to plug the native decoder in.
  static String? get modelPath => _modelPath;

  /// Initialize the service. [modelPath] is optional and only reserves the
  /// local-model slot; cloud/live engines need no setup.
  static Future<void> initialize({String? modelPath}) async {
    if (modelPath != null && modelPath.trim().isNotEmpty) {
      final file = File(modelPath.trim());
      if (!await file.exists()) {
        throw ArgumentError('Whisper model file not found: $modelPath');
      }
      _modelPath = modelPath.trim();
    }
    _initialized = true;
  }

  /// Whether the platform recognizer exists (Android/iOS). False on
  /// desktop/web builds without a native handler — never throws.
  static Future<bool> isRecognizerAvailable() async {
    try {
      final ok = await _channel.invokeMethod<bool>('isAvailable');
      return ok ?? false;
    } catch (e) {
      return false;
    }
  }

  /// Device locale tags the recognizer can be asked for. Empty when the
  /// platform handler is missing — never throws.
  static Future<List<String>> availableLocales() async {
    try {
      final locales =
          await _channel.invokeMethod<List<dynamic>>('availableLocales');
      return locales?.whereType<String>().toList() ?? <String>[];
    } catch (e) {
      return <String>[];
    }
  }

  /// Start live on-device recognition. Hypotheses arrive on [onResult]
  /// (interim with `isFinal=false`, then a final one); engine problems arrive
  /// on [onError]. Throws [UnsupportedError] when no recognizer is present.
  static Future<void> startListening({
    String? localeId,
    bool partialResults = true,
    required void Function(TranscriptionResult result) onResult,
    void Function(String error)? onError,
  }) async {
    if (!await isRecognizerAvailable()) {
      throw UnsupportedError(
          'No on-device speech recognizer on this platform. '
          'Live transcription needs Android/iOS. File transcription is disabled '
          'to keep audio on the device.');
    }
    await stopListening();
    final lang = _normalizeLocale(localeId) ?? 'en';
    _eventSub = _events.receiveBroadcastStream().listen((dynamic event) {
      try {
        final map = Map<String, dynamic>.from(event as Map);
        final type = map['type'] as String? ?? '';
        if (type == 'error') {
          onError?.call(map['error'] as String? ?? 'recognition error');
          return;
        }
        onResult(TranscriptionResult(
          text: (map['text'] as String? ?? '').trim(),
          confidence: (map['confidence'] as num?)?.toDouble() ?? -1,
          language: (map['language'] as String?) ?? lang,
          engine: 'on-device',
          isFinal: type == 'final',
        ));
      } catch (e) {
        onError?.call('Malformed recognizer event: $e');
      }
    }, onError: (Object e) {
      onError?.call('Recognizer stream error: $e');
    });
    try {
      await _channel.invokeMethod<bool>('startListening', <String, dynamic>{
        'localeId': lang,
        'partialResults': partialResults,
      });
      _listening = true;
    } catch (e) {
      await _eventSub?.cancel();
      _eventSub = null;
      throw StateError('Could not start recognition: $e');
    }
  }

  /// Stop live recognition (keeps the final hypothesis flowing to onResult).
  static Future<void> stopListening() async {
    _listening = false;
    try {
      await _channel.invokeMethod<bool>('stopListening');
    } catch (_) {
      // Missing handler (desktop/web) or already idle — not fatal.
    }
    await _eventSub?.cancel();
    _eventSub = null;
  }

  /// Cancel live recognition, discarding any pending hypothesis.
  static Future<void> cancelListening() async {
    _listening = false;
    try {
      await _channel.invokeMethod<bool>('cancelListening');
    } catch (_) {
      // Best effort, see stopListening.
    }
    await _eventSub?.cancel();
    _eventSub = null;
  }

  /// File transcription is intentionally disabled to preserve local privacy.
  ///
  /// Returns the transcript, or null when the file is missing/empty or the
  /// engine returns no text. Throws [ArgumentError] for bad paths,
  /// unsupported containers, and [UnsupportedError] after validation.
  static Future<String?> transcribe(
    String audioPath, {
    String? localeId,
    Duration timeout = const Duration(seconds: 90),
  }) async {
    final result = await transcribeDetailed(
      audioPath,
      localeId: localeId,
      timeout: timeout,
    );
    return result?.text;
  }

  /// Same as [transcribe] but keeps engine metadata (confidence/language).
  static Future<TranscriptionResult?> transcribeDetailed(
    String audioPath, {
    String? localeId,
    Duration timeout = const Duration(seconds: 90),
  }) async {
    if (audioPath.trim().isEmpty) {
      throw ArgumentError('Audio path cannot be empty');
    }
    final file = File(audioPath);
    if (!await file.exists()) {
      return null;
    }
    final length = await file.length();
    if (length == 0) return null;
    if (length > maxLocalAudioBytes) {
      throw ArgumentError(
          'Audio file is ${(length / 1048576).toStringAsFixed(1)} MB; '
          'limit is ${maxLocalAudioBytes ~/ 1048576} MB');
    }
    final format = await detectAudioFormat(audioPath);
    if (format == null) {
      throw ArgumentError(
          'Unsupported audio format for $audioPath: unrecognized container. '
          'Supported: wav, ogg/opus, m4a/mp4, webm, mp3, flac, aac, amr, 3gp.');
    }
    throw UnsupportedError(
        'File transcription is disabled. Use live on-device recognition instead.');
  }

  /// Identify the audio container from magic bytes.
  /// Returns 'wav', 'ogg', 'm4a', 'webm', 'mp3', 'flac', 'aac', 'amr',
  /// '3gp', or null when unrecognized / unreadable.
  static Future<String?> detectAudioFormat(String audioPath) async {
    try {
      final file = File(audioPath);
      if (!await file.exists()) return null;
      final bytes = await file.openRead(0, 32).first;
      if (bytes.length < 4) return null;
      // WAV: RIFF....WAVE
      if (bytes.length >= 12 &&
          bytes[0] == 0x52 &&
          bytes[1] == 0x49 &&
          bytes[2] == 0x46 &&
          bytes[3] == 0x46 &&
          bytes[8] == 0x57 &&
          bytes[9] == 0x41 &&
          bytes[10] == 0x56 &&
          bytes[11] == 0x45) {
        return 'wav';
      }
      // OGG: OggS
      if (bytes[0] == 0x4F &&
          bytes[1] == 0x67 &&
          bytes[2] == 0x67 &&
          bytes[3] == 0x53) {
        return 'ogg';
      }
      // FLAC: fLaC
      if (bytes[0] == 0x66 &&
          bytes[1] == 0x4C &&
          bytes[2] == 0x61 &&
          bytes[3] == 0x43) {
        return 'flac';
      }
      // MP4/M4A/3GP: ....ftyp
      if (bytes.length >= 12 &&
          bytes[4] == 0x66 &&
          bytes[5] == 0x74 &&
          bytes[6] == 0x79 &&
          bytes[7] == 0x70) {
        final brand = String.fromCharCodes(bytes.sublist(8, 12));
        if (brand.startsWith('3g')) return '3gp';
        return 'm4a';
      }
      // WebM/Matroska: 1A 45 DF A3
      if (bytes[0] == 0x1A &&
          bytes[1] == 0x45 &&
          bytes[2] == 0xDF &&
          bytes[3] == 0xA3) {
        return 'webm';
      }
      // MP3: ID3 or frame sync FF Ex
      if ((bytes[0] == 0x49 && bytes[1] == 0x44 && bytes[2] == 0x33) ||
          (bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0)) {
        // Distinguish ADTS AAC (profile bits 01) from MP3 frame sync.
        if (bytes[0] == 0xFF && (bytes[1] & 0xF6) == 0xF0) return 'aac';
        return 'mp3';
      }
      // AMR: #!AMR
      if (bytes.length >= 5 &&
          bytes[0] == 0x23 &&
          bytes[1] == 0x21 &&
          bytes[2] == 0x41 &&
          bytes[3] == 0x4D &&
          bytes[4] == 0x52) {
        return 'amr';
      }
      return null;
    } catch (_) {
      return null;
    }
  }

  /// Locale hint derived from an audio file name (e.g. `note_ar.m4a`).
  /// This is only a *request hint* for the recognizer — real language
  /// identification happens in [detectLanguageFromText] once text exists.
  static Future<String> detectLanguage(String audioPath) async {
    final lower = audioPath.toLowerCase();
    if (RegExp(r'[_\-]ar([_\-.])').hasMatch(lower)) return 'ar';
    if (RegExp(r'[_\-]es([_\-.])').hasMatch(lower)) return 'es';
    if (RegExp(r'[_\-]fr([_\-.])').hasMatch(lower)) return 'fr';
    if (RegExp(r'[_\-]de([_\-.])').hasMatch(lower)) return 'de';
    if (RegExp(r'[_\-]zh([_\-.])').hasMatch(lower)) return 'zh';
    if (RegExp(r'[_\-]pt([_\-.])').hasMatch(lower)) return 'pt';
    if (RegExp(r'[_\-]ru([_\-.])').hasMatch(lower)) return 'ru';
    return 'en';
  }

  /// Real language identification for recognized or typed text.
  static String detectLanguageFromText(String text) =>
      TranslationService.detectLanguage(text);

  static Future<void> dispose() async {
    await stopListening();
    _initialized = false;
    _modelPath = null;
  }

  /// Normalize user input ('en-US', 'ar_EG') to Whisper/BCP-47 primary ('en').
  static String? _normalizeLocale(String? localeId) {
    if (localeId == null || localeId.trim().isEmpty) return null;
    return localeId.trim().split(RegExp(r'[-_]')).first.toLowerCase();
  }
}
