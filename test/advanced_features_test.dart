import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/providers/chat_provider.dart';
import 'package:ghost_sovereign/providers/groups_provider.dart'
    as groups_provider;
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/models/message.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:mockito/mockito.dart';
import 'package:mockito/annotations.dart';
import 'package:ghost_sovereign/providers/enhanced_messaging_provider.dart';

@GenerateMocks([RustService])
import 'advanced_features_test.mocks.dart';

void main() {
  group('Chat send error handling', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      when(
        mockRustService.stream,
      ).thenAnswer((_) => const Stream<SimMessage>.empty());
      when(
        mockRustService.receiptStream,
      ).thenAnswer((_) => const Stream<Map<String, String>>.empty());
      when(mockRustService.getMyPeerId()).thenAnswer((_) async => 'local-peer');
      when(
        mockRustService.sendTextAction(
          any,
          any,
          groupId: anyNamed('groupId'),
          selfDestruct: anyNamed('selfDestruct'),
        ),
      ).thenThrow(Exception('Sealed Sender is not implemented'));
      container = ProviderContainer(
        overrides: [rustServiceProvider.overrideWithValue(mockRustService)],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test(
      'send failure is propagated while marking the optimistic message failed',
      () async {
        final notifier = container.read(chatProvider.notifier);

        await expectLater(
          notifier.sendMessage('peer-id', 'hello'),
          throwsA(
            isA<Exception>().having(
              (error) => error.toString(),
              'message',
              contains('Sealed Sender is not implemented'),
            ),
          ),
        );
        expect(
          container.read(chatProvider).single.status,
          MessageStatus.failed,
        );
      },
    );
  });

  group('GroupsProvider Tests', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      container = ProviderContainer(
        overrides: [rustServiceProvider.overrideWithValue(mockRustService)],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test('GroupsProvider loads groups correctly', () async {
      // Arrange
      when(mockRustService.getGroups()).thenAnswer(
        (_) async => [
          GroupInfo(
            id: 'group_1',
            name: 'Test Group',
            members: List<String>.filled(5, 'member'),
            createdBy: 'creator',
            createdAt: DateTime.now().millisecondsSinceEpoch,
          ),
        ],
      );

      // Act
      final groups = await container.read(
        groups_provider.groupsProvider.future,
      );

      // Assert
      expect(groups, hasLength(1));
      expect(groups.first.groupName, 'Test Group');
      expect(groups.first.memberCount, 5);
    });

    test('GroupsNotifier creates group', () async {
      // Arrange
      when(mockRustService.createGroup(any, any)).thenAnswer(
        (_) async => GroupInfo(
          id: 'new_group_id',
          name: 'New Group',
          members: ['creator'],
          createdBy: 'creator',
          createdAt: DateTime.now().millisecondsSinceEpoch,
        ),
      );
      when(mockRustService.getGroups()).thenAnswer(
        (_) async => [
          GroupInfo(
            id: 'new_group_id',
            name: 'New Group',
            members: ['creator'],
            createdBy: 'creator',
            createdAt: DateTime.now().millisecondsSinceEpoch,
          ),
        ],
      );

      // Act
      final notifier = container.read(
        groups_provider.groupsNotifierProvider.notifier,
      );
      final groupId = await notifier.createGroup('New Group', []);

      // Assert
      expect(groupId, 'new_group_id');
      final state = container.read(groups_provider.groupsNotifierProvider);
      expect(state.value, hasLength(1));
    });
  });

  group('SavedMessagesProvider Tests', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      container = ProviderContainer(
        overrides: [rustServiceProvider.overrideWithValue(mockRustService)],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test('SavedMessagesNotifier saves message', () async {
      // Arrange
      when(
        mockRustService.saveMessageBookmark(any, any, any, any, any),
      ).thenAnswer((_) async {});

      // Act
      final notifier = container.read(savedMessagesNotifierProvider.notifier);
      await notifier.saveMessage(messageId: 'msg_1', tags: 'test,important');

      // Assert
      verify(
        mockRustService.saveMessageBookmark(
          'msg_1',
          any,
          any,
          'test,important',
          any,
        ),
      ).called(1);
    });

    test('SavedMessagesNotifier unsaves message', () async {
      // Arrange
      when(mockRustService.unsaveMessageBookmark(any)).thenAnswer((_) async {});

      // Act
      final notifier = container.read(savedMessagesNotifierProvider.notifier);
      await notifier.unsaveMessage('msg_1');

      // Assert
      verify(mockRustService.unsaveMessageBookmark('msg_1')).called(1);
    });
  });

  group('PinnedMessagesProvider Tests', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      container = ProviderContainer(
        overrides: [rustServiceProvider.overrideWithValue(mockRustService)],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test('PinnedMessagesNotifier pins message', () async {
      // Arrange
      when(mockRustService.pinMessage(any, any, any)).thenAnswer((_) async {});

      // Act
      final notifier = container.read(
        pinnedMessagesNotifierProvider('conv_1').notifier,
      );
      await notifier.pinMessage(messageId: 'msg_1');

      // Assert
      verify(mockRustService.pinMessage('conv_1', 'msg_1', any)).called(1);
    });

    test('PinnedMessagesNotifier unpins message', () async {
      // Arrange
      when(mockRustService.unpinMessage(any, any)).thenAnswer((_) async {});

      // Act
      final notifier = container.read(
        pinnedMessagesNotifierProvider('conv_1').notifier,
      );
      await notifier.unpinMessage('msg_1');

      // Assert
      verify(mockRustService.unpinMessage('conv_1', 'msg_1')).called(1);
    });
  });

  group('MessageThreadsProvider Tests', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      container = ProviderContainer(
        overrides: [rustServiceProvider.overrideWithValue(mockRustService)],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test('MessageThreadsNotifier creates thread', () async {
      // Arrange
      when(
        mockRustService.createMessageThread(any, any, any),
      ).thenAnswer((_) async => 'thread_1');

      // Act
      final notifier = container.read(
        messageThreadsNotifierProvider('conv_1').notifier,
      );
      final threadId = await notifier.createThread(
        rootMessageId: 'msg_1',
        title: 'Test Thread',
      );

      // Assert
      expect(threadId, 'thread_1');
    });
  });

  group('GroupCallsProvider Tests', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      container = ProviderContainer(
        overrides: [rustServiceProvider.overrideWithValue(mockRustService)],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test('GroupCallNotifier creates group call', () async {
      // Arrange
      when(
        mockRustService.createGroupCallSession(any, any, any, any, any, any),
      ).thenAnswer((_) async => 'call_1');
      when(
        mockRustService.getGroupCallSession(any),
      ).thenAnswer((_) async => null);

      // Act
      final notifier = container.read(groupCallNotifierProvider.notifier);
      final callId = await notifier.createCall(groupId: 'group_1');

      // Assert
      expect(callId, isNotEmpty);
      verify(
        mockRustService.createGroupCallSession(
          any,
          'group_1',
          any,
          5,
          false,
          true,
        ),
      ).called(1);
    });
  });

  group('AdvancedSearchProvider Tests', () {
    late ProviderContainer container;
    late MockRustService mockRustService;

    setUp(() {
      mockRustService = MockRustService();
      container = ProviderContainer(
        overrides: [rustServiceProvider.overrideWithValue(mockRustService)],
      );
    });

    tearDown(() {
      container.dispose();
    });

    test('AdvancedSearchNotifier performs search', () async {
      // Arrange
      when(
        mockRustService.searchMessagesAdvanced(
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
        ),
      ).thenAnswer((_) async => []);

      // Act
      final notifier = container.read(advancedSearchNotifierProvider.notifier);
      await notifier.search(query: 'test query');

      // Assert
      verify(
        mockRustService.searchMessagesAdvanced(
          'test query',
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          50,
          0,
        ),
      ).called(1);
    });

    test('AdvancedSearchNotifier creates filter', () async {
      // Arrange
      when(
        mockRustService.createSearchFilter(
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
          any,
        ),
      ).thenAnswer((_) async => 'filter_1');

      // Act
      final notifier = container.read(advancedSearchNotifierProvider.notifier);
      final filterId = await notifier.createFilter(
        name: 'My Filter',
        query: 'test',
      );

      // Assert
      expect(filterId, 'filter_1');
    });
  });
}
