import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/services/license_acceptance_service.dart';

class _MemoryAcceptanceStorage implements LicenseAcceptanceStorage {
  final Map<String, String> values = {};

  @override
  Future<String?> read(String key) async => values[key];

  @override
  Future<void> write(String key, String value) async {
    values[key] = value;
  }
}

void main() {
  group('LicenseAcceptanceService', () {
    const license = 'GHOST PROPRIETARY SOFTWARE\\nLicense version: 1.0 (initial version)\\nTerms';
    late _MemoryAcceptanceStorage storage;
    late LicenseAcceptanceService service;

    setUp(() {
      storage = _MemoryAcceptanceStorage();
      service = LicenseAcceptanceService(storage: storage);
    });

    test('does not report acceptance when no record exists', () async {
      expect(await service.hasAcceptedCurrentLicense(license), isFalse);
    });

    test('records and verifies an explicit acceptance', () async {
      await service.recordAcceptance(license);

      expect(await service.hasAcceptedCurrentLicense(license), isTrue);
      expect(storage.values, hasLength(1));
      expect(storage.values.values.single, contains('explicit_acceptance'));
      expect(storage.values.values.single, contains('licenseSha256'));
      expect(storage.values.values.single, contains('acceptedAtUtc'));
    });

    test('requires acceptance again when the license content changes', () async {
      await service.recordAcceptance(license);

      expect(
        await service.hasAcceptedCurrentLicense('$license\nUpdated'),
        isFalse,
      );
    });

    test('reads the version from the license metadata', () {
      expect(
        service.versionFor('License version: 2.4 (updated)\\nTerms'),
        '2.4',
      );
    });

    test('rejects malformed stored records', () async {
      storage.values['ghost.license.acceptance.record.v1'] = '{not-json';

      expect(await service.hasAcceptedCurrentLicense(license), isFalse);
    });
  });
}
