import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/services/ai_assistant_service.dart';
import 'package:ghost_sovereign/services/translation_service.dart';
import 'package:ghost_sovereign/services/voice_to_text_service.dart';

void main() {
  group('TranslationService', () {
    test('normalizes BCP-47 tags', () {
      expect(TranslationService.normalizeLang('es-ES'), 'es');
      expect(TranslationService.normalizeLang('zh_Hans'), 'zh');
      expect(TranslationService.normalizeLang('PT-br'), 'pt');
    });

    test('offline dictionary covers greetings', () {
      expect(TranslationService.translateOffline('hello', targetLang: 'es'),
          'hola');
      expect(TranslationService.translateOffline('hello', targetLang: 'fr'),
          'bonjour');
      expect(TranslationService.translateOffline('thanks', targetLang: 'de'),
          'danke');
      expect(TranslationService.translateOffline('hello', targetLang: 'ar'),
          'مرحبا');
      expect(TranslationService.translateOffline('hello', targetLang: 'zh'),
          '你好');
    });

    test('english target returns input unchanged', () async {
      expect(await TranslationService.translate('Hello there',
          targetLang: 'en'), 'Hello there');
    });

    test('unknown language tags original instead of throwing', () {
      expect(
          TranslationService.translateOffline('hello', targetLang: 'xx'),
          'hello [xx]');
    });

    test('empty input throws ArgumentError', () {
      expect(() => TranslationService.translateOffline(''),
          throwsArgumentError);
    });

    test('detects scripts and latin languages', () {
      expect(
          TranslationService.detectLanguage('مرحبا كيف حالك'), 'ar');
      expect(TranslationService.detectLanguage('你好世界'), 'zh');
      expect(TranslationService.detectLanguage('Привет как дела'), 'ru');
      expect(TranslationService.detectLanguage(
          'Bonjour, merci pour votre aide avec tout cela'), 'fr');
      expect(TranslationService.detectLanguage(
          'Hola, gracias por todo esto para nosotros'), 'es');
      expect(TranslationService.detectLanguage('Just a plain message'), 'en');
      expect(TranslationService.detectLanguage(''), 'en');
    });

    test('offline languages are advertised', () {
      final langs = TranslationService.offlineLanguages;
      expect(langs, containsAll(['es', 'fr', 'de', 'ar', 'zh']));
    });
  });

  group('AiAssistantService', () {
    test('summarizeLocal keeps order and honors maxSentences', () {
      const text = 'The ghost protocol routes messages over libp2p. '
          'Quantum resistance comes from ML-KEM key exchange. '
          'Discovery happens only through QR codes. '
          'Backups are encrypted with Argon2 derived keys.';
      final summary = AiAssistantService.summarizeLocal(text, maxSentences: 2);
      expect(summary.split(RegExp(r'(?<=[.!?])\s+')).length, 2);
      // Original order preserved: first sentence leads.
      expect(summary.startsWith('The ghost protocol'), isTrue);
    });

    test('summarizeLocal returns short text as-is', () {
      expect(AiAssistantService.summarizeLocal('Hello world.'),
          'Hello world.');
    });

    test('summarize rejects empty input', () {
      expect(() => AiAssistantService.summarize(' '), throwsArgumentError);
    });

    test('suggestRepliesLocal covers intents, max 3', () {
      final greeting = AiAssistantService.suggestRepliesLocal('Hello there!');
      expect(greeting.length, lessThanOrEqualTo(3));
      expect(greeting.join(' '), contains('Hello!'));

      final meeting =
          AiAssistantService.suggestRepliesLocal('Can we schedule a call?');
      expect(meeting.join(' '), contains('what time'));

      final thanks = AiAssistantService.suggestRepliesLocal('Thanks a lot');
      expect(thanks, contains("You're welcome!"));

      final fallback = AiAssistantService.suggestRepliesLocal('xyzzy plugh');
      expect(fallback.length, 3);
    });

    test('summarizeChannel handles empty and real input', () async {
      expect(await AiAssistantService.summarizeChannel([]),
          'No messages to summarize.');
      final digest = await AiAssistantService.summarizeChannel(
          ['Hello team, the release is ready.', 'Please review the notes.']);
      expect(digest, isNotEmpty);
    });
  });

  group('VoiceToTextService', () {
    test('is a real service, not a stub', () {
      expect(VoiceToTextService.isStub, isFalse);
      expect(VoiceToTextService.isProductionAvailable, isTrue);
      expect(VoiceToTextService.hasCloudTranscription, isFalse);
    });

    test('missing model path throws on initialize', () async {
      await expectLater(
          VoiceToTextService.initialize(
              modelPath: '/nonexistent/whisper-model.bin'),
          throwsArgumentError);
    });

    test('detects audio containers from magic bytes', () async {
      final dir = Directory.systemTemp.createTempSync('ghost_voice_test_');
      try {
        Future<String> write(List<int> header) async {
          final f = File(
              '${dir.path}/s${header.hashCode.abs()}.bin');
          await f.writeAsBytes(header);
          return f.path;
        }

        final wav = await write([
          0x52, 0x49, 0x46, 0x46, 0x24, 0x00, 0x00, 0x00,
          0x57, 0x41, 0x56, 0x45, ...List.filled(32, 0),
        ]);
        expect(await VoiceToTextService.detectAudioFormat(wav), 'wav');

        final ogg = await write(
            [0x4F, 0x67, 0x67, 0x53, ...List.filled(28, 0)]);
        expect(await VoiceToTextService.detectAudioFormat(ogg), 'ogg');

        final mp3 = await write(
            [0x49, 0x44, 0x33, 0x04, ...List.filled(28, 0)]);
        expect(await VoiceToTextService.detectAudioFormat(mp3), 'mp3');

        final flac = await write(
            [0x66, 0x4C, 0x61, 0x43, ...List.filled(28, 0)]);
        expect(await VoiceToTextService.detectAudioFormat(flac), 'flac');

        final junk = await write(List.filled(32, 7));
        expect(await VoiceToTextService.detectAudioFormat(junk), isNull);
        expect(
            await VoiceToTextService.detectAudioFormat(
                '${dir.path}/missing.bin'),
            isNull);
      } finally {
        dir.deleteSync(recursive: true);
      }
    });

    test('transcribe validates input and never fabricates', () async {
      await expectLater(VoiceToTextService.transcribe(' '),
          throwsArgumentError);
      expect(await VoiceToTextService.transcribe('/nonexistent/a.wav'),
          isNull);

      final dir = Directory.systemTemp.createTempSync('ghost_voice_tx_');
      try {
        final junk = File('${dir.path}/junk.bin')
          ..writeAsBytesSync(List.filled(64, 7));
        // Unsupported container -> ArgumentError (no fake transcript).
        await expectLater(
            VoiceToTextService.transcribe(junk.path), throwsArgumentError);

        final wav = File('${dir.path}/note.wav')
          ..writeAsBytesSync([
            0x52, 0x49, 0x46, 0x46, 0x24, 0x00, 0x00, 0x00,
            0x57, 0x41, 0x56, 0x45, ...List.filled(100, 0),
          ]);
        // Valid container but no cloud key in test builds -> honest error.
        await expectLater(
            VoiceToTextService.transcribe(wav.path), throwsUnsupportedError);
      } finally {
        dir.deleteSync(recursive: true);
      }
    });

    test('audio filename hint prefers explicit tags', () async {
      expect(await VoiceToTextService.detectLanguage('note_ar.m4a'), 'ar');
      expect(await VoiceToTextService.detectLanguage('memo-fr.mp3'), 'fr');
      expect(await VoiceToTextService.detectLanguage('plain.wav'), 'en');
      expect(VoiceToTextService.detectLanguageFromText('مرحبا'), 'ar');
    });
  });
}
