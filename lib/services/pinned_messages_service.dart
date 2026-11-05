import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    as frb;
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

class PinnedMessage {
  final String pinnedId;
  final String messageId;
  final String pinnedBy;
  final DateTime pinnedAt;
  final DateTime? expiresAt;

  PinnedMessage({
    required this.pinnedId,
    required this.messageId,
    required this.pinnedBy,
    required this.pinnedAt,
    this.expiresAt,
  });

  factory PinnedMessage.fromRust(
    String pinnedId,
    String messageId,
    String pinnedBy,
    frb.PlatformInt64 pinnedAt,
    frb.PlatformInt64? expiresAt,
  ) {
    return PinnedMessage(
      pinnedId: pinnedId,
      messageId: messageId,
      pinnedBy: pinnedBy,
      pinnedAt: DateTime.fromMillisecondsSinceEpoch(pinnedAt.toInt()),
      expiresAt: expiresAt != null
          ? DateTime.fromMillisecondsSinceEpoch(expiresAt.toInt())
          : null,
    );
  }

  bool get isExpired {
    if (expiresAt == null) return false;
    return DateTime.now().isAfter(expiresAt!);
  }
}

class PinnedMessagesService {
  PinnedMessagesService(this._rustService);

  final RustService _rustService;

  Future<void> pinMessage({
    required String conversationId,
    required String messageId,
    DateTime? expiresAt,
  }) async {
    await _rustService.pinMessage(
      conversationId,
      messageId,
      expiresAt?.toIso8601String(),
    );
  }

  Future<void> unpinMessage({
    required String conversationId,
    required String messageId,
  }) async {
    await _rustService.unpinMessage(conversationId, messageId);
  }

  Future<List<PinnedMessage>> getPinnedMessages(String conversationId) async {
    final results = await rust_api.getPinnedMessages(
      conversationId: conversationId,
    );
    return results
        .map((r) => PinnedMessage.fromRust(r.$1, r.$2, r.$3, r.$4, r.$5))
        .where((m) => !m.isExpired)
        .toList();
  }
}

final pinnedMessagesServiceProvider = Provider<PinnedMessagesService>((ref) {
  return PinnedMessagesService(ref.read(rustServiceProvider));
});

final pinnedMessagesProvider =
    FutureProvider.family<List<PinnedMessage>, String>((
      ref,
      conversationId,
    ) async {
      return await ref
          .read(pinnedMessagesServiceProvider)
          .getPinnedMessages(conversationId);
    });

class PinnedMessagesNotifier
    extends StateNotifier<AsyncValue<List<PinnedMessage>>> {
  final PinnedMessagesService _service;
  String _conversationId;

  PinnedMessagesNotifier(this._service, this._conversationId)
    : super(const AsyncValue.loading()) {
    _loadPinned();
  }

  void setConversation(String conversationId) {
    _conversationId = conversationId;
    _loadPinned();
  }

  Future<void> _loadPinned() async {
    state = const AsyncValue.loading();
    try {
      final messages = await _service.getPinnedMessages(_conversationId);
      state = AsyncValue.data(messages);
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> pinMessage({
    required String messageId,
    DateTime? expiresAt,
  }) async {
    try {
      await _service.pinMessage(
        conversationId: _conversationId,
        messageId: messageId,
        expiresAt: expiresAt,
      );
      await _loadPinned();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> unpinMessage(String messageId) async {
    try {
      await _service.unpinMessage(
        conversationId: _conversationId,
        messageId: messageId,
      );
      await _loadPinned();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }
}

final pinnedMessagesNotifierProvider =
    StateNotifierProvider.family<
      PinnedMessagesNotifier,
      AsyncValue<List<PinnedMessage>>,
      String
    >((ref, conversationId) {
      return PinnedMessagesNotifier(
        ref.read(pinnedMessagesServiceProvider),
        conversationId,
      );
    });
