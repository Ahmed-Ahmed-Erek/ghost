import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    as frb;
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

class MessageThread {
  final String threadId;
  final String rootMessageId;
  final String conversationId;
  final String? title;
  final int participantCount;
  final DateTime lastActivityAt;
  final bool isArchived;
  final DateTime createdAt;
  final DateTime updatedAt;

  MessageThread({
    required this.threadId,
    required this.rootMessageId,
    required this.conversationId,
    this.title,
    required this.participantCount,
    required this.lastActivityAt,
    required this.isArchived,
    required this.createdAt,
    required this.updatedAt,
  });

  factory MessageThread.fromRust(
    String threadId,
    String rootMessageId,
    String conversationId,
    String? title,
    frb.PlatformInt64 participantCount,
    frb.PlatformInt64 lastActivityAt,
    frb.PlatformInt64 isArchived,
    frb.PlatformInt64 createdAt,
    frb.PlatformInt64 updatedAt,
  ) {
    return MessageThread(
      threadId: threadId,
      rootMessageId: rootMessageId,
      conversationId: conversationId,
      title: title,
      participantCount: participantCount.toInt(),
      lastActivityAt: DateTime.fromMillisecondsSinceEpoch(
        lastActivityAt.toInt(),
      ),
      isArchived: isArchived.toInt() == 1,
      createdAt: DateTime.fromMillisecondsSinceEpoch(createdAt.toInt()),
      updatedAt: DateTime.fromMillisecondsSinceEpoch(updatedAt.toInt()),
    );
  }
}

class ThreadMessage {
  final String messageId;
  final int sequenceNumber;

  ThreadMessage({required this.messageId, required this.sequenceNumber});

  factory ThreadMessage.fromRust(
    String messageId,
    frb.PlatformInt64 sequenceNumber,
  ) {
    return ThreadMessage(
      messageId: messageId,
      sequenceNumber: sequenceNumber.toInt(),
    );
  }
}

class MessageThreadsService {
  MessageThreadsService(this._rustService);

  final RustService _rustService;

  Future<String> createThread({
    required String rootMessageId,
    required String conversationId,
    String? title,
  }) async {
    return await _rustService.createMessageThread(
      conversationId,
      rootMessageId,
      title ?? '',
    );
  }

  Future<void> addMessageToThread({
    required String threadId,
    required String messageId,
  }) async {
    await rust_api.addMessageToThread(threadId: threadId, messageId: messageId);
  }

  Future<List<ThreadMessage>> getThreadMessages({
    required String threadId,
    int limit = 50,
    int offset = 0,
  }) async {
    final results = await rust_api.getThreadMessages(
      threadId: threadId,
      limit: frb.PlatformInt64Util.from(limit),
      offset: frb.PlatformInt64Util.from(offset),
    );
    return results.map((r) => ThreadMessage.fromRust(r.$1, r.$2)).toList();
  }

  Future<List<MessageThread>> getThreadsForConversation({
    required String conversationId,
    int limit = 50,
    int offset = 0,
  }) async {
    final results = await rust_api.getThreadsForConversation(
      conversationId: conversationId,
      limit: frb.PlatformInt64Util.from(limit),
      offset: frb.PlatformInt64Util.from(offset),
    );
    return results
        .map(
          (r) => MessageThread.fromRust(
            r.$1,
            r.$2,
            conversationId,
            r.$3,
            r.$4,
            r.$5,
            r.$6,
            r.$7,
            r.$8,
          ),
        )
        .toList();
  }

  Future<String?> getThreadForMessage(String messageId) async {
    return await rust_api.getThreadForMessage(messageId: messageId);
  }

  Future<void> archiveThread(String threadId) async {
    await rust_api.archiveThread(threadId: threadId);
  }
}

final messageThreadsServiceProvider = Provider<MessageThreadsService>((ref) {
  return MessageThreadsService(ref.read(rustServiceProvider));
});

final threadsForConversationProvider =
    FutureProvider.family<List<MessageThread>, String>((
      ref,
      conversationId,
    ) async {
      return await ref
          .read(messageThreadsServiceProvider)
          .getThreadsForConversation(conversationId: conversationId);
    });

final threadMessagesProvider =
    FutureProvider.family<List<ThreadMessage>, String>((ref, threadId) async {
      return await ref
          .read(messageThreadsServiceProvider)
          .getThreadMessages(threadId: threadId);
    });

class MessageThreadsNotifier
    extends StateNotifier<AsyncValue<List<MessageThread>>> {
  final MessageThreadsService _service;
  String _conversationId;

  MessageThreadsNotifier(this._service, this._conversationId)
    : super(const AsyncValue.loading()) {
    _loadThreads();
  }

  void setConversation(String conversationId) {
    _conversationId = conversationId;
    _loadThreads();
  }

  Future<void> _loadThreads() async {
    state = const AsyncValue.loading();
    try {
      final threads = await _service.getThreadsForConversation(
        conversationId: _conversationId,
      );
      state = AsyncValue.data(threads);
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<String> createThread({
    required String rootMessageId,
    String? title,
  }) async {
    try {
      final threadId = await _service.createThread(
        rootMessageId: rootMessageId,
        conversationId: _conversationId,
        title: title,
      );
      await _loadThreads();
      return threadId;
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
      rethrow;
    }
  }

  Future<void> addMessageToThread({
    required String threadId,
    required String messageId,
  }) async {
    try {
      await _service.addMessageToThread(
        threadId: threadId,
        messageId: messageId,
      );
      await _loadThreads();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> archiveThread(String threadId) async {
    try {
      await _service.archiveThread(threadId);
      await _loadThreads();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }
}

final messageThreadsNotifierProvider =
    StateNotifierProvider.family<
      MessageThreadsNotifier,
      AsyncValue<List<MessageThread>>,
      String
    >((ref, conversationId) {
      return MessageThreadsNotifier(
        ref.read(messageThreadsServiceProvider),
        conversationId,
      );
    });
