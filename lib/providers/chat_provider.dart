import 'dart:async';
import 'dart:io';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/models/message.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/services/sticker_service.dart';

final chatProvider = NotifierProvider<ChatNotifier, List<ChatMessage>>(
  ChatNotifier.new,
);

final myPeerIdProvider = FutureProvider<String>((ref) async {
  final rust = ref.read(rustServiceProvider);
  return await rust.getMyPeerId();
});

final messagesForPeerProvider = Provider.autoDispose
    .family<List<ChatMessage>, String>((ref, peerId) {
      final allMessages = ref.watch(chatProvider);
      return allMessages.where((m) => m.conversationId == peerId).toList();
    });

final searchMessagesProvider = Provider.autoDispose
    .family<List<ChatMessage>, String>((ref, query) {
      final allMessages = ref.watch(chatProvider);
      if (query.isEmpty) return [];
      final lower = query.toLowerCase();
      return allMessages.where((m) {
        final text = (m.textContent ?? '').toLowerCase();
        final media = (m.mediaName ?? '').toLowerCase();
        return text.contains(lower) || media.contains(lower);
      }).toList();
    });

// P0: inbox search inside a single conversation (for in-chat search bar)
final searchInConversationProvider = Provider.autoDispose
    .family<List<ChatMessage>, ({String conversationId, String query})>((
      ref,
      args,
    ) {
      final all = ref.watch(messagesForPeerProvider(args.conversationId));
      if (args.query.isEmpty) return [];
      final lower = args.query.toLowerCase();
      return all
          .where((m) => (m.textContent ?? '').toLowerCase().contains(lower))
          .toList();
    });

class ChatNotifier extends Notifier<List<ChatMessage>> {
  StreamSubscription<SimMessage>? _sub;
  StreamSubscription<Map<String, String>>? _receiptSub;
  final Map<String, int> _wireToLocal = <String, int>{};
  String _myPeerId = '';
  // Buffer incoming messages until _myPeerId is resolved to avoid race condition
  final List<SimMessage> _inboxBuffer = [];

  @override
  List<ChatMessage> build() {
    final rust = ref.read(rustServiceProvider);
    _sub = rust.stream.listen(
      _onInbox,
      onError: (Object error, StackTrace stackTrace) {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: StateError(
              'Message stream failed (${error.runtimeType}); details withheld',
            ),
            stack: stackTrace,
            library: 'chat message stream',
          ),
        );
      },
    );
    _receiptSub = rust.receiptStream.listen(
      _onReceipt,
      onError: (Object error, StackTrace stackTrace) {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: StateError(
              'Receipt persistence failed (${error.runtimeType}); details withheld',
            ),
            stack: stackTrace,
            library: 'chat receipt stream',
          ),
        );
      },
    );

    // Watch myPeerIdProvider to get the peer ID, flush buffer when ready
    ref.listen(myPeerIdProvider, (_, next) {
      next.whenData((id) {
        _myPeerId = id;
        _flushInboxBuffer();
      });
    });

    ref.onDispose(() {
      if (_sub != null) unawaited(_sub!.cancel());
      if (_receiptSub != null) unawaited(_receiptSub!.cancel());
    });
    return [];
  }

  void _flushInboxBuffer() {
    if (_myPeerId.isEmpty || _inboxBuffer.isEmpty) return;
    for (final msg in _inboxBuffer) {
      _processInboxMessage(msg);
    }
    _inboxBuffer.clear();
  }

  void _onInbox(SimMessage msg) {
    // Buffer if _myPeerId not yet available to avoid misclassifying isMine
    if (_myPeerId.isEmpty) {
      _inboxBuffer.add(msg);
      return;
    }
    _processInboxMessage(msg);
  }

  void _onReceipt(Map<String, String> receipt) {
    final wireId = receipt['messageId'];
    final type = receipt['receiptType'];
    if (wireId == null || wireId.isEmpty || type == null) return;
    // Conversation-level read marker: conv:<peerId>:read => all my sent become seen.
    if (wireId.startsWith('conv:') && type == 'read') {
      final parts = wireId.split(':');
      if (parts.length >= 3) {
        final peerId = parts[1];
        state = state.map((m) {
          if (m.conversationId == peerId &&
              m.isMine &&
              m.status != MessageStatus.seen) {
            return m.copyWith(status: MessageStatus.seen);
          }
          return m;
        }).toList();
      }
      return;
    }
    final localId = _wireToLocal[wireId] ?? stableMessageId(wireId);
    if (type == 'delivered') {
      _updateStatusIfEarlier(localId, MessageStatus.delivered);
    } else if (type == 'read') {
      _updateStatus(localId, MessageStatus.seen);
    } else if (type == 'failed') {
      _updateStatus(localId, MessageStatus.failed);
    }
  }

  void _updateStatusIfEarlier(int id, MessageStatus s) {
    state = state.map((m) {
      if (m.id != id) return m;
      // Only advance: sending->sent->delivered->seen. Never regress seen->delivered.
      const order = {
        MessageStatus.sending: 0,
        MessageStatus.failed: 0,
        MessageStatus.sent: 1,
        MessageStatus.delivered: 2,
        MessageStatus.seen: 3,
      };
      final cur = order[m.status] ?? 0;
      final nxt = order[s] ?? 0;
      if (nxt > cur) return m.copyWith(status: s);
      return m;
    }).toList();
  }

  void _processInboxMessage(SimMessage msg) {
    // Index incoming decrypted text for search without changing receipt state.
    // _myPeerId is guaranteed to be set here (buffered until available)
    final chatMsg = ChatMessage.fromSimMessage(msg, _myPeerId);
    // A local send is already represented by the optimistic bubble. If the
    // transport reflects that packet back to our inbox, never render it as a
    // second incoming message.
    if (chatMsg.isMine) return;
    // traffic only. Local sends already inserted a pending bubble, so any
    // repeated delivery of the same wire id (retry / reflection) must not
    // append a second row.
    if (state.any((m) => m.id == chatMsg.id)) return;
    state = [...state, chatMsg];
    // Search indexing is independent of message delivery.
    if (msg.text != null && msg.text!.isNotEmpty) {
      unawaited(
        ref
            .read(rustServiceProvider)
            .indexMessageForSearch(msg.id.toString(), msg.text!),
      );
    }
  }

  Future<void> markConversationRead(String peerId) async {
    await ref.read(rustServiceProvider).markConversationRead(peerId);
    state = state.map((m) {
      if (m.conversationId == peerId &&
          !m.isMine &&
          m.status != MessageStatus.seen) {
        return ChatMessage(
          id: m.id,
          conversationId: m.conversationId,
          groupId: m.groupId,
          senderId: m.senderId,
          timestamp: m.timestamp,
          status: MessageStatus.seen,
          isMine: m.isMine,
          textContent: m.textContent,
          mediaPath: m.mediaPath,
          mediaName: m.mediaName,
          mediaType: m.mediaType,
          replyToId: m.replyToId,
          selfDestructSeconds: m.selfDestructSeconds,
          latitude: m.latitude,
          longitude: m.longitude,
          reactions: m.reactions,
        );
      }
      return m;
    }).toList();
  }

  String get myPeerId => _myPeerId;

  Future<void> sendMessage(
    String peerId,
    String text, {
    String? replyTo,
    String? groupId,
    int? selfDestruct,
  }) async {
    if (peerId.isEmpty || text.trim().isEmpty) return;
    final pending = ChatMessage(
      id: DateTime.now().millisecondsSinceEpoch,
      conversationId: peerId,
      groupId: groupId,
      senderId: myPeerId,
      textContent: text,
      timestamp: DateTime.now().millisecondsSinceEpoch,
      status: MessageStatus.sending,
      isMine: true,
      replyToId: replyTo,
      selfDestructSeconds: selfDestruct,
    );
    state = [...state, pending];
    try {
      // delivery/read receipts map to this bubble (see _onReceipt).
      final wireId = await ref
          .read(rustServiceProvider)
          .sendTextAction(
            peerId,
            text,
            groupId: groupId,
            selfDestruct: selfDestruct,
          );
      final stableId = stableMessageId(wireId);
      _wireToLocal[wireId] = stableId;
      state = state.map((m) {
        if (m.id != pending.id) return m;
        return m.copyWith(id: stableId, status: MessageStatus.sent);
      }).toList();
      unawaited(
        ref
            .read(rustServiceProvider)
            .indexMessageForSearch(stableId.toString(), text),
      );
    } catch (e) {
      _updateStatus(pending.id, MessageStatus.failed);
      rethrow;
    }
  }

  Future<void> sendFileMessage(
    String peerId,
    File file, {
    String? replyTo,
    String? groupId,
  }) async {
    if (!file.existsSync()) return;
    final pending = ChatMessage(
      id: DateTime.now().millisecondsSinceEpoch,
      conversationId: peerId,
      groupId: groupId,
      senderId: myPeerId,
      mediaPath: file.path,
      mediaName: file.uri.pathSegments.last,
      mediaType: _getMediaType(file.path),
      timestamp: DateTime.now().millisecondsSinceEpoch,
      status: MessageStatus.sending,
      isMine: true,
      replyToId: replyTo,
    );
    state = [...state, pending];
    try {
      await ref
          .read(rustServiceProvider)
          .sendFileAction(
            peerId,
            file.path,
            pending.mediaName!,
            groupId: groupId,
          );
      _updateStatus(pending.id, MessageStatus.sent);
    } catch (e) {
      _updateStatus(pending.id, MessageStatus.failed);
    }
  }

  Future<void> sendVoiceMessage(
    String peerId,
    String voicePath, {
    String? groupId,
  }) async {
    final pending = ChatMessage(
      id: DateTime.now().millisecondsSinceEpoch,
      conversationId: peerId,
      groupId: groupId,
      senderId: myPeerId,
      mediaPath: voicePath,
      mediaName: 'Voice message',
      mediaType: MediaType.voice,
      timestamp: DateTime.now().millisecondsSinceEpoch,
      status: MessageStatus.sending,
      isMine: true,
    );
    state = [...state, pending];
    try {
      await ref
          .read(rustServiceProvider)
          .sendVoiceAction(peerId, voicePath, groupId: groupId);
      _updateStatus(pending.id, MessageStatus.sent);
    } catch (e) {
      _updateStatus(pending.id, MessageStatus.failed);
    }
  }

  Future<void> sendLocationMessage(
    String peerId,
    double lat,
    double lng, {
    String? groupId,
  }) async {
    final pending = ChatMessage(
      id: DateTime.now().millisecondsSinceEpoch,
      conversationId: peerId,
      groupId: groupId,
      senderId: myPeerId,
      latitude: lat,
      longitude: lng,
      mediaType: MediaType.location,
      timestamp: DateTime.now().millisecondsSinceEpoch,
      status: MessageStatus.sending,
      isMine: true,
    );
    state = [...state, pending];
    try {
      await ref
          .read(rustServiceProvider)
          .sendLocationAction(peerId, lat, lng, groupId: groupId);
      _updateStatus(pending.id, MessageStatus.sent);
    } catch (e) {
      _updateStatus(pending.id, MessageStatus.failed);
    }
  }

  Future<void> sendContactMessage(
    String peerId,
    String contactName,
    String contactPeerId, {
    String contactPublicKey = '',
    String? groupId,
  }) async {
    final name = contactName.trim().isEmpty
        ? 'Ghost Contact'
        : contactName.trim();
    if (peerId.isEmpty || contactPeerId.trim().isEmpty) return;
    final key = contactPublicKey.trim().isEmpty
        ? contactPeerId.trim()
        : contactPublicKey.trim();
    final vcard =
        'BEGIN:VCARD\nVERSION:3.0\nFN:$name\n'
        'NICKNAME:$name\nNOTE:ghost-peer-id:${contactPeerId.trim()}\n'
        'KEY;TYPE=Ed25519:$key\nEND:VCARD';
    final pending = ChatMessage(
      id: DateTime.now().millisecondsSinceEpoch,
      conversationId: peerId,
      groupId: groupId,
      senderId: myPeerId,
      textContent: vcard,
      mediaType: MediaType.contact,
      timestamp: DateTime.now().millisecondsSinceEpoch,
      status: MessageStatus.sending,
      isMine: true,
    );
    state = [...state, pending];
    try {
      await ref
          .read(rustServiceProvider)
          .sendContactShare(
            peerId: peerId,
            contactName: name,
            contactPeerId: contactPeerId.trim(),
            contactPublicKey: key,
            groupId: groupId,
          );
      _updateStatus(pending.id, MessageStatus.sent);
    } catch (e) {
      _updateStatus(pending.id, MessageStatus.failed);
    }
  }

  void _updateStatus(int id, MessageStatus s) {
    state = state.map((m) => m.id == id ? m.copyWith(status: s) : m).toList();
    // P1: push FTS indexing on successful send (text only)
    if (s == MessageStatus.sent) {
      final sent = state.firstWhere(
        (m) => m.id == id,
        orElse: () => state.last,
      );
      if (sent.textContent != null && sent.textContent!.isNotEmpty) {
        unawaited(
          ref
              .read(rustServiceProvider)
              .indexMessageForSearch(sent.id.toString(), sent.textContent!),
        );
      }
    }
  }

  // P1: Edit / Delete / Forward / Poll / Scheduled wiring — durable via Rust DB
  Future<void> editMessage(String peerId, int messageId, String newText) async {
    if (newText.trim().isEmpty) return;
    final idx = state.indexWhere((m) => m.id == messageId);
    if (idx == -1) return;
    final old = state[idx];
    if (!old.isMine) return;
    try {
      await ref
          .read(rustServiceProvider)
          .editMessage(messageId.toString(), newText);
      state = [
        for (int i = 0; i < state.length; i++)
          if (i == idx)
            state[i].copyWith(textContent: newText, isEdited: true)
          else
            state[i],
      ];
      unawaited(
        ref
            .read(rustServiceProvider)
            .indexMessageForSearch(messageId.toString(), newText),
      );
    } catch (e) {
      final _ = e;
    }
  }

  Future<void> deleteMessage(
    String peerId,
    int messageId, {
    bool forEveryone = true,
  }) async {
    final idx = state.indexWhere((m) => m.id == messageId);
    if (idx == -1) return;
    try {
      await ref
          .read(rustServiceProvider)
          .deleteMessage(messageId.toString(), forEveryone: forEveryone);
      if (forEveryone) {
        state = [
          for (int i = 0; i < state.length; i++)
            if (i == idx)
              state[i].copyWith(
                isDeleted: true,
                textContent: null,
                mediaPath: null,
              )
            else
              state[i],
        ];
      } else {
        // delete-for-me: remove locally only
        state = [...state]..removeAt(idx);
      }
    } catch (e) {
      final _ = e;
    }
  }

  Future<void> forwardMessage(int messageId, String targetPeerId) async {
    final msg = state.firstWhere(
      (m) => m.id == messageId,
      orElse: () => state.first,
    );
    if (msg.id != messageId) return;
    try {
      await ref
          .read(rustServiceProvider)
          .forwardMessage(messageId.toString(), 'conv_$targetPeerId');
      // create local forwarded echo
      final fwd = ChatMessage(
        id: DateTime.now().millisecondsSinceEpoch,
        conversationId: targetPeerId,
        senderId: myPeerId,
        timestamp: DateTime.now().millisecondsSinceEpoch,
        textContent: msg.textContent,
        mediaPath: msg.mediaPath,
        mediaName: msg.mediaName,
        mediaType: msg.mediaType,
        isMine: true,
        isForwarded: true,
        replyToId: msg.replyToId,
      );
      state = [...state, fwd];
    } catch (e) {
      final _ = e;
    }
  }

  Future<String?> createPoll(
    String peerId,
    String question,
    List<String> options, {
    bool allowMultiple = false,
    bool isAnonymous = false,
  }) async {
    try {
      final pollId = await ref
          .read(rustServiceProvider)
          .createPoll(
            'conv_$peerId',
            question: question,
            options: options,
            allowMultiple: allowMultiple,
            isAnonymous: isAnonymous,
          );
      return pollId;
    } catch (e) {
      return null;
    }
  }

  Future<String?> scheduleMessage(
    String peerId,
    String text,
    DateTime when,
  ) async {
    try {
      return await ref
          .read(rustServiceProvider)
          .scheduleMessage('conv_$peerId', text, when);
    } catch (e) {
      return null;
    }
  }

  Future<void> sweepExpiredAndRefresh() async {
    try {
      final cleared = await ref.read(rustServiceProvider).sweepExpired();
      if (cleared > 0) {
        final deletedIds = await ref
            .read(rustServiceProvider)
            .getDeletedMessageIdsForRefresh();
        // mark local copies deleted
        state = state
            .map(
              (m) => deletedIds.contains(m.id.toString())
                  ? m.copyWith(isDeleted: true, textContent: null)
                  : m,
            )
            .toList();
      }
    } catch (e) {
      final _ = e;
    }
  }

  Future<void> sendStickerMessage(
    String peerId,
    String packId,
    String stickerId, {
    String? groupId,
  }) async {
    final sticker = await ref
        .read(stickerGifServiceProvider)
        .getSticker(packId, stickerId);
    if (sticker == null) return;
    final pending = ChatMessage(
      id: DateTime.now().millisecondsSinceEpoch,
      conversationId: peerId,
      groupId: groupId,
      senderId: myPeerId,
      mediaPath: sticker.imageUrl,
      mediaName: 'sticker:${sticker.packId}/${sticker.id}',
      mediaType: MediaType.sticker,
      timestamp: DateTime.now().millisecondsSinceEpoch,
      status: MessageStatus.sending,
      isMine: true,
    );
    state = [...state, pending];
    try {
      await ref
          .read(stickerGifServiceProvider)
          .sendSticker(
            peerId: peerId,
            packId: packId,
            stickerId: stickerId,
            conversationId: groupId != null ? 'conv_$groupId' : null,
          );
      _updateStatus(pending.id, MessageStatus.sent);
    } catch (e) {
      _updateStatus(pending.id, MessageStatus.failed);
    }
  }

  Future<void> sendGifMessage(String peerId, Gif gif, {String? groupId}) async {
    final pending = ChatMessage(
      id: DateTime.now().millisecondsSinceEpoch,
      conversationId: peerId,
      groupId: groupId,
      senderId: myPeerId,
      mediaPath: gif.url,
      mediaName: 'gif:${gif.id}',
      mediaType: MediaType.gif,
      timestamp: DateTime.now().millisecondsSinceEpoch,
      status: MessageStatus.sending,
      isMine: true,
    );
    state = [...state, pending];
    try {
      await ref
          .read(stickerGifServiceProvider)
          .sendGif(
            peerId: peerId,
            gif: gif,
            conversationId: groupId != null ? 'conv_$groupId' : null,
          );
      _updateStatus(pending.id, MessageStatus.sent);
    } catch (e) {
      _updateStatus(pending.id, MessageStatus.failed);
    }
  }

  MediaType _getMediaType(String path) {
    final ext = path.split('.').last.toLowerCase();
    if (['jpg', 'jpeg', 'png', 'webp'].contains(ext)) {
      return MediaType.image;
    }
    if (ext == 'gif') return MediaType.gif;
    if (['mp4', 'mov', 'avi'].contains(ext)) return MediaType.video;
    return MediaType.file;
  }
}
