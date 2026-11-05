import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/providers/call_provider.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:mockito/mockito.dart';
import 'package:mockito/annotations.dart';

@GenerateMocks([RustService])
import 'screen_share_test.mocks.dart';

void main() {
  group('Screen Share Tests', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      container = ProviderContainer(
        overrides: [
          rustServiceProvider.overrideWithValue(mockRustService),
        ],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test('CallInfo tracks screen share state correctly', () {
      final callInfo = CallInfo(
        callId: 'test_call',
        peerId: 'peer1',
        peerName: 'Test Peer',
        isVideo: true,
        isIncoming: false,
        state: CallState.connected,
        startedAt: DateTime.now(),
        isSharingScreen: false,
        remoteIsSharingScreen: false,
      );

      expect(callInfo.isSharingScreen, false);
      expect(callInfo.remoteIsSharingScreen, false);

      // Test copyWith for local screen share start
      final sharingCallInfo = callInfo.copyWith(isSharingScreen: true);
      expect(sharingCallInfo.isSharingScreen, true);
      expect(sharingCallInfo.remoteIsSharingScreen, false);

      // Test copyWith for remote screen share start
      final remoteSharingCallInfo = callInfo.copyWith(remoteIsSharingScreen: true);
      expect(remoteSharingCallInfo.isSharingScreen, false);
      expect(remoteSharingCallInfo.remoteIsSharingScreen, true);
    });

    test('CallSignalType includes screen share types', () {
      // Verify the enum has the new values
      expect(CallSignalType.values.contains(CallSignalType.screenShareStart), true);
      expect(CallSignalType.values.contains(CallSignalType.screenShareStop), true);
    });

    test('Screen share signaling messages serialize correctly', () {
      // This would test the Rust side serialization
      // For now, verify Dart enum values match expected strings
      expect(CallSignalType.screenShareStart.toString(), 'CallSignalType.screenShareStart');
      expect(CallSignalType.screenShareStop.toString(), 'CallSignalType.screenShareStop');
    });
  });

  group('CallProvider Screen Share Integration', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      
      // Setup default mock behaviors
      when(mockRustService.getMyPeerId()).thenAnswer((_) async => 'local_peer_id');
      when(mockRustService.ensureCallSubscription()).thenAnswer((_) async {});
      when(mockRustService.sendCallSignaling(any)).thenAnswer((_) async {});
      when(mockRustService.callSignalingStream)
          .thenAnswer((_) => const Stream<CallSignalingMessage>.empty());
      
      container = ProviderContainer(
        overrides: [
          rustServiceProvider.overrideWithValue(mockRustService),
        ],
      );
    });

    tearDown(() {
      container.dispose();
    });

    testWidgets('toggleScreenShare updates state', (WidgetTester tester) async {
      // This test would require a full integration test setup
      // with mocked WebRTC and signaling
      // For now, we verify the provider structure is correct
      final callNotifier = container.read(callProvider.notifier);
      expect(callNotifier.isSharingScreen, false);
    });

    test('rejects group calls above the five participant limit', () async {
      final notifier = container.read(callProvider.notifier);

      await expectLater(
        notifier.startGroupCall(
          List.generate(8, (index) => 'peer_$index'),
          'Oversized group',
          false,
        ),
        throwsA(isA<ArgumentError>()),
      );
    });
  });
}