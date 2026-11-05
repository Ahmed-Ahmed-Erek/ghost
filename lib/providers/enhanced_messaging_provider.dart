import 'dart:async';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

export 'package:ghost_sovereign/services/advanced_search_service.dart'
    show
        advancedSearchServiceProvider,
        searchFiltersProvider,
        advancedSearchNotifierProvider;
export 'package:ghost_sovereign/services/group_calls_service.dart'
    show
        groupCallsServiceProvider,
        groupCallSessionProvider,
        groupCallParticipantsProvider,
        groupCallNotifierProvider;
export 'package:ghost_sovereign/services/message_threads_service.dart'
    show
        messageThreadsServiceProvider,
        threadsForConversationProvider,
        threadMessagesProvider,
        messageThreadsNotifierProvider;
export 'package:ghost_sovereign/services/pinned_messages_service.dart'
    show
        pinnedMessagesServiceProvider,
        pinnedMessagesProvider,
        pinnedMessagesNotifierProvider;
export 'package:ghost_sovereign/services/saved_messages_service.dart'
    show
        savedMessagesServiceProvider,
        savedMessagesFoldersProvider,
        savedMessagesProvider,
        savedMessagesNotifierProvider;

/// Reactions to messages
class Reaction {
  final String reactionId;
  final String messageId;
  final String userId;
  final String emoji;
  final DateTime timestamp;
  final bool isOwn;

  Reaction({
    required this.reactionId,
    required this.messageId,
    required this.userId,
    required this.emoji,
    required this.timestamp,
    required this.isOwn,
  });
}

/// Reply to a message
class Reply {
  final String replyId;
  final String messageId;
  final String repliedToMessageId;
  final String repliedToSender;
  final String repliedToContentPreview;
  final DateTime timestamp;

  Reply({
    required this.replyId,
    required this.messageId,
    required this.repliedToMessageId,
    required this.repliedToSender,
    required this.repliedToContentPreview,
    required this.timestamp,
  });
}

/// Disappearing message timer
class DisappearingMessage {
  final String messageId;
  final String conversationId;
  final Duration timer;
  final DateTime createdAt;
  final DateTime expiresAt;
  final bool isViewed;
  final DateTime? viewedAt;
  final DateTime? deletedAt;

  DisappearingMessage({
    required this.messageId,
    required this.conversationId,
    required this.timer,
    required this.createdAt,
    required this.expiresAt,
    this.isViewed = false,
    this.viewedAt,
    this.deletedAt,
  });

  bool get isExpired => DateTime.now().isAfter(expiresAt);
  bool get shouldDelete => isViewed && deletedAt != null;
}

/// Typing indicator
class TypingIndicator {
  final String indicatorId;
  final String conversationId;
  final String userId;
  final DateTime startedAt;
  final DateTime expiresAt;

  TypingIndicator({
    required this.indicatorId,
    required this.conversationId,
    required this.userId,
    required this.startedAt,
    required this.expiresAt,
  });

  bool get isActive => DateTime.now().isBefore(expiresAt);
}

/// Enhanced messaging service with reactions, replies, disappearing messages, typing indicators
class EnhancedMessagingService {
  final RustService _rust;

  EnhancedMessagingService(this._rust);

  // ============ REACTIONS ============

  /// Add a reaction to a message
  Future<String> addReaction({
    required String messageId,
    required String emoji,
  }) async {
    if (messageId.isEmpty || emoji.isEmpty) {
      throw ArgumentError('Message ID and emoji are required');
    }

    try {
      final reactionId = await rust_api.addReaction(
        messageId: messageId,
        emoji: emoji,
      );
      return reactionId;
    } catch (e) {
      rethrow;
    }
  }

  /// Remove a reaction from a message
  Future<void> removeReaction(String reactionId) async {
    if (reactionId.isEmpty) {
      throw ArgumentError('Reaction ID cannot be empty');
    }
    try {
      await rust_api.removeReaction(reactionId: reactionId);
    } catch (e) {
      rethrow;
    }
  }

  /// Get reactions for a message
  Future<List<Reaction>> getReactions(String messageId) async {
    if (messageId.isEmpty) return [];
    try {
      final myPeerId = await _rust.getMyPeerId();
      final reactions = await rust_api.getReactions(messageId: messageId);
      return reactions
          .map(
            (r) => Reaction(
              reactionId: r.$1,
              messageId: r.$2,
              userId: r.$3,
              emoji: r.$4,
              timestamp: DateTime.fromMillisecondsSinceEpoch(r.$5),
              isOwn: r.$3 == myPeerId,
            ),
          )
          .toList();
    } catch (e) {
      return [];
    }
  }

  // ============ REPLIES ============

  /// Create a reply to a message
  Future<String> createReply({
    required String messageId,
    required String repliedToMessageId,
    required String repliedToSender,
    required String repliedToContentPreview,
  }) async {
    if (messageId.isEmpty || repliedToMessageId.isEmpty) {
      throw ArgumentError('Message IDs are required');
    }

    try {
      final replyId = await rust_api.createReply(
        messageId: messageId,
        repliedToMessageId: repliedToMessageId,
        repliedToSender: repliedToSender,
        repliedToContentPreview: repliedToContentPreview,
      );
      return replyId;
    } catch (e) {
      rethrow;
    }
  }

  /// Get reply for a message
  Future<Reply?> getReply(String messageId) async {
    if (messageId.isEmpty) return null;
    try {
      final reply = await rust_api.getReply(messageId: messageId);
      if (reply == null) return null;
      return Reply(
        replyId: reply.$1,
        messageId: reply.$2,
        repliedToMessageId: reply.$3,
        repliedToSender: reply.$4,
        repliedToContentPreview: reply.$5,
        timestamp: DateTime.fromMillisecondsSinceEpoch(reply.$6),
      );
    } catch (e) {
      return null;
    }
  }

  // ============ DISAPPEARING MESSAGES ============

  /// Set disappearing message timer for a conversation
  Future<void> setDisappearingTimer({
    required String conversationId,
    required Duration timer,
  }) async {
    if (conversationId.isEmpty) {
      throw ArgumentError('Conversation ID cannot be empty');
    }

    try {
      await rust_api.setDisappearingTimer(
        conversationId: conversationId,
        timerMs: timer.inMilliseconds,
      );
    } catch (e) {
      rethrow;
    }
  }

  /// Get disappearing message info
  Future<DisappearingMessage?> getDisappearingMessage(String messageId) async {
    if (messageId.isEmpty) return null;
    try {
      final dm = await rust_api.getDisappearingMessage(messageId: messageId);
      if (dm == null) return null;
      return DisappearingMessage(
        messageId: dm.$1,
        conversationId: dm.$2,
        timer: Duration(milliseconds: dm.$3),
        createdAt: DateTime.fromMillisecondsSinceEpoch(dm.$4),
        expiresAt: DateTime.fromMillisecondsSinceEpoch(dm.$5),
        isViewed: dm.$6 == 1,
        viewedAt: dm.$7 != 0
            ? DateTime.fromMillisecondsSinceEpoch(dm.$7)
            : null,
        deletedAt: dm.$8 != 0
            ? DateTime.fromMillisecondsSinceEpoch(dm.$8)
            : null,
      );
    } catch (e) {
      return null;
    }
  }

  /// Mark message as viewed (starts expiration timer)
  Future<void> markMessageViewed(String messageId) async {
    if (messageId.isEmpty) return;
    try {
      await rust_api.markDisappearingMessageViewed(messageId: messageId);
    } catch (e) {
      rethrow;
    }
  }

  // ============ TYPING INDICATORS ============

  /// Start typing indicator
  Future<void> startTyping(String conversationId) async {
    if (conversationId.isEmpty) return;
    try {
      await rust_api.startTyping(conversationId: conversationId);
    } catch (e) {
      final _ = e;
    }
  }

  /// Stop typing indicator
  Future<void> stopTyping(String conversationId) async {
    if (conversationId.isEmpty) return;
    try {
      await rust_api.stopTyping(conversationId: conversationId);
    } catch (e) {
      final _ = e;
    }
  }

  /// Get active typing indicators for a conversation
  Future<List<TypingIndicator>> getTypingIndicators(
    String conversationId,
  ) async {
    if (conversationId.isEmpty) return [];
    try {
      final indicators = await rust_api.getTypingIndicators(
        conversationId: conversationId,
      );
      return indicators
          .map(
            (i) => TypingIndicator(
              indicatorId: i.$1,
              conversationId: i.$2,
              userId: i.$3,
              startedAt: DateTime.fromMillisecondsSinceEpoch(i.$4),
              expiresAt: DateTime.fromMillisecondsSinceEpoch(i.$5),
            ),
          )
          .toList();
    } catch (e) {
      return [];
    }
  }

  /// [RustService.typingStream] (no 1s polling). Stop-edges map to immediately
  /// expired indicators so listeners can clear the user.
  Stream<TypingIndicator> watchTypingIndicators(String conversationId) async* {
    if (conversationId.isEmpty) return;
    await for (final e in _rust.typingStream.where(
      (e) => e.conversationId == conversationId,
    )) {
      final now = DateTime.now();
      yield TypingIndicator(
        indicatorId: '${e.conversationId}:${e.senderId}',
        conversationId: e.conversationId,
        userId: e.senderId,
        startedAt: now,
        expiresAt: e.isTyping
            ? now.add(const Duration(seconds: 3))
            : now.subtract(const Duration(milliseconds: 1)),
      );
    }
  }
}

/// Provider for enhanced messaging service
final enhancedMessagingServiceProvider = Provider<EnhancedMessagingService>((
  ref,
) {
  return EnhancedMessagingService(ref.read(rustServiceProvider));
});

/// State notifier for reactions in a conversation
class ReactionsNotifier extends StateNotifier<Map<String, List<Reaction>>> {
  final EnhancedMessagingService _service;

  ReactionsNotifier(this._service, String conversationId) : super({});

  Future<void> loadReactions(List<String> messageIds) async {
    for (final messageId in messageIds) {
      final reactions = await _service.getReactions(messageId);
      if (reactions.isNotEmpty) {
        state = {...state, messageId: reactions};
      }
    }
  }

  Future<void> addReaction(String messageId, String emoji) async {
    await _service.addReaction(messageId: messageId, emoji: emoji);
    await loadReactions([messageId]);
  }

  Future<void> removeReaction(String reactionId) async {
    await _service.removeReaction(reactionId);
    // Refresh all
    await loadReactions(state.keys.toList());
  }

  List<Reaction> getReactionsForMessage(String messageId) {
    return state[messageId] ?? [];
  }

  int getReactionCount(String messageId, String emoji) {
    return state[messageId]?.where((r) => r.emoji == emoji).length ?? 0;
  }
}

/// State notifier for typing indicators
class TypingIndicatorNotifier extends StateNotifier<Set<String>> {
  final EnhancedMessagingService _service;
  final String _conversationId;
  StreamSubscription<TypingIndicator>? _subscription;

  TypingIndicatorNotifier(this._service, this._conversationId) : super({}) {
    _subscribe();
  }

  void _subscribe() {
    _subscription = _service.watchTypingIndicators(_conversationId).listen((
      indicator,
    ) {
      if (indicator.isActive) {
        state = {...state, indicator.userId};
      } else {
        state = {...state}..remove(indicator.userId);
      }
    });
  }

  Future<void> startTyping() async {
    await _service.startTyping(_conversationId);
  }

  Future<void> stopTyping() async {
    await _service.stopTyping(_conversationId);
  }

  @override
  void dispose() {
    _subscription?.cancel();
    super.dispose();
  }
}

/// State notifier for disappearing messages
class DisappearingMessagesNotifier
    extends StateNotifier<Map<String, DisappearingMessage>> {
  final EnhancedMessagingService _service;

  DisappearingMessagesNotifier(this._service) : super({});

  Future<void> loadDisappearingMessages(List<String> messageIds) async {
    for (final messageId in messageIds) {
      final dm = await _service.getDisappearingMessage(messageId);
      if (dm != null) {
        state = {...state, messageId: dm};
      }
    }
  }

  Future<void> markViewed(String messageId) async {
    await _service.markMessageViewed(messageId);
    final dm = await _service.getDisappearingMessage(messageId);
    if (dm != null) {
      state = {...state, messageId: dm};
    }
  }

  DisappearingMessage? getDisappearingMessage(String messageId) {
    return state[messageId];
  }

  bool isExpired(String messageId) {
    final dm = state[messageId];
    return dm?.isExpired ?? false;
  }

  bool shouldDelete(String messageId) {
    final dm = state[messageId];
    return dm?.shouldDelete ?? false;
  }
}

/// Providers for enhanced messaging features
final reactionsProvider = StateNotifierProvider.autoDispose
    .family<ReactionsNotifier, Map<String, List<Reaction>>, String>(
      (ref, conversationId) => ReactionsNotifier(
        ref.read(enhancedMessagingServiceProvider),
        conversationId,
      ),
    );

final typingIndicatorsProvider = StateNotifierProvider.autoDispose
    .family<TypingIndicatorNotifier, Set<String>, String>(
      (ref, conversationId) => TypingIndicatorNotifier(
        ref.read(enhancedMessagingServiceProvider),
        conversationId,
      ),
    );

final disappearingMessagesProvider =
    StateNotifierProvider<
      DisappearingMessagesNotifier,
      Map<String, DisappearingMessage>
    >(
      (ref) => DisappearingMessagesNotifier(
        ref.read(enhancedMessagingServiceProvider),
      ),
    );
