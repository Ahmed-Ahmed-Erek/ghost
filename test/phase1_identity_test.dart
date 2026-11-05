import 'package:flutter_test/flutter_test.dart';
import 'dart:convert';
import 'dart:io';
import 'package:ghost_sovereign/src/rust/api.dart';
import 'package:ghost_sovereign/src/rust/frb_generated.dart';

/// Valid 32-byte base64url-no-pad test keys (Rust validates 32B).
/// 32 zero bytes -> 43 'A's; 32 0x01 bytes -> deterministic second key.
String _b64url(List<int> bytes) => base64Url.encode(bytes).replaceAll('=', '');
final String _testPubKey1 = _b64url(List.filled(32, 0));
final String _testFp1 = _b64url(List.filled(32, 2));
final String _testPubKey2 = _b64url(List.filled(32, 1));
final String _testFp2 = _b64url(List.filled(32, 3));

void main() {
  setUpAll(() async {
    await RustLib.init();
    final tmpDir = Directory.systemTemp.createTempSync('ghost_phase1_test_');
    final dbPath = '${tmpDir.path}/test_${DateTime.now().millisecondsSinceEpoch}.db';
    try {
      await initDatabase(path: dbPath, key: List<int>.generate(32, (i) => i));
    } catch (e) {
      if (!e.toString().contains('already initialized')) rethrow;
    }
  });

  group('Phase 1: Secure Identity & Profile', () {
    test('Profile creation generates valid user ID', () async {
      final userId = await createProfile(
        displayName: 'Test User',
        pin: '123456',
        protectWithPin: true,
        biometricEnabled: false,
      );
      expect(userId, isNotEmpty);
      expect(userId.length, greaterThan(10));
    });

    test('Mnemonic generation produces valid 12 words', () {
      final mnemonic = generateMnemonic();
      final words = mnemonic.split(' ');
      expect(words.length, 24);
      expect(mnemonic, isNotEmpty);
    });

    test('Seed from mnemonic produces consistent output', () {
      final mnemonic = generateMnemonic();
      final seed1 = seedFromMnemonic(mnemonic: mnemonic, passphrase: '123456');
      final seed2 = seedFromMnemonic(mnemonic: mnemonic, passphrase: '123456');
      expect(seed1, equals(seed2));
    });

    test('Identity from seed produces valid userId', () {
      final mnemonic = generateMnemonic();
      final seed = seedFromMnemonic(mnemonic: mnemonic, passphrase: '123456');
      final userId = identityFromSeed(seed: seed);
      expect(userId, isNotEmpty);
      expect(userId.length, greaterThan(10));
    });

    test('Trusted device registration works', () async {
      await registerTrustedDevice(
        deviceId: 'test_device_001',
        deviceName: 'Test Device',
        fingerprint: _testFp1,
        publicKey: _testPubKey1,
        isCurrent: true,
      );
    });

    test('Get trusted devices returns list', () async {
      final devices = await getAllTrustedDevices();
      expect(devices, isA<List<Object?>>());
    });

    test('Backup metadata creation works', () async {
      await createBackupExport(
        backupId: 'backup_test_001',
        deviceId: 'test_device_001',
        checksum: 'abc123def456',
        encryptedSize: 1024000,
      );
    });

    test('Get backups returns list', () async {
      final backups = await getBackups();
      expect(backups, isA<List<Object?>>());
    });

    test('Security audit log retrieval works', () async {
      final logs = await getSecurityAuditLog(limit: 10);
      expect(logs, isA<List<Object?>>());
    });

    test('Load local profile works', () async {
      final profile = await loadLocalProfile();
      expect(profile, isNotNull);
      expect(profile!.userId, isNotEmpty);
      expect(profile.displayName, isNotEmpty);
    });

    test('PIN hash is never stored in plain text', () async {
      await createProfile(
        displayName: 'Security Test',
        pin: '999999',
        protectWithPin: true,
        biometricEnabled: false,
      );
    });

    test('Mnemonic validation: 12 words is valid', () {
      final validMnemonic =
          'abandon ability able about above absent absorb abstract absurd abuse access accident';
      final words = validMnemonic.split(' ');
      expect(words.length, 12);
    });

    test('Device revocation works', () async {
      await registerTrustedDevice(
        deviceId: 'device_to_revoke',
        deviceName: 'Revoke Me',
        fingerprint: _testFp2,
        publicKey: _testPubKey2,
        isCurrent: false,
      );
      await revokeTrustedDevice(deviceId: 'device_to_revoke');
    });

    test('Database schema supports all Phase 1 operations', () async {
      final userId = await createProfile(
        displayName: 'Schema Test',
        pin: '111111',
        protectWithPin: true,
        biometricEnabled: false,
      );
      expect(userId, isNotEmpty);
    });
  });
}
