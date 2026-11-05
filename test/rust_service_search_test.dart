import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/frb_generated.dart';
import 'package:mockito/mockito.dart';

import 'advanced_features_test.mocks.dart';

class _SearchTokenRustApi implements RustLibApi {
  Future<String> Function(String word, String? conversationKeyB64)? onDerive;

  @override
  Future<String> crateApiDeriveSearchToken({
    required String word,
    String? conversationKeyB64,
  }) => onDerive!(word, conversationKeyB64);

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  late _SearchTokenRustApi rustApi;
  late RustService rustService;

  setUp(() {
    rustApi = _SearchTokenRustApi();
    RustLib.initMock(api: rustApi);
    rustService = RustService();
  });

  tearDown(RustLib.dispose);

  test('derives a token through Rust with the conversation key', () async {
    const conversationKey = 'MDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDA=';
    const expectedToken =
        '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef';
    rustApi.onDerive = (word, key) async {
      expect(word, 'hello');
      expect(key, conversationKey);
      return expectedToken;
    };

    await expectLater(
      rustService.deriveSearchToken(
        'hello',
        conversationKeyB64: conversationKey,
      ),
      completion(expectedToken),
    );
  });

  test('derives an unkeyed token through Rust without a conversation key',
      () async {
    const expectedToken =
        'abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789';
    rustApi.onDerive = (word, key) async {
      expect(word, 'hello');
      expect(key, isNull);
      return expectedToken;
    };

    await expectLater(
      rustService.deriveSearchToken('hello'),
      completion(expectedToken),
    );
  });

  test('propagates invalid conversation-key errors without a fallback',
      () async {
    const invalidKey = 'not-a-32-byte-key';
    final failure = FormatException('conversation key must be 32 bytes');
    var rustCalls = 0;
    rustApi.onDerive = (word, key) async {
      rustCalls++;
      expect(key, invalidKey);
      throw failure;
    };

    await expectLater(
      rustService.deriveSearchToken(
        'hello',
        conversationKeyB64: invalidKey,
      ),
      throwsA(same(failure)),
    );
    expect(rustCalls, 1);
  });

  test('propagates Rust binding failures asynchronously', () async {
    final failure = StateError('Rust binding unavailable');
    rustApi.onDerive = (word, key) => Future<String>.error(failure);

    await expectLater(
      rustService.deriveSearchToken('hello'),
      throwsA(same(failure)),
    );
  });

  test('Mockito service mocks expose asynchronous token derivation',
      () async {
    final mockService = MockRustService();
    when(
      mockService.deriveSearchToken('hello'),
    ).thenAnswer((_) async => 'opaque-token');

    await expectLater(
      mockService.deriveSearchToken('hello'),
      completion('opaque-token'),
    );
    verify(mockService.deriveSearchToken('hello')).called(1);
  });
}
