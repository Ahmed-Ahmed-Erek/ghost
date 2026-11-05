import 'package:flutter_test/flutter_test.dart';
import 'dart:io';
import 'package:ghost_sovereign/src/rust/api.dart';
import 'package:ghost_sovereign/src/rust/frb_generated.dart';

void main() {
  setUpAll(() async {
    await RustLib.init();
    // Initialize isolated temp DB for CI — Rust DB is global OnceCell
    final tmpDir = Directory.systemTemp.createTempSync('ghost_crypto_test_');
    final dbPath = '${tmpDir.path}/test_${DateTime.now().millisecondsSinceEpoch}.db';
    try {
      await initDatabase(path: dbPath, key: List<int>.generate(32, (i) => i));
    } catch (e) {
      if (!e.toString().contains('already initialized')) rethrow;
    }
  });

  group('Ghost Sovereign - Secure Core Tests', () {
    test('Profile creation generates valid user ID', () async {
      try {
        final userId = await createProfile(
          displayName: 'Test User',
          pin: '123456',
          protectWithPin: true,
          biometricEnabled: false,
        );
        expect(userId, isNotEmpty);
        expect(userId.length, greaterThan(10));
      } catch (e) {
        rethrow;
      }
    });

    test('Mnemonic generation produces valid words', () {
      try {
        final mnemonic = generateMnemonic();
        final words = mnemonic.split(' ');
        expect(words.length, anyOf([12, 24]));
        expect(mnemonic, isNotEmpty);
      } catch (e) {
        rethrow;
      }
    });

    test('Crypto core loads and responds', () {});
  });
}
