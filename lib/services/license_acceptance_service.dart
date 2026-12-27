import 'dart:convert';

import 'package:crypto/crypto.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

/// Minimal storage contract so the acceptance record can be tested without
/// platform secure-storage plugins.
abstract interface class LicenseAcceptanceStorage {
  Future<String?> read(String key);
  Future<void> write(String key, String value);
}

class FlutterSecureLicenseAcceptanceStorage
    implements LicenseAcceptanceStorage {
  FlutterSecureLicenseAcceptanceStorage({FlutterSecureStorage? storage})
      : _storage = storage ?? const FlutterSecureStorage();

  final FlutterSecureStorage _storage;

  @override
  Future<String?> read(String key) => _storage.read(key: key);

  @override
  Future<void> write(String key, String value) =>
      _storage.write(key: key, value: value);
}

/// Stores a local, version-bound record of an explicit end-user action.
///
/// This record is technical evidence from this installation only. It does not
/// establish identity, legal capacity, representative approval, ownership, or
/// contractual enforceability.
class LicenseAcceptanceService {
  LicenseAcceptanceService({LicenseAcceptanceStorage? storage})
      : _storage =
            storage ?? FlutterSecureLicenseAcceptanceStorage();

  static const String licenseVersion = '1.0';
  static const String _recordKey = 'ghost.license.acceptance.record.v1';

  final LicenseAcceptanceStorage _storage;

  String digestFor(String licenseText) =>
      sha256.convert(utf8.encode(licenseText)).toString();

  Future<bool> hasAcceptedCurrentLicense(String licenseText) async {
    final raw = await _storage.read(_recordKey);
    if (raw == null || raw.isEmpty) return false;

    try {
      final decoded = jsonDecode(raw);
      if (decoded is! Map<String, dynamic>) return false;
      final acceptedAt = decoded['acceptedAtUtc'];
      if (decoded['licenseVersion'] != licenseVersion ||
          decoded['licenseSha256'] != digestFor(licenseText) ||
          decoded['action'] != 'explicit_acceptance' ||
          acceptedAt is! String ||
          DateTime.tryParse(acceptedAt) == null) {
        return false;
      }
      return true;
    } on FormatException {
      return false;
    }
  }

  Future<void> recordAcceptance(String licenseText) async {
    final record = <String, Object>{
      'schemaVersion': 1,
      'licenseVersion': licenseVersion,
      'licenseSha256': digestFor(licenseText),
      'acceptedAtUtc': DateTime.now().toUtc().toIso8601String(),
      'action': 'explicit_acceptance',
    };
    final encoded = jsonEncode(record);
    await _storage.write(_recordKey, encoded);

    // Read-after-write verification: never continue if persistence failed.
    final persisted = await _storage.read(_recordKey);
    if (persisted != encoded) {
      throw StateError('The license acceptance record could not be verified.');
    }
  }
}
