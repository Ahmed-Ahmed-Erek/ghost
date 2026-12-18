import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/screens/lock/lock_screen.dart';

void main() {
  const secureChannel = MethodChannel('ghost_sovereign/flag_secure');

  setUp(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(secureChannel, (call) async => null);
  });

  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(secureChannel, null);
  });

  testWidgets('starts locked by default', (tester) async {
    await tester.pumpWidget(
      const ProviderScope(
        child: MaterialApp(
          home: LockScreen(child: Text('protected content')),
        ),
      ),
    );

    expect(find.text('Ghost Sovereign is locked'), findsOneWidget);
    expect(find.text('protected content'), findsNothing);
    expect(find.text('Unlock with PIN'), findsOneWidget);
  });

  testWidgets('allows a just-verified session to enter without a second PIN prompt', (tester) async {
    await tester.pumpWidget(
      const ProviderScope(
        child: MaterialApp(
          home: LockScreen(
            initiallyLocked: false,
            child: Text('protected content'),
          ),
        ),
      ),
    );

    expect(find.text('protected content'), findsOneWidget);
    expect(find.text('Ghost Sovereign is locked'), findsNothing);
  });
}
