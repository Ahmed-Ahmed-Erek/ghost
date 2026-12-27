import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/services/license_acceptance_service.dart';
import 'package:ghost_sovereign/widgets/license_acceptance_gate.dart';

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
  TestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('blocks the child until the full license is accepted',
      (tester) async {
    final storage = _MemoryAcceptanceStorage();
    final service = LicenseAcceptanceService(storage: storage);
    final license = 'License version: 1.0\\n' +
        List<String>.generate(
      80,
      (index) => 'License clause $index',
    ).join('\n');

    await tester.pumpWidget(
      LicenseAcceptanceGate(
        service: service,
        licenseLoader: () async => license,
        child: const MaterialApp(home: Text('Application home')),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('Application home'), findsNothing);
    expect(find.text('GHOST License'), findsOneWidget);

    await tester.drag(
      find.byType(SingleChildScrollView),
      const Offset(0, -6000),
    );
    await tester.pumpAndSettle();

    final checkbox = tester.widget<CheckboxListTile>(
      find.byType(CheckboxListTile),
    );
    expect(checkbox.onChanged, isNotNull);

    await tester.tap(find.byType(CheckboxListTile));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Accept and continue'));
    await tester.pumpAndSettle();

    expect(find.text('Application home'), findsOneWidget);
    expect(await service.hasAcceptedCurrentLicense(license), isTrue);
  });

  testWidgets('fails closed when the license cannot be loaded',
      (tester) async {
    await tester.pumpWidget(
      LicenseAcceptanceGate(
        licenseLoader: () async => throw StateError('missing LICENSE'),
        child: const MaterialApp(home: Text('Application home')),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('Application home'), findsNothing);
    expect(find.text('The application remains blocked until this problem is resolved.'), findsOneWidget);
    expect(find.text('Retry'), findsOneWidget);
  });
}
