import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    as frb;
import 'package:path_provider/path_provider.dart';
import 'package:path/path.dart' as p;
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:sqflite/sqflite.dart';
import 'package:ghost_sovereign/src/legacy_mailbox_migration.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust;
import 'package:ghost_sovereign/src/rust/api/stories.dart' as rust_stories;
import 'package:ghost_sovereign/models/channel.dart';
import 'package:ghost_sovereign/services/notification_service.dart';
import 'package:ghost_sovereign/models/message.dart' as message_model;

final rustServiceProvider = Provider<RustService>((ref) {
  final service = RustService();
  ref.onDispose(() => service.dispose());
  return service;
});

void _reportRustServiceError(
  String operation,
  Object error,
  StackTrace stackTrace,
) {
  FlutterError.reportError(
    FlutterErrorDetails(
      exception: StateError(
        '$operation failed (${error.runtimeType}); details withheld',
      ),
      stack: stackTrace,
      library: 'Rust service',
    ),
  );
}

@visibleForTesting
bool shouldMigrateLegacyMailboxInbox({
  required bool isAndroid,
  required bool isIOS,
  required bool isMacOS,
}) => isAndroid || isIOS || isMacOS;

enum CallSignalType {
  offer,
  answer,
  iceCandidate,
  hangup,
  reject,
  screenShareStart,
  screenShareStop,
}

class LiveLocationUpdate {
  final String liveLocationId;
  final String senderId;
  final String conversationId;
  final double latitude;
  final double longitude;
  final int sequence;
  final DateTime expiresAt;

  const LiveLocationUpdate({
    required this.liveLocationId,
    required this.senderId,
    required this.conversationId,
    required this.latitude,
    required this.longitude,
    required this.sequence,
    required this.expiresAt,
  });
}

class CallSignalingMessage {
  final CallSignalType type;
  final String callId;
  final String fromPeerId;
  final String toPeerId;
  final String payload;
  final String? sdpMid;
  final int? sdpMLineIndex;

  CallSignalingMessage({
    required this.type,
    required this.callId,
    required this.fromPeerId,
    required this.toPeerId,
    required this.payload,
    this.sdpMid,
    this.sdpMLineIndex,
  });

  Map<String, dynamic> toJson() => {
    'type': type.name,
    'callId': callId,
    'fromPeerId': fromPeerId,
    'toPeerId': toPeerId,
    'payload': payload,
    'sdpMid': sdpMid,
    'sdpMLineIndex': sdpMLineIndex,
  };

  factory CallSignalingMessage.fromJson(Map<String, dynamic> json) {
    // Case-insensitive + legacy aliases: wire type is canonical "iceCandidate" but older
    // peers/previous Rust lowercased it to "icecandidate" or "ice_candidate".
    final rawType = (json['type'] as String?) ?? '';
    final normalized = rawType.toLowerCase();
    CallSignalType resolved;
    switch (normalized) {
      case 'offer':
        resolved = CallSignalType.offer;
        break;
      case 'answer':
        resolved = CallSignalType.answer;
        break;
      case 'icecandidate':
      case 'ice_candidate':
      case 'ice':
        resolved = CallSignalType.iceCandidate;
        break;
      case 'hangup':
        resolved = CallSignalType.hangup;
        break;
      case 'reject':
        resolved = CallSignalType.reject;
        break;
      default:
        // Try exact camelCase match as fallback (throws if unknown)
        resolved = CallSignalType.values.byName(rawType);
    }
    return CallSignalingMessage(
      type: resolved,
      callId: json['callId'] as String,
      fromPeerId: json['fromPeerId'] as String,
      toPeerId: json['toPeerId'] as String,
      payload: json['payload'] as String? ?? '',
      sdpMid: json['sdpMid'] as String?,
      sdpMLineIndex: json['sdpMLineIndex'] as int?,
    );
  }
}

/// `String.hashCode` is 32-bit and not stable across VM runs — at tens of
/// thousands of messages two wire ids collide, merging unrelated bubbles and
/// mis-routing receipts. FNV-1a over UTF-16 code units is deterministic
/// across restarts; masked to positive int63 for DB compatibility.
int stableMessageId(String wireId) {
  var h = 0xcbf29ce484222325;
  for (final c in wireId.codeUnits) {
    h ^= c;
    h = (h * 0x100000001b3) & 0x7FFFFFFFFFFFFFFF;
  }
  return h;
}

class SimMessage {
  final int id;
  final String peerId;
  final String? groupId;
  final String senderId;
  final String? text;
  final String? filePath;
  final String? fileName;
  final String? voicePath;
  final int timestamp;
  bool isRead;
  final int? selfDestructSeconds;
  final double? latitude;
  final double? longitude;

  SimMessage({
    required this.id,
    required this.peerId,
    this.groupId,
    required this.senderId,
    this.text,
    this.filePath,
    this.fileName,
    this.voicePath,
    required this.timestamp,
    this.isRead = false,
    this.selfDestructSeconds,
    this.latitude,
    this.longitude,
  });
}

/// wake-up is drained from the Rust outbox (no polling).
class TypingEvent {
  final String conversationId;
  final String senderId;
  final bool isTyping;
  const TypingEvent({
    required this.conversationId,
    required this.senderId,
    required this.isTyping,
  });
}

class GroupInfo {
  final String id;
  final String name;
  final List<String> members;
  final String createdBy;
  final int createdAt;
  // unless promoted. Admin/member overrides are stored in SQLCipher.
  final Map<String, String> roles;

  GroupInfo({
    required this.id,
    required this.name,
    required this.members,
    required this.createdBy,
    required this.createdAt,
    Map<String, String>? roles,
  }) : roles =
           roles ??
           {for (final m in members) m: m == createdBy ? 'owner' : 'member'};
}

class _SqfliteLegacyMailboxMigrationWriter
    implements LegacyMailboxMigrationWriter {
  final Transaction _transaction;

  _SqfliteLegacyMailboxMigrationWriter(this._transaction);

  @override
  Future<bool> wasMigrated(String sourcePath, int sourceRowId) async {
    final rows = await _transaction.query(
      'mailbox_legacy_migrations',
      columns: ['source_row_id'],
      where: 'source_path = ? AND source_row_id = ?',
      whereArgs: [sourcePath, sourceRowId],
      limit: 1,
    );
    return rows.isNotEmpty;
  }

  @override
  Future<int?> findMatchingRow(
    int sourceRowId,
    Uint8List payload,
    int receivedAt,
  ) async {
    final rows = await _transaction.query(
      'mailbox_inbox',
      columns: ['id'],
      where: 'id = ? AND payload = ? AND received_at = ?',
      whereArgs: [sourceRowId, payload, receivedAt],
      limit: 1,
    );
    return rows.isEmpty ? null : rows.first['id'] as int;
  }

  @override
  Future<int> insertRow(Uint8List payload, int receivedAt) {
    return _transaction.insert('mailbox_inbox', {
      'payload': payload,
      'received_at': receivedAt,
    });
  }

  @override
  Future<void> recordMigration(
    String sourcePath,
    int sourceRowId,
    int targetRowId,
  ) async {
    await _transaction.insert('mailbox_legacy_migrations', {
      'source_path': sourcePath,
      'source_row_id': sourceRowId,
      'target_row_id': targetRowId,
    });
  }
}

class _AppState {
  final Map<String, List<SimMessage>> messages = {};
  final Set<String> receivedMessageIds = <String>{};
  final ListQueue<String> _receivedMessageOrder = ListQueue<String>();
  static const int receivedMessageCap = 5000;

  /// wire id for the app lifetime). Returns false when [id] was already seen.
  /// Null/empty ids carry no dedup signal and are treated as new.
  bool hasReceivedId(String? id) =>
      id != null && id.isNotEmpty && receivedMessageIds.contains(id);

  bool noteReceivedId(String? id) {
    if (id == null || id.isEmpty) return true;
    if (!receivedMessageIds.add(id)) return false;
    _receivedMessageOrder.addLast(id);
    while (receivedMessageIds.length > receivedMessageCap) {
      final oldest = _receivedMessageOrder.removeFirst();
      receivedMessageIds.remove(oldest);
    }
    return true;
  }

  /// SQLite store is the source of truth; this mirror previously grew without
  /// bound (every message for the app lifetime → OOM at ~100k messages).
  static const int conversationHistoryCap = 500;

  void addToHistory(String key, SimMessage msg) {
    final list = messages.putIfAbsent(key, () => []);
    list.add(msg);
    while (list.length > conversationHistoryCap) {
      list.removeAt(0);
    }
  }

  final Map<String, GroupInfo> groups = {};
  final Map<String, String> contacts = {};
  final Map<String, bool> onlineStatus = {};
  final Map<String, DateTime> lastSeen = {};
  String myPeerId = '';
  String transportPeerId = '';
  bool isInitialized = false;
  final Map<String, bool> blockedUsers = {};

  void clearForRestoredIdentity() {
    messages.clear();
    receivedMessageIds.clear();
    _receivedMessageOrder.clear();
    groups.clear();
    contacts.clear();
    onlineStatus.clear();
    lastSeen.clear();
    blockedUsers.clear();
    myPeerId = '';
    transportPeerId = '';
    isInitialized = false;
  }
}

final _state = _AppState();

class RustService {
  /// True after the P2P node and local runtime have been initialized.
  /// Replacing the database identity while this is true is not safe.
  bool get isInitialized => _state.isInitialized;

  static const _databaseKeyName = 'ghost.database.key.v1';
  static const _databaseKeyStorage = FlutterSecureStorage();

  /// transports without envelope ids (group sender-key messages).
  static int _sendCounter = 0;

  Future<Uint8List> _loadOrCreateDatabaseKey() async {
    final encodedKey = await _databaseKeyStorage.read(key: _databaseKeyName);
    if (encodedKey != null) {
      final key = Uint8List.fromList(base64Decode(encodedKey));
      if (key.length != 32) {
        key.fillRange(0, key.length, 0);
        throw StateError(
          'Stored database encryption key must contain 32 bytes',
        );
      }
      return key;
    }

    final key = Uint8List(32);
    final random = Random.secure();
    for (var i = 0; i < key.length; i++) {
      key[i] = random.nextInt(256);
    }
    try {
      await _databaseKeyStorage.write(
        key: _databaseKeyName,
        value: base64Encode(key),
      );
      return key;
    } catch (_) {
      key.fillRange(0, key.length, 0);
      rethrow;
    }
  }

  Future<void> _migrateLegacyMailboxInbox(String appDirectory) async {
    final legacyPath = p.join(appDirectory, 'ghost_sovereign.db');
    final legacyFile = File(legacyPath);
    if (!await legacyFile.exists()) return;

    final file = await legacyFile.open();
    late final Uint8List header;
    try {
      header = await file.read(16);
    } finally {
      await file.close();
    }
    if (String.fromCharCodes(header) != 'SQLite format 3\u0000') return;

    Database? legacyDatabase;
    Database? mailboxDatabase;
    try {
      legacyDatabase = await openDatabase(legacyPath, readOnly: true);
      final tables = await legacyDatabase.rawQuery(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
        ['mailbox_inbox'],
      );
      if (tables.isEmpty) return;

      final rows = await legacyDatabase.query(
        'mailbox_inbox',
        columns: ['id', 'payload', 'received_at'],
      );
      if (rows.isEmpty) return;

      final destination = await openDatabase(
        p.join(appDirectory, 'ghost_mailbox.db'),
      );
      mailboxDatabase = destination;
      await migrateLegacyMailboxRows(
        sourcePath: legacyPath,
        rows: rows,
        transaction: (migrate) => destination.transaction((transaction) async {
          await transaction.execute('''
            CREATE TABLE IF NOT EXISTS mailbox_inbox (
              id INTEGER PRIMARY KEY AUTOINCREMENT,
              payload BLOB NOT NULL,
              received_at INTEGER NOT NULL
            )
          ''');
          await transaction.execute('''
            CREATE TABLE IF NOT EXISTS mailbox_legacy_migrations (
              source_path TEXT NOT NULL,
              source_row_id INTEGER NOT NULL,
              target_row_id INTEGER NOT NULL,
              PRIMARY KEY (source_path, source_row_id)
            )
          ''');
          await migrate(_SqfliteLegacyMailboxMigrationWriter(transaction));
        }),
      );
    } finally {
      await mailboxDatabase?.close();
      await legacyDatabase?.close();
    }
  }

  final StreamController<SimMessage> _messageController =
      StreamController<SimMessage>.broadcast();
  Stream<SimMessage> get stream => _messageController.stream;

  final StreamController<CallSignalingMessage> _callSignalingController =
      StreamController<CallSignalingMessage>.broadcast();
  Stream<CallSignalingMessage> get callSignalingStream =>
      _callSignalingController.stream;

  final StreamController<Map<String, String>> _receiptController =
      StreamController<Map<String, String>>.broadcast();
  Stream<Map<String, String>> get receiptStream => _receiptController.stream;

  // subscribe instead of polling getTypingUserIds every second.
  final StreamController<TypingEvent> _typingEventController =
      StreamController<TypingEvent>.broadcast();
  Stream<TypingEvent> get typingStream => _typingEventController.stream;

  StreamSubscription<rust.OutboxMessage>? _inboxSubscription;
  Timer? _inboxReconnectTimer;
  final Set<String> _inflightOutboxIds = <String>{};
  final ListQueue<String> _recentOutboxIds = ListQueue<String>();
  final StreamController<LiveLocationUpdate> _liveLocationController =
      StreamController<LiveLocationUpdate>.broadcast();
  Future<void> _inboxWork = Future<void>.value();
  bool _disposed = false;

  Stream<LiveLocationUpdate> get liveLocationUpdates =>
      _liveLocationController.stream;

  Future<void> sendLiveLocationUpdate({
    required String peerId,
    required String conversationId,
    required String liveLocationId,
    required int sequence,
    required double latitude,
    required double longitude,
    required Duration remainingDuration,
  }) async {
    await rust.sendLiveLocationUpdate(
      peerId: peerId,
      conversationId: conversationId,
      liveLocationId: liveLocationId,
      sequence: BigInt.from(sequence),
      latitude: latitude,
      longitude: longitude,
      durationMs: BigInt.from(remainingDuration.inMilliseconds),
    );
  }

  Future<void> sendGroupMessage(String groupId, String text) async {
    final normalizedGroupId = groupId.trim();
    final trimmed = text.trim();
    if (normalizedGroupId.isEmpty || trimmed.isEmpty) {
      throw ArgumentError('Group ID and message are required');
    }
    await rust.sendGroupMessage(groupId: normalizedGroupId, text: trimmed);
  }

  /// Detects the host platform at runtime and returns a stable lowercase
  /// identifier suitable for persistence (push-token registration).
  ///
  /// Uses Flutter's [defaultTargetPlatform] instead of `dart:io` [Platform]
  /// so the result is identical on native and web builds, where `dart:io`
  /// platform getters are unavailable. The switch is exhaustive over
  /// [TargetPlatform]; the compiler enforces coverage of future enum values.
  static String detectPlatform() {
    if (kIsWeb) return 'web';
    switch (defaultTargetPlatform) {
      case TargetPlatform.android:
        return 'android';
      case TargetPlatform.iOS:
        return 'ios';
      case TargetPlatform.macOS:
        return 'macos';
      case TargetPlatform.windows:
        return 'windows';
      case TargetPlatform.linux:
        return 'linux';
      case TargetPlatform.fuchsia:
        return 'fuchsia';
    }
  }

  void dispose() {
    if (!_disposed) {
      unawaited(_inboxSubscription?.cancel() ?? Future<void>.value());
      _inboxSubscription = null;
      _inboxReconnectTimer?.cancel();
      _inboxReconnectTimer = null;
      _scheduledTimer?.cancel();
      _scheduledTimer = null;
      _presenceTimer?.cancel();
      _presenceTimer = null;
      _messageController.close();
      _callSignalingController.close();
      _receiptController.close();
      _typingEventController.close();
      _disposed = true;
      unawaited(_liveLocationController.close());
    }
  }

  Future<void> initBackend(String dbPath, String dbKey) async {
    try {
      final appDir = await getApplicationDocumentsDirectory();
      final actualDbPath = '${appDir.path}/ghost_sovereign.db';

      if (shouldMigrateLegacyMailboxInbox(
        isAndroid: Platform.isAndroid,
        isIOS: Platform.isIOS,
        isMacOS: Platform.isMacOS,
      )) {
        await _migrateLegacyMailboxInbox(appDir.path);
      }
      if (!Platform.isAndroid) {
        final databaseKey = await _loadOrCreateDatabaseKey();
        try {
          await rust.initDatabase(path: actualDbPath, key: databaseKey);
        } finally {
          databaseKey.fillRange(0, databaseKey.length, 0);
        }
      }
      _state.transportPeerId = await rust.initP2PNode();

      // Hydrate durable conversation list state (pin/mute/archive/folder/unread)
      await hydrateConversationStates();
      // Sweep expired disappearing / stories / typing indicators on startup
      await rust.sweepExpiredMessages();

      final profile = await rust.loadLocalProfile();
      if (profile != null) {
        _state.myPeerId = profile.userId;
        await rust.subscribeLocalInbox();
        // Subscribe to dedicated call topic ghost-call-{myPeerId} for signaling.
        // Failures are non-fatal: gossipsub may not be ready yet, retry via ensureCallSubscription().
        try {
          await rust.subscribeCallSignaling();
        } catch (e) {
          final _ = e;
        }
      }
      _state.isInitialized = true;
      _startInboxDelivery();
      startPresencePolling();
    } catch (e) {
      throw Exception('Failed to initialize Rust sovereign backend: $e');
    }
  }

  Future<void> ensureCallSubscription() async {
    if (_disposed) return;
    if (_state.myPeerId.isEmpty) {
      final profile = await rust.loadLocalProfile();
      if (profile != null) _state.myPeerId = profile.userId;
    }
    if (_state.myPeerId.isEmpty) return;
    await rust.subscribeCallSignaling();
  }

  Timer? _scheduledTimer;
  void _startInboxDelivery() {
    if (_disposed) return;
    unawaited(_inboxSubscription?.cancel() ?? Future<void>.value());
    _inboxSubscription = rust.inboxStream().listen(
      _queueInboxMessage,
      onError: (Object error, StackTrace stackTrace) {
        _reportRustServiceError('Inbox stream', error, stackTrace);
        _scheduleInboxReconnect();
      },
      onDone: _scheduleInboxReconnect,
    );
    unawaited(
      drainInboxNow().catchError((Object error, StackTrace stackTrace) {
        _reportRustServiceError('Inbox drain', error, stackTrace);
      }),
    );
    _scheduledTimer?.cancel();
    _scheduledTimer = Timer.periodic(const Duration(seconds: 15), (_) {
      unawaited(
        _checkScheduledDue().catchError((Object error, StackTrace stackTrace) {
          _reportRustServiceError(
            'Scheduled message processing',
            error,
            stackTrace,
          );
        }),
      );
    });
  }

  void _scheduleInboxReconnect() {
    if (_disposed || _inboxReconnectTimer?.isActive == true) return;
    _inboxReconnectTimer = Timer(const Duration(seconds: 1), () {
      _inboxReconnectTimer = null;
      _startInboxDelivery();
    });
  }

  Future<void> _checkScheduledDue() async {
    if (_disposed) return;
    final due = await getDueScheduled();
    for (final d in due) {
      final schedId = d.$1;
      final convId = d.$2;
      final senderId = d.$3;
      final plaintextBytes = d.$4;
      if (senderId != _state.myPeerId) continue;
      final peerId = convId.startsWith('conv_') ? convId.substring(5) : convId;
      final plaintext = String.fromCharCodes(plaintextBytes);
      if (plaintext.trim().isEmpty) continue;
      await sendTextAction(peerId, plaintext);
      await _markScheduledSent(schedId);
    }
  }

  Future<void> _markScheduledSent(String scheduledId) =>
      rust.markScheduledSent(scheduledId: scheduledId);

  /// Routes SQLCipher-backed outbox items and acknowledges each only after
  /// processing. The FRB stream provides immediate delivery; an explicit
  /// drain recovers durable items after startup or stream lag.
  bool _draining = false;

  Future<void> drainInboxNow() => _drainInboxGuarded();

  Future<void> _drainInboxGuarded() async {
    if (_disposed || _draining) return;
    _draining = true;
    try {
      await _drainInboxInner();
    } finally {
      _draining = false;
    }
  }

  Future<void> _drainInboxInner() async {
    const batchSize = 250;
    while (!_disposed) {
      final batch = await rust.getPendingOutboxMessages(limit: batchSize);
      if (batch.isEmpty) return;
      for (final item in batch) {
        if (_disposed || !await _processOutboxMessage(item)) return;
      }
      if (batch.length < batchSize) return;
    }
  }

  void _queueInboxMessage(rust.OutboxMessage item) {
    _inboxWork = _inboxWork
        .then<void>((_) async {
          await _processOutboxMessage(item);
        })
        .catchError((Object error, StackTrace stackTrace) {
          _reportRustServiceError('Inbox queue', error, stackTrace);
        });
  }

  Future<bool> _processOutboxMessage(rust.OutboxMessage item) async {
    if (_disposed) return false;
    if (_recentOutboxIds.contains(item.id)) {
      return true;
    }
    if (!_inflightOutboxIds.add(item.id)) return false;
    try {
      await _routeInboxMessage(item.message);
      await rust.acknowledgeOutboxMessages(ids: [item.id]);
      _recentOutboxIds.addLast(item.id);
      while (_recentOutboxIds.length > 1000) {
        _recentOutboxIds.removeFirst();
      }
      return true;
    } catch (error, stackTrace) {
      _reportRustServiceError('Outbox message processing', error, stackTrace);
      return false;
    } finally {
      _inflightOutboxIds.remove(item.id);
    }
  }

  Future<void> _routeInboxMessage(String raw) async {
    final Object? decoded;
    try {
      decoded = jsonDecode(raw);
    } catch (error) {
      return;
    }
    if (decoded is! Map<String, dynamic>) {
      return;
    }
    final envelope = decoded;
    final Object? type = envelope['type'];
    if (type == 'media') {
      await _handleIncomingMedia(envelope);
    } else if (type == 'group_message') {
      await _handleIncomingGroupMessage(envelope);
    } else if (type == 'channel_message') {
      await _handleIncomingChannelMessage(envelope);
    } else if (type == 'message') {
      await _handleIncomingDirectMessage(envelope);
    } else if (type == 'live_location') {
      final update = LiveLocationUpdate(
        liveLocationId: envelope['liveLocationId'] as String? ?? '',
        senderId: envelope['senderId'] as String? ?? '',
        conversationId: envelope['conversationId'] as String? ?? '',
        latitude: (envelope['latitude'] as num?)?.toDouble() ?? double.nan,
        longitude: (envelope['longitude'] as num?)?.toDouble() ?? double.nan,
        sequence: (envelope['sequence'] as num?)?.toInt() ?? -1,
        expiresAt: DateTime.fromMillisecondsSinceEpoch(
          (envelope['expiresAt'] as num?)?.toInt() ?? 0,
        ),
      );
      if (update.liveLocationId.isNotEmpty &&
          update.senderId.isNotEmpty &&
          update.latitude.isFinite &&
          update.longitude.isFinite &&
          update.expiresAt.isAfter(DateTime.now()) &&
          !_liveLocationController.isClosed) {
        _liveLocationController.add(update);
      }
    } else if (type == 'typing') {
      final convId = envelope['conversationId'] as String?;
      final isTyping = envelope['isTyping'] as bool? ?? true;
      final typingSender = envelope['senderId'] as String? ?? '';
      if (convId != null && convId.isNotEmpty) {
        if (isTyping) {
          await rust.startTyping(conversationId: convId);
        } else {
          await rust.stopTyping(conversationId: convId);
        }
        if (!_typingEventController.isClosed) {
          _typingEventController.add(
            TypingEvent(
              conversationId: convId,
              senderId: typingSender,
              isTyping: isTyping,
            ),
          );
        }
      }
    } else if (type == 'receipt') {
      // Envelope: {type: receipt, messageId, receiptType: delivered|read|failed, senderId}
      final msgId = envelope['messageId'] as String?;
      final receiptType = envelope['receiptType'] as String?;
      final senderId = envelope['senderId'] as String?;
      if (msgId == null ||
          msgId.trim().isEmpty ||
          receiptType == null ||
          senderId == null ||
          senderId.trim().isEmpty) {
        throw const FormatException('Malformed delivery receipt');
      }

      await rust.saveDeliveryReceipt(
        messageId: msgId,
        recipientId: senderId,
        receiptType: receiptType,
      );
      if (receiptType == 'read') {
        _state.lastSeen[senderId] = DateTime.now();
      }
      if (!_receiptController.isClosed) {
        _receiptController.add({
          'messageId': msgId,
          'receiptType': receiptType,
          'peerId': senderId,
        });
      }
    } else if (type is String) {
      final lower = type.toLowerCase();
      if (<String>{
            'offer',
            'answer',
            'icecandidate',
            'ice_candidate',
            'ice',
            'hangup',
            'reject',
          }.contains(lower) ||
          type == 'iceCandidate') {
        try {
          _callSignalingController.add(CallSignalingMessage.fromJson(envelope));
        } catch (error) {
          final _ = error;
        }
      }
    }
  }

  Future<void> _handleIncomingDirectMessage(
    Map<String, dynamic> envelope,
  ) async {
    // Rust private message envelope contains messageId, senderId, conversationId, timestamp
    // We hydrate SimMessage, FTS, unread, and local notification if not muted
    final messageId = envelope['messageId'] as String?;
    final senderId =
        envelope['senderId'] as String? ?? envelope['sender_id'] as String?;
    final conversationId =
        envelope['conversationId'] as String? ??
        envelope['conversation_id'] as String?;
    final timestamp =
        (envelope['timestamp'] as num?)?.toInt() ??
        DateTime.now().millisecondsSinceEpoch;
    if (senderId == null || senderId.isEmpty) return;

    final peerId = conversationId != null && conversationId.isNotEmpty
        ? conversationId
        : senderId;
    final normalizedPeerId = peerId.startsWith('conv_')
        ? peerId.substring(5)
        : peerId;
    if (_state.hasReceivedId(messageId)) return;
    final text = envelope['text'] is String ? envelope['text'] as String : null;
    if (messageId != null && text != null && text.isNotEmpty) {
      await rust.updateMessageSearchContent(
        messageId: messageId,
        decryptedContent: text,
      );
    }
    final isArchived = _archived[normalizedPeerId] ?? false;
    final isMuted = _muted[normalizedPeerId] ?? false;
    await incrementUnread(normalizedPeerId);
    if (!_state.noteReceivedId(messageId)) return;
    _state.lastSeen[senderId] = DateTime.now();
    _state.lastSeen[normalizedPeerId] = DateTime.now();
    final msg = SimMessage(
      id: messageId != null ? stableMessageId(messageId) : timestamp,
      peerId: normalizedPeerId,
      senderId: senderId,
      text: text ?? '',
      timestamp: timestamp,
    );
    _state.addToHistory(normalizedPeerId, msg);
    _messageController.add(msg);
    if (isMuted && !isArchived) {
      try {
        final senderName = _state.contacts[normalizedPeerId] ?? senderId;
        final preview = (text ?? '').length > 80
            ? (text ?? '').substring(0, 80)
            : (text ?? '');
        final payload = jsonEncode({
          'peerId': normalizedPeerId,
          'messageId': messageId,
        });
        await NotificationService.showMessageNotification(
          senderName: senderName,
          preview: preview,
          payload: payload,
          conversationId: normalizedPeerId,
        );
      } catch (_) {
        // A notification failure does not invalidate the persisted message.
      }
    }
    if (messageId != null) {
      unawaited(
        sendDeliveryReceipt(senderId, messageId).catchError((
          Object error,
          StackTrace stackTrace,
        ) {
          _reportRustServiceError('Delivery receipt', error, stackTrace);
        }),
      );
    }
  }

  Future<void> _handleIncomingMedia(Map<String, dynamic> envelope) async {
    final mediaType = envelope['mediaType'] as String? ?? 'file';
    final senderId = envelope['senderId'] as String? ?? '';
    final convIdRaw = envelope['conversationId'] as String? ?? senderId;
    final mediaId =
        envelope['mediaId'] as String? ?? envelope['messageId'] as String?;
    final fileName = envelope['fileName'] as String? ?? 'attachment';
    if (senderId.isEmpty) {
      throw const FormatException('Incoming media sender is missing');
    }
    if (_state.hasReceivedId(mediaId)) return;
    final peerId = convIdRaw.startsWith('conv_')
        ? convIdRaw.substring(5)
        : convIdRaw;
    final timestamp = DateTime.now().millisecondsSinceEpoch;
    final isSticker = mediaType == 'sticker';
    final isGif = mediaType == 'gif';
    final isLocation = mediaType == 'location';
    String? filePath;
    String? mappedName;
    if (isSticker) {
      filePath = 'sticker:$fileName';
      mappedName = 'sticker:$fileName';
    } else if (isGif) {
      filePath = 'gif:$fileName';
      mappedName = 'gif:$mediaId';
    } else if (isLocation) {
      // Location is represented by coordinates, not by a media path.
    }
    final msg = SimMessage(
      id: mediaId != null ? stableMessageId(mediaId) : timestamp,
      peerId: peerId.isNotEmpty ? peerId : senderId,
      senderId: senderId,
      text: isSticker
          ? 'Sticker'
          : isGif
          ? 'GIF'
          : null,
      filePath: filePath,
      fileName: mappedName ?? fileName,
      timestamp: timestamp,
    );
    final isMuted = _muted[peerId] ?? false;
    if (!isMuted) {
      await incrementUnread(peerId.isNotEmpty ? peerId : senderId);
    }
    if (!_state.noteReceivedId(mediaId)) return;
    _state.addToHistory(peerId.isNotEmpty ? peerId : senderId, msg);
    _messageController.add(msg);
  }

  Future<void> _handleIncomingGroupMessage(
    Map<String, dynamic> envelope,
  ) async {
    final Object? groupId = envelope['groupId'];
    final Object? senderId = envelope['senderId'];
    final Object? text = envelope['text'];
    if (groupId is! String || groupId.isEmpty) return;
    if (senderId is! String || senderId.isEmpty) return;
    if (text is! String) return;
    final messageId = envelope['messageId'] as String?;
    if (_state.hasReceivedId(messageId)) return;
    if (messageId != null) {
      await rust.updateMessageSearchContent(
        messageId: messageId,
        decryptedContent: text,
      );
    }
    final isMuted = _muted[groupId] ?? false;
    if (!isMuted) await incrementUnread(groupId);
    if (!_state.noteReceivedId(messageId)) return;

    final timestamp = DateTime.now().millisecondsSinceEpoch;
    final msg = SimMessage(
      id: messageId != null ? stableMessageId(messageId) : timestamp,
      peerId: groupId,
      groupId: groupId,
      senderId: senderId,
      text: text,
      timestamp: timestamp,
    );

    _state.addToHistory(groupId, msg);
    _messageController.add(msg);
  }

  Future<void> _handleIncomingChannelMessage(
    Map<String, dynamic> envelope,
  ) async {
    final channelId = envelope['channelId'] as String?;
    final senderId = envelope['senderId'] as String?;
    final text = envelope['text'] as String?;
    if (channelId == null ||
        channelId.isEmpty ||
        senderId == null ||
        text == null) {
      return;
    }
    final messageId = envelope['messageId'] as String?;
    if (_state.hasReceivedId(messageId)) return;
    if (messageId != null) {
      await rust.updateMessageSearchContent(
        messageId: messageId,
        decryptedContent: text,
      );
    }
    final isMuted = _muted[channelId] ?? false;
    if (!isMuted) await incrementUnread(channelId);
    if (!_state.noteReceivedId(messageId)) return;
    final ts = DateTime.now().millisecondsSinceEpoch;
    final msg = SimMessage(
      id: messageId != null ? stableMessageId(messageId) : ts,
      peerId: channelId,
      groupId: channelId,
      senderId: senderId,
      text: text,
      timestamp: ts,
    );
    _state.addToHistory(channelId, msg);
    _messageController.add(msg);
  }

  /// Sends 1:1 (or group, via [groupId]) text. Returns the wire message id
  /// `stableMessageId(wireId)` so receipts map to the bubble).
  Future<String> sendTextAction(
    String peerId,
    String text, {
    String? groupId,
    int? selfDestruct,
  }) async {
    if (peerId.isEmpty || text.trim().isEmpty) {
      throw ArgumentError('Peer ID and text are required');
    }
    // Group text travels over the sender-key wire protocol. Self-destruct
    // timers are not yet part of that protocol and are ignored for groups.
    if (groupId != null) {
      return sendGroupTextAction(groupId, text);
    }
    try {
      final messageId = await rust.sendPrivateMessage(
        peerId: peerId,
        text: text,
      );

      final timestamp = DateTime.now().millisecondsSinceEpoch;
      unawaited(indexMessageForSearch(messageId, text));
      final msg = SimMessage(
        id: stableMessageId(messageId),
        peerId: peerId,
        groupId: groupId,
        senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
        text: text,
        timestamp: timestamp,
        selfDestructSeconds: selfDestruct,
      );

      _state.addToHistory(peerId, msg);
      // already inserted the pending bubble; emitting here duplicated every
      // send (pending + echo via _onInbox).
      unawaited(drainInboxNow());
      return messageId;
    } catch (e) {
      throw Exception('Failed to send text action via Rust: $e');
    }
  }

  /// so no new Rust FFI is required; UI detects BEGIN:VCARD.
  Future<void> sendContactShare({
    required String peerId,
    required String contactName,
    required String contactPeerId,
    String contactPublicKey = '',
    String? groupId,
  }) async {
    final name = contactName.trim().isEmpty
        ? 'Ghost Contact'
        : contactName.trim();
    final pid = contactPeerId.trim();
    if (peerId.trim().isEmpty || pid.isEmpty) {
      throw ArgumentError('Peer ID and contact peer ID are required');
    }
    final key = contactPublicKey.trim().isEmpty ? pid : contactPublicKey.trim();
    final vcard =
        'BEGIN:VCARD\nVERSION:3.0\nFN:$name\n'
        'NICKNAME:$name\nNOTE:ghost-peer-id:$pid\nKEY;TYPE=Ed25519:$key\nEND:VCARD';
    if (groupId != null) {
      await sendGroupTextAction(groupId, vcard);
      return;
    }
    await sendTextAction(peerId, vcard);
  }

  Future<void> sendFileAction(
    String peerId,
    String filePath,
    String fileName, {
    String? groupId,
  }) async {
    try {
      if (peerId.isEmpty || filePath.isEmpty || fileName.isEmpty) {
        throw ArgumentError('Peer ID, file path, and file name are required');
      }
      if (groupId != null) {
        final group = _state.groups[groupId];
        if (group != null) {
          for (final memberId in group.members) {
            if (memberId == _state.myPeerId) continue;
            try {
              await sendFileAction(memberId, filePath, fileName);
            } catch (e) {
              final _ = e;
            }
          }
          final ts = DateTime.now().millisecondsSinceEpoch;
          final msg = SimMessage(
            id: ts,
            peerId: groupId,
            groupId: groupId,
            senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
            filePath: filePath,
            fileName: fileName,
            timestamp: ts,
          );
          _state.addToHistory(groupId, msg);
          return;
        }
        throw Exception('Group not found: $groupId');
      }

      final file = File(filePath);
      if (!file.existsSync()) {
        throw ArgumentError('File does not exist: $filePath');
      }

      final fileSize = await file.length();
      if (fileSize > 500 * 1024 * 1024) {
        throw ArgumentError('File size exceeds 500MB limit');
      }

      // Determine media type
      final ext = fileName.split('.').last.toLowerCase();
      String mediaType;
      String mimeType;
      if (['jpg', 'jpeg', 'png', 'gif', 'webp', 'heic'].contains(ext)) {
        mediaType = 'image';
        mimeType = 'image/$ext';
      } else if (['mp4', 'mov', 'avi', 'mkv', 'webm'].contains(ext)) {
        mediaType = 'video';
        mimeType = 'video/$ext';
      } else if (['mp3', 'wav', 'ogg', 'm4a', 'aac', 'flac'].contains(ext)) {
        mediaType = 'audio';
        mimeType = 'audio/$ext';
      } else {
        mediaType = 'file';
        mimeType = 'application/octet-stream';
      }

      // Get session key for this peer
      final sessionKeyId = await _getOrCreateSessionKey(peerId);
      if (sessionKeyId == null) {
        throw Exception('No session established with peer');
      }

      // Encrypt file
      final sessionKey = await _getSessionKeyBase64(sessionKeyId, peerId);
      if (sessionKey == null) {
        throw Exception('Session key not available');
      }

      final encryptResult = await rust.encryptMediaFile(
        filePath: filePath,
        sessionKeyBase64: sessionKey,
      );

      final chunks = encryptResult.$1;
      final nonce = encryptResult.$2;
      final fileHash = encryptResult.$3;

      // Send media message
      await rust.sendMediaMessage(
        peerId: peerId,
        conversationId: 'conv_$peerId',
        mediaType: mediaType,
        fileName: fileName,
        mimeType: mimeType,
        fileSize: BigInt.from(fileSize),
        chunksBase64: chunks,
        nonceBase64: nonce,
        fileHash: fileHash,
        sessionKeyId: sessionKeyId,
      );

      final timestamp = DateTime.now().millisecondsSinceEpoch;
      final msg = SimMessage(
        id: timestamp,
        peerId: peerId,
        groupId: groupId,
        senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
        filePath: filePath,
        fileName: fileName,
        timestamp: timestamp,
      );

      _state.addToHistory(peerId, msg);
    } catch (e) {
      throw Exception('Failed to send file via Rust: $e');
    }
  }

  Future<void> sendVoiceAction(
    String peerId,
    String voicePath, {
    String? groupId,
  }) async {
    try {
      if (peerId.isEmpty || voicePath.isEmpty) {
        throw ArgumentError('Peer ID and voice path are required');
      }
      if (groupId != null) {
        final group = _state.groups[groupId];
        if (group != null) {
          for (final memberId in group.members) {
            if (memberId == _state.myPeerId) continue;
            try {
              await sendVoiceAction(memberId, voicePath);
            } catch (e) {
              final _ = e;
            }
          }
          final ts = DateTime.now().millisecondsSinceEpoch;
          final msg = SimMessage(
            id: ts,
            peerId: groupId,
            groupId: groupId,
            senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
            voicePath: voicePath,
            fileName: 'Voice message',
            timestamp: ts,
          );
          _state.addToHistory(groupId, msg);
          return;
        }
        throw Exception('Group not found: $groupId');
      }

      final file = File(voicePath);
      if (!file.existsSync()) {
        throw ArgumentError('Voice file does not exist: $voicePath');
      }

      final fileSize = await file.length();
      if (fileSize > 50 * 1024 * 1024) {
        throw ArgumentError('Voice file size exceeds 50MB limit');
      }

      final sessionKeyId = await _getOrCreateSessionKey(peerId);
      if (sessionKeyId == null) {
        throw Exception('No session established with peer');
      }

      final sessionKey = await _getSessionKeyBase64(sessionKeyId, peerId);
      if (sessionKey == null) {
        throw Exception('Session key not available');
      }

      final encryptResult = await rust.encryptMediaFile(
        filePath: voicePath,
        sessionKeyBase64: sessionKey,
      );

      final chunks = encryptResult.$1;
      final nonce = encryptResult.$2;
      final fileHash = encryptResult.$3;

      await rust.sendMediaMessage(
        peerId: peerId,
        conversationId: 'conv_$peerId',
        mediaType: 'voice_note',
        fileName: 'Voice message.ogg',
        mimeType: 'audio/ogg',
        fileSize: BigInt.from(fileSize),
        chunksBase64: chunks,
        nonceBase64: nonce,
        fileHash: fileHash,
        sessionKeyId: sessionKeyId,
      );

      final timestamp = DateTime.now().millisecondsSinceEpoch;
      final msg = SimMessage(
        id: timestamp,
        peerId: peerId,
        groupId: groupId,
        senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
        voicePath: voicePath,
        fileName: 'Voice message',
        timestamp: timestamp,
      );

      _state.addToHistory(peerId, msg);
    } catch (e) {
      throw Exception('Failed to send voice via Rust: $e');
    }
  }

  Future<void> sendLocationAction(
    String peerId,
    double lat,
    double lng, {
    String? groupId,
  }) async {
    try {
      if (peerId.isEmpty) {
        throw ArgumentError('Peer ID is required');
      }
      if (groupId != null) {
        final group = _state.groups[groupId];
        if (group != null) {
          for (final memberId in group.members) {
            if (memberId == _state.myPeerId) continue;
            try {
              await sendLocationAction(memberId, lat, lng);
            } catch (e) {
              final _ = e;
            }
          }
          final ts = DateTime.now().millisecondsSinceEpoch;
          final msg = SimMessage(
            id: ts,
            peerId: groupId,
            groupId: groupId,
            senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
            latitude: lat,
            longitude: lng,
            timestamp: ts,
          );
          _state.addToHistory(groupId, msg);
          return;
        }
        throw Exception('Group not found: $groupId');
      }
      if (lat < -90 || lat > 90 || lng < -180 || lng > 180) {
        throw ArgumentError('Invalid coordinates');
      }

      final sessionKeyId = await _getOrCreateSessionKey(peerId);
      if (sessionKeyId == null) {
        throw Exception('No session established with peer');
      }

      await rust.sendLocationMessage(
        peerId: peerId,
        conversationId: 'conv_$peerId',
        latitude: lat,
        longitude: lng,
        sessionKeyId: sessionKeyId,
      );

      final timestamp = DateTime.now().millisecondsSinceEpoch;
      final msg = SimMessage(
        id: timestamp,
        peerId: peerId,
        groupId: groupId,
        senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
        latitude: lat,
        longitude: lng,
        timestamp: timestamp,
      );

      _state.addToHistory(peerId, msg);
    } catch (e) {
      throw Exception('Failed to send location via Rust: $e');
    }
  }

  /// Creates a new authenticated group and distributes sender keys.
  ///
  /// The Rust engine generates a fresh hybrid (X25519 + Kyber) group session,
  /// persists it, and pushes signed sender-key distributions plus welcome
  /// packets to every member over their authenticated 1:1 sessions.
  static const int maxGroupMembers = 256;
  static const int groupFanoutWarnThreshold = 50;
  Future<GroupInfo> createGroup(String name, List<String> members) async {
    final String groupName = name.trim();
    if (groupName.isEmpty) {
      throw ArgumentError('Group name cannot be empty');
    }

    final String myPeerId = await getMyPeerId();
    if (myPeerId.isEmpty) {
      throw Exception('No local profile loaded');
    }

    // Trim, deduplicate, and exclude self — the engine skips the owner when
    // building key distributions, so it must not appear in the member list.
    final Set<String> uniqueMembers = <String>{};
    for (final String member in members) {
      final String trimmed = member.trim();
      if (trimmed.isNotEmpty && trimmed != myPeerId) {
        uniqueMembers.add(trimmed);
      }
    }
    if (uniqueMembers.length + 1 > maxGroupMembers) {
      throw ArgumentError(
        'Group exceeds $maxGroupMembers members (P2P fan-out limit)',
      );
    }

    try {
      final groupId = await rust.createGroup(
        groupName: groupName,
        memberIds: uniqueMembers.toList(),
      );

      final info = GroupInfo(
        id: groupId,
        name: groupName,
        members: <String>[myPeerId, ...uniqueMembers],
        createdBy: myPeerId,
        createdAt: DateTime.now().millisecondsSinceEpoch,
      );
      _state.groups[groupId] = info;
      return info;
    } catch (e) {
      throw Exception('Failed to create group via Rust: $e');
    }
  }

  Future<void> addMemberToGroup(String groupId, String peerId) async {
    final String normalizedGroupId = groupId.trim();
    final String memberId = peerId.trim();
    if (normalizedGroupId.isEmpty || memberId.isEmpty) {
      throw ArgumentError('Group ID and member ID are required');
    }
    if (memberId == await getMyPeerId()) return;
    final cachedForAuth = _state.groups[normalizedGroupId];
    if (cachedForAuth != null) {
      final myId = await getMyPeerId();
      final myRole =
          cachedForAuth.roles[myId] ??
          (cachedForAuth.createdBy == myId ? 'owner' : 'member');
      if (myRole != 'owner' && myRole != 'admin') {
        throw Exception(
          'Only owner/admin can add members (your role: $myRole)',
        );
      }
      if (cachedForAuth.members.length + 1 > maxGroupMembers) {
        throw Exception('Group is full ($maxGroupMembers members max)');
      }
    }

    try {
      await rust.addMember(
        groupId: normalizedGroupId,
        memberId: memberId,
        // The engine seals key material for this identity; display names are
        // cosmetic. Use the locally known pet name when available.
        displayName: _state.contacts[memberId] ?? memberId,
      );

      final GroupInfo? cached = _state.groups[normalizedGroupId];
      if (cached != null && !cached.members.contains(memberId)) {
        final roles = Map<String, String>.of(cached.roles)
          ..[memberId] = 'member';
        _state.groups[normalizedGroupId] = GroupInfo(
          id: cached.id,
          name: cached.name,
          members: <String>[...cached.members, memberId],
          createdBy: cached.createdBy,
          createdAt: cached.createdAt,
          roles: roles,
        );
      }
    } catch (e) {
      throw Exception('Failed to add member via Rust: $e');
    }
  }

  Future<void> removeMemberFromGroup(String groupId, String peerId) async {
    final String normalizedGroupId = groupId.trim();
    final String memberId = peerId.trim();
    if (normalizedGroupId.isEmpty || memberId.isEmpty) {
      throw ArgumentError('Group ID and member ID are required');
    }
    final cachedForAuth = _state.groups[normalizedGroupId];
    if (cachedForAuth != null) {
      final myId = await getMyPeerId();
      final myRole =
          cachedForAuth.roles[myId] ??
          (cachedForAuth.createdBy == myId ? 'owner' : 'member');
      final targetRole = cachedForAuth.roles[memberId] ?? 'member';
      if (myRole != 'owner' && myRole != 'admin') {
        throw Exception('Only owner/admin can remove members');
      }
      if (targetRole == 'owner') throw Exception('Cannot remove group owner');
      if (myRole == 'admin' && targetRole == 'admin') {
        throw Exception('Admins cannot remove other admins (owner only)');
      }
    }

    try {
      // Owner-only per the engine; it rejects self-removal atomically.
      await rust.removeMember(groupId: normalizedGroupId, memberId: memberId);

      final GroupInfo? cached = _state.groups[normalizedGroupId];
      if (cached != null && cached.members.contains(memberId)) {
        final roles = Map<String, String>.of(cached.roles)..remove(memberId);
        _state.groups[normalizedGroupId] = GroupInfo(
          id: cached.id,
          name: cached.name,
          members: cached.members.where((m) => m != memberId).toList(),
          createdBy: cached.createdBy,
          createdAt: cached.createdAt,
          roles: roles,
        );
      }
    } catch (e) {
      throw Exception('Failed to remove member via Rust: $e');
    }
  }

  Future<void> leaveGroup(String groupId) async {
    final gid = groupId.trim();
    if (gid.isEmpty) throw ArgumentError('Group ID required');
    try {
      await rust.leaveGroup(groupId: gid);
      _state.groups.remove(gid);
      _state.messages.remove(gid);
    } catch (e) {
      final myId = await getMyPeerId();
      await removeMemberFromGroup(gid, myId);
    }
  }

  Future<void> saveMessageBookmark(
    String messageId,
    String? conversationId,
    String? senderId,
    String? tags,
    String? note,
  ) async {
    await rust.saveMessageBookmark(
      messageId: messageId,
      folderId: conversationId,
      tags: tags,
      notes: note,
    );
  }

  Future<void> unsaveMessageBookmark(String messageId) async {
    await rust.unsaveMessageBookmark(messageId: messageId);
  }

  Future<void> pinMessage(
    String conversationId,
    String messageId,
    String? expiresAtIso,
  ) async {
    final expiresAt = expiresAtIso == null
        ? null
        : DateTime.parse(expiresAtIso);
    await rust.pinMessage(
      conversationId: conversationId,
      messageId: messageId,
      expiresAt: expiresAt == null
          ? null
          : frb.PlatformInt64Util.from(expiresAt.millisecondsSinceEpoch),
    );
  }

  Future<void> unpinMessage(String conversationId, String messageId) async {
    await rust.unpinMessage(
      conversationId: conversationId,
      messageId: messageId,
    );
  }

  Future<String> createMessageThread(
    String conversationId,
    String rootMessageId,
    String title,
  ) async {
    return await rust.createMessageThread(
      conversationId: conversationId,
      rootMessageId: rootMessageId,
      title: title,
    );
  }

  Future<String> createGroupCallSession(
    String callId,
    String groupId,
    String? title,
    int maxParticipants,
    bool recordEnabled,
    bool allowScreenShare,
  ) async {
    return await rust.createGroupCall(
      groupId: groupId,
      maxParticipants: maxParticipants,
      recordingEnabled: recordEnabled,
      screenShareEnabled: allowScreenShare,
    );
  }

  Future<dynamic> getGroupCallSession(String callId) async {
    return await rust.getGroupCallSession(callId: callId);
  }

  Future<List<dynamic>> searchMessagesAdvanced(
    String query,
    String? conversationId,
    String? senderId,
    String? mediaTypes,
    DateTime? dateFrom,
    DateTime? dateTo,
    bool? hasMedia,
    bool? hasLinks,
    bool? hasPolls,
    bool? isPinned,
    bool? isSaved,
    int limit,
    int offset,
  ) async {
    final results = await rust.searchMessagesAdvanced(
      query: query,
      conversationId: conversationId,
      senderId: senderId,
      mediaTypes: mediaTypes == null ? null : [mediaTypes],
      dateFrom: dateFrom?.millisecondsSinceEpoch,
      dateTo: dateTo?.millisecondsSinceEpoch,
      hasMedia: hasMedia,
      hasLinks: hasLinks,
      hasPolls: hasPolls,
      isPinned: isPinned,
      isSaved: isSaved,
      limit: limit,
      offset: offset,
    );
    return results;
  }

  Future<String> createSearchFilter(
    String name,
    String? query,
    String? conversationId,
    String? senderId,
    String? mediaTypes,
    DateTime? dateFrom,
    DateTime? dateTo,
    bool? hasMedia,
    bool? hasLinks,
    bool? hasPolls,
    bool? isPinned,
    bool? isSaved,
    DateTime? createdAt,
  ) async {
    return await rust.createSearchFilter(
      name: name,
      query: query,
      conversationId: conversationId,
      senderId: senderId,
      mediaTypes: mediaTypes,
      dateFrom: dateFrom?.millisecondsSinceEpoch,
      dateTo: dateTo?.millisecondsSinceEpoch,
      hasMedia: hasMedia,
      hasLinks: hasLinks,
      hasPolls: hasPolls,
      isPinned: isPinned,
      isSaved: isSaved,
    );
  }

  String groupRole(String groupId, String peerId) {
    final g = _state.groups[groupId];
    if (g == null) return 'member';
    if (g.createdBy == peerId) return 'owner';
    return g.roles[peerId] ?? 'member';
  }

  Future<bool> isGroupOwner(String groupId) async {
    final myId = await getMyPeerId();
    final g = _state.groups[groupId];
    if (g == null) return false;
    return g.createdBy == myId;
  }

  Future<bool> isGroupAdminOrOwner(String groupId) async {
    final myId = await getMyPeerId();
    final r = groupRole(groupId, myId);
    return r == 'owner' || r == 'admin';
  }

  /// Owner-only: promote member -> admin.
  Future<void> promoteToAdmin(String groupId, String peerId) async {
    final gid = groupId.trim();
    final mid = peerId.trim();
    if (gid.isEmpty || mid.isEmpty) {
      throw ArgumentError('groupId/peerId required');
    }
    final g = _state.groups[gid];
    if (g == null) throw Exception('Group not found');
    final myId = await getMyPeerId();
    if (g.createdBy != myId) throw Exception('Only owner can promote admins');
    if (!g.members.contains(mid)) throw Exception('Not a member');
    if (g.roles[mid] == 'owner') {
      throw Exception('Owner cannot be demoted via promote');
    }
    final roles = Map<String, String>.of(g.roles)..[mid] = 'admin';
    await _saveGroupRoles(gid, roles);
    _state.groups[gid] = GroupInfo(
      id: g.id,
      name: g.name,
      members: g.members,
      createdBy: g.createdBy,
      createdAt: g.createdAt,
      roles: roles,
    );
  }

  /// Owner-only: demote admin -> member.
  Future<void> demoteToMember(String groupId, String peerId) async {
    final gid = groupId.trim();
    final mid = peerId.trim();
    if (gid.isEmpty || mid.isEmpty) {
      throw ArgumentError('groupId/peerId required');
    }
    final g = _state.groups[gid];
    if (g == null) throw Exception('Group not found');
    final myId = await getMyPeerId();
    if (g.createdBy != myId) throw Exception('Only owner can demote admins');
    if (g.roles[mid] != 'admin') throw Exception('Target is not an admin');
    final roles = Map<String, String>.of(g.roles)..[mid] = 'member';
    await _saveGroupRoles(gid, roles);
    _state.groups[gid] = GroupInfo(
      id: g.id,
      name: g.name,
      members: g.members,
      createdBy: g.createdBy,
      createdAt: g.createdAt,
      roles: roles,
    );
  }

  /// P0: rotate (rekey) the active 1:1 session. Preserves session_id.
  Future<String> rotateSession(String peerId) async {
    final id = peerId.trim();
    if (id.isEmpty) throw ArgumentError('peerId required');
    try {
      return await rust.rotateSessionForPeer(peerId: id);
    } catch (e) {
      throw Exception('Rotate failed: $e');
    }
  }

  /// P0 durability: SQLCipher-persisted role overrides, applied on each
  /// group listing so fresh Rust rows retain admin grants.
  Map<String, Map<String, String>> _persistedRoles = {};
  bool _rolesLoaded = false;

  void _applyPersistedRoles() {
    if (_persistedRoles.isEmpty) return;
    for (final entry in _persistedRoles.entries) {
      final g = _state.groups[entry.key];
      if (g == null) continue;
      final roles = Map<String, String>.of(g.roles);
      entry.value.forEach((k, v) {
        if (k.isNotEmpty && (v == 'admin' || v == 'member')) roles[k] = v;
      });
      _state.groups[entry.key] = GroupInfo(
        id: g.id,
        name: g.name,
        members: g.members,
        createdBy: g.createdBy,
        createdAt: g.createdAt,
        roles: roles,
      );
    }
  }

  Future<void> _loadGroupRoles() async {
    if (_rolesLoaded) return;
    final records = await rust.loadGroupMemberRoles();
    final loaded = <String, Map<String, String>>{};
    for (final record in records) {
      if (record.peerId.isNotEmpty &&
          (record.role == 'admin' || record.role == 'member')) {
        loaded.putIfAbsent(record.groupId, () => {})[record.peerId] =
            record.role;
      }
    }
    _persistedRoles = loaded;
    _rolesLoaded = true;
  }

  Future<void> _saveGroupRoles(
    String groupId,
    Map<String, String> roles,
  ) async {
    final roleEntries = roles.entries
        .where((entry) => entry.value == 'admin' || entry.value == 'member')
        .toList();
    await rust.saveGroupMemberRoles(
      groupId: groupId,
      peerIds: roleEntries.map((entry) => entry.key).toList(),
      roles: roleEntries.map((entry) => entry.value).toList(),
    );
    if (roleEntries.isEmpty) {
      _persistedRoles.remove(groupId);
    } else {
      _persistedRoles[groupId] = Map.fromEntries(roleEntries);
    }
  }

  String buildGroupInviteLink(String groupId) {
    final g = _state.groups[groupId];
    if (g == null || g.id.isEmpty) return '';
    final params = {
      'gid': g.id,
      'name': g.name,
      'owner': g.createdBy,
    }.entries.map((e) => '${e.key}=${Uri.encodeComponent(e.value)}').join('&');
    return 'ghost://group?$params';
  }

  /// Parses `ghost://group?gid=...`. Returns {gid, name, owner} or throws.
  Map<String, String> parseGroupInviteLink(String link) {
    final raw = link.trim();
    if (!raw.startsWith('ghost://group')) {
      throw ArgumentError('Not a group invite link');
    }
    final uri = Uri.tryParse(raw);
    if (uri == null) throw ArgumentError('Invalid invite link');
    final gid = (uri.queryParameters['gid'] ?? '').trim();
    if (gid.isEmpty) throw ArgumentError('Invite link missing gid');
    return {
      'gid': gid,
      'name': (uri.queryParameters['name'] ?? 'Group').trim(),
      'owner': (uri.queryParameters['owner'] ?? '').trim(),
    };
  }

  /// Lists groups from the durable local store.
  ///
  /// Reads through the sync listing API (which queries `load_groups_for_user`)
  /// and merges in membership rosters accumulated this session; the roster
  /// table itself is not yet exposed over FFI, so listed groups carry at
  /// least their owner until a member operation refreshes the cache.
  Future<List<GroupInfo>> getGroups() async {
    final String myPeerId = await getMyPeerId();
    if (myPeerId.isEmpty) return const <GroupInfo>[];

    try {
      final rows = await rust.getGroupsForSync(targetDeviceId: myPeerId);

      final List<GroupInfo> groups = <GroupInfo>[];
      for (final Object? row in rows) {
        if (row is! Map<Object?, Object?>) continue;

        final Object? id = row['groupId'];
        final Object? name = row['groupName'];
        final Object? owner = row['ownerId'];
        final Object? createdAt = row['createdAt'];
        if (id is! String || id.isEmpty) continue;

        final GroupInfo? cached = _state.groups[id];
        groups.add(
          GroupInfo(
            id: id,
            name: name is String && name.isNotEmpty ? name : 'Unnamed Group',
            members:
                cached?.members ??
                <String>[if (owner is String && owner.isNotEmpty) owner],
            createdBy: owner is String ? owner : (cached?.createdBy ?? ''),
            createdAt: createdAt is int ? createdAt : (cached?.createdAt ?? 0),
            roles: cached?.roles,
          ),
        );
      }

      // Groups created or joined this session may predate the durable row
      // on remote epochs; keep them visible until the next listing.
      for (final MapEntry<String, GroupInfo> entry in _state.groups.entries) {
        if (!groups.any((g) => g.id == entry.key)) {
          groups.add(entry.value);
        }
      }

      _state.groups
        ..clear()
        ..addEntries(groups.map((g) => MapEntry(g.id, g)));

      // Re-apply persisted role overrides after loading the Rust group rows.
      await _loadGroupRoles();
      _applyPersistedRoles();

      return List<GroupInfo>.unmodifiable(_state.groups.values.toList());
    } catch (e) {
      throw Exception('Failed to load groups via Rust: $e');
    }
  }

  /// Sends an end-to-end encrypted message to every member of a group.
  ///
  /// The engine encrypts with the group's sender-key session (ratcheted per
  /// iteration), signs the packet, persists the local copy, and fans out to
  /// all members. A local echo is appended to the group transcript so the UI
  /// updates without waiting on network round-trips.
  Future<String> sendGroupTextAction(String groupId, String text) async {
    final String normalizedGroupId = groupId.trim();
    final String trimmedText = text.trim();
    if (normalizedGroupId.isEmpty || trimmedText.isEmpty) {
      throw ArgumentError('Group ID and message text are required');
    }

    try {
      await rust.sendGroupMessage(
        groupId: normalizedGroupId,
        text: trimmedText,
      );

      final timestamp = DateTime.now().millisecondsSinceEpoch;
      // so bubbles still use the stable derivation (no ms-timestamp ids).
      final wireId = 'group:$normalizedGroupId:$timestamp:${_sendCounter++}';
      final msg = SimMessage(
        id: stableMessageId(wireId),
        peerId: normalizedGroupId,
        groupId: normalizedGroupId,
        senderId: _state.myPeerId.isNotEmpty ? _state.myPeerId : 'me',
        text: trimmedText,
        timestamp: timestamp,
      );

      _state.addToHistory(normalizedGroupId, msg);
      unawaited(drainInboxNow());
      return wireId;
    } catch (e) {
      throw Exception('Failed to send group message via Rust: $e');
    }
  }

  Future<String> createProfile(String name, String pin) async {
    try {
      final userId = await rust.createProfile(
        displayName: name,
        pin: pin.isNotEmpty ? pin : null,
        protectWithPin: pin.isNotEmpty,
        biometricEnabled: false,
      );

      _state.myPeerId = userId;

      final mnemonic = rust.generateMnemonic();
      if (_state.isInitialized) await rust.subscribeLocalInbox();
      return mnemonic;
    } catch (e) {
      throw Exception('Failed to create secure Rust profile: $e');
    }
  }

  Future<String> finishIdentitySetup(String pin) async {
    final unlocked = await rust.unlockProfile(pin: pin);
    if (!unlocked) throw StateError('PIN could not unlock the new profile');

    final peerId = await rust.initP2PNode();
    _state.transportPeerId = peerId;
    final profile = await rust.loadLocalProfile();
    if (profile == null) {
      throw StateError('The new profile could not be loaded');
    }
    _state.myPeerId = profile.userId;
    _state.isInitialized = true;

    await rust.subscribeLocalInbox();
    _startInboxDelivery();
    await publishCurrentHybridPrekeyBundle();
    return getMyQrData();
  }

  /// Rebind runtime delivery subscriptions after an encrypted backup has
  /// replaced the local profile database during onboarding.
  Future<void> activateRestoredProfile() async {
    final profile = await rust.loadLocalProfile();
    if (profile == null || profile.userId.trim().isEmpty) {
      throw StateError('The restored profile could not be loaded');
    }

    // Drop any in-memory state belonging to the identity that was replaced.
    _state.clearForRestoredIdentity();
    _state.myPeerId = profile.userId;

    // A running P2P node cannot change its Ed25519 peer identity in place.
    // The Rust restore API rejects that case before swapping the database.
    // Here the node is started from the newly restored identity. Keep local
    // restore successful if the device is offline; networking can retry later.
    try {
      _state.transportPeerId = await rust.initP2PNode();
      _state.isInitialized = true;
    } catch (error) {
      _reportRustServiceError(
        'Restored profile P2P startup',
        error,
        StackTrace.current,
      );
    }

    try {
      await hydrateConversationStates();
    } catch (error) {
      _reportRustServiceError(
        'Restored profile conversation state hydration',
        error,
        StackTrace.current,
      );
    }
    try {
      await rust.subscribeLocalInbox();
    } catch (error) {
      _reportRustServiceError(
        'Restored profile inbox subscription',
        error,
        StackTrace.current,
      );
    }
    try {
      await rust.subscribeCallSignaling();
    } catch (error) {
      _reportRustServiceError(
        'Restored profile call subscription',
        error,
        StackTrace.current,
      );
    }
    _startInboxDelivery();
    startPresencePolling();
  }

  Future<String> assignSuggestedUsername(String displayName) async {
    final existing = await rust.getUsername();
    if (existing != null && existing.isNotEmpty) return existing;

    var stem = displayName.toLowerCase().replaceAll(RegExp(r'[^a-z0-9_]'), '');
    if (stem.length < 3) stem = '${stem}ghost';
    if (stem.length > 24) stem = stem.substring(0, 24);
    for (var suffix = 1; suffix <= 100; suffix++) {
      final candidate = '${stem}_$suffix';
      if (await rust.isUsernameAvailable(username: candidate)) {
        await rust.setUsername(username: candidate);
        return candidate;
      }
    }
    throw StateError('No available username could be suggested');
  }

  Future<void> restoreProfile(String mnemonic, String name, String pin) async {
    try {
      final seed = rust.seedFromMnemonic(
        mnemonic: mnemonic,
        passphrase: pin.isNotEmpty ? pin : null,
      );
      final userId = await rust.restoreProfileFromSeed(
        seed: seed,
        displayName: name,
        pin: pin,
      );
      _state.myPeerId = userId;
      if (_state.isInitialized) await rust.subscribeLocalInbox();
    } catch (e) {
      throw Exception('Failed to restore Rust profile: $e');
    }
  }

  Future<String> getMyPeerId() async => _state.myPeerId;

  Future<Map<String, dynamic>?> getProfile() async {
    final profile = await rust.loadLocalProfile();
    if (profile == null) return null;
    _state.myPeerId = profile.userId;
    return {
      'userId': profile.userId,
      'displayName': profile.displayName,
      'ed25519Public': profile.ed25519Public,
      'protected': profile.protected,
    };
  }

  Future<String> publishCurrentHybridPrekeyBundle({
    int oneTimePrekeyCount = 100,
    int expiresInDays = 30,
  }) async {
    final profile = await rust.loadLocalProfile();
    if (profile == null || profile.userId.trim().isEmpty) {
      throw StateError(
        'Create or unlock an identity before publishing prekeys.',
      );
    }
    final userId = profile.userId;
    _state.myPeerId = userId;

    final existing = await rust.getLocalPrekeyBundle(userId: userId);
    if (existing != null) {
      try {
        return await rust.publishPrekeyBundle(bundleId: existing.bundleId);
      } catch (error) {
        if (!error.toString().contains('PREKEY_BUNDLE_REGENERATE_REQUIRED')) {
          rethrow;
        }
      }
    }

    final bundleId = await rust.generatePrekeyBundle(
      userId: userId,
      numOneTimePrekeys: oneTimePrekeyCount,
      expiresInDays: expiresInDays,
    );
    return rust.publishPrekeyBundle(bundleId: bundleId);
  }

  Future<void> saveContact(String peerId, String name, String publicKey) async {
    if (peerId.isEmpty || name.isEmpty) return;
    try {
      await rust.addContact(peerId: peerId, name: name, publicKey: publicKey);
      _state.contacts[peerId] = name;
      // Initialize as offline; periodic poll will flip to online when transport session exists.
      _state.onlineStatus[peerId] = false;
      // Ensure conversation row exists for durable pin/mute/folder
      try {
        await rust.ensureConversationRow(
          peerId: peerId,
          lastMessage: null,
          updatedAt: frb.PlatformInt64Util.from(
            DateTime.now().millisecondsSinceEpoch,
          ),
        );
      } catch (_) {
        final _ = null;
      }
    } catch (e) {
      throw Exception('Failed to save contact via Rust: $e');
    }
  }

  Timer? _presenceTimer;
  void startPresencePolling() {
    _presenceTimer?.cancel();
    _presenceTimer = Timer.periodic(const Duration(seconds: 5), (_) async {
      if (_disposed) return;
      try {
        final online = await getOnlinePeerIds();
        final now = DateTime.now();
        for (final id in _state.contacts.keys) {
          final wasOnline = _state.onlineStatus[id] ?? false;
          final isOnline = online.contains(id);
          _state.onlineStatus[id] = isOnline;
          if (isOnline) _state.lastSeen[id] = now;
          // Transition online->offline: freeze last-seen at disconnect moment.
          if (wasOnline && !isOnline) _state.lastSeen[id] ??= now;
        }
      } catch (_) {
        final _ = null;
      }
    });
  }

  /// traffic and on online heartbeat.
  DateTime? getLastSeen(String peerId) => _state.lastSeen[peerId];

  /// Human label: Online / Last seen ... / Never seen.
  String presenceLabel(String peerId) {
    if (_state.onlineStatus[peerId] == true) return 'Online';
    final seen = _state.lastSeen[peerId];
    if (seen == null) return 'Offline';
    final diff = DateTime.now().difference(seen);
    if (diff.inMinutes < 1) return 'Last seen just now';
    if (diff.inMinutes < 60) return 'Last seen ${diff.inMinutes}m ago';
    if (diff.inHours < 24) return 'Last seen ${diff.inHours}h ago';
    return 'Last seen ${diff.inDays}d ago';
  }

  /// Sends the receipt through the authenticated peer-message transport.
  Future<void> _sendReceipt(
    String peerId,
    String messageId,
    String receiptType,
  ) async {
    final pid = peerId.trim();
    final mid = messageId.trim();
    if (pid.isEmpty || mid.isEmpty) {
      throw ArgumentError('Peer ID and message ID are required for receipts');
    }
    if (pid == _state.myPeerId) return;
    final payload = jsonEncode({
      'type': 'receipt',
      'messageId': mid,
      'receiptType': receiptType,
      'senderId': _state.myPeerId,
      'timestamp': DateTime.now().millisecondsSinceEpoch,
    });
    await rust.sendPeerMessage(
      peerId: pid,
      encryptedPayload: payload.codeUnits,
    );
    unawaited(drainInboxNow());
  }

  Future<void> sendDeliveryReceipt(String peerId, String messageId) =>
      _sendReceipt(peerId, messageId, 'delivered');

  Future<void> sendReadReceipt(String peerId, String messageId) =>
      _sendReceipt(peerId, messageId, 'read');

  /// 1:1 conversation. Callers pass wire messageIds (Rust message_id strings).
  Future<void> sendReadReceiptsForConversation(
    String peerId,
    List<String> wireMessageIds,
  ) async {
    final pid = peerId.trim();
    if (pid.isEmpty) {
      throw ArgumentError('Peer ID cannot be empty');
    }
    if (wireMessageIds.isEmpty) return;
    if (wireMessageIds.any((id) => id.trim().isEmpty)) {
      throw ArgumentError('Wire message IDs cannot be empty');
    }
    for (final mid in wireMessageIds) {
      await sendReadReceipt(pid, mid);
    }
  }

  Future<List<(String, String, String)>> getContacts() async {
    final contacts = await rust.loadContacts();
    return contacts.map((e) => (e.$1, e.$2 ?? 'No Name', e.$1)).toList();
  }

  Future<List<(String, String?)>> getConversationsWithState() async {
    final conversations = await rust.getConversationsWithState();
    return conversations
        .map((conversation) => (conversation.$1, conversation.$2))
        .toList();
  }

  /// Returns the set of peer IDs with an active connection in the libp2p
  /// swarm. This is the authoritative presence signal: a peer is online only
  /// while a transport-level session exists.
  ///
  /// Throws if the P2P node has not been initialized yet; callers decide the
  /// fallback policy (initial load vs. periodic refresh).
  Future<Set<String>> getOnlinePeerIds() async {
    final peers = await rust.getConnectedPeers();
    // Value-equality set: peer ID strings originate from independent FFI
    // decodings, so lookups must compare content, not instance identity.
    return Set<String>.of(peers);
  }

  /// Look up a peer's public key (peer ID is the Ed25519 public key in this system)
  Future<String> getPublicKeyForPeer(String peerId) async {
    final contacts = await getContacts();
    for (final contact in contacts) {
      if (contact.$1 == peerId) return contact.$3;
    }
    throw Exception('Public key not found for peer: $peerId');
  }

  Future<String> getMyTransportPeerId() async {
    if (_state.transportPeerId.isEmpty) {
      _state.transportPeerId = await rust.initP2PNode();
    }
    return _state.transportPeerId;
  }

  Future<List<String>> getListenAddresses() async {
    try {
      return await rust.getListenAddresses();
    } catch (e) {
      return [];
    }
  }

  Future<String> getMyQrData() async {
    final cryptoPeerId = _state.myPeerId.trim();
    if (cryptoPeerId.isEmpty) return '';
    final transportPeerId = await getMyTransportPeerId();
    final addrs = await getListenAddresses();
    final firstPublicAddr = addrs.isNotEmpty ? addrs.first : '';
    return 'ghost_peer|$cryptoPeerId|$transportPeerId|$firstPublicAddr';
  }

  /// Returns a deep link for manual sharing fallback: `ghost://add?peer=<base64_peer_id>`
  String buildInviteLink() {
    final id = _state.myPeerId.trim();
    if (id.isEmpty) return '';
    final query = <String, String>{'peer': id};
    if (_state.transportPeerId.isNotEmpty) {
      query['transportPeer'] = _state.transportPeerId;
    }
    return Uri(scheme: 'ghost', host: 'add', queryParameters: query).toString();
  }

  /// Parses QR payload (ghost_peer|cryptoId|transportId, ghost://add?peer=...,
  /// JSON, or raw crypto peerId).
  /// and saves the contact via saveContact. Used by ContactViaQrScreen Scan.
  Future<void> addContactFromQr(String qrData) async {
    final raw = qrData.trim();
    if (raw.isEmpty) throw ArgumentError('QR data is empty');

    String? peerId;
    String?
    multiaddr; // optional, for direct dial (QR may carry /ip4/.../p2p/...)

    // 1. Deep link: ghost://add?peer=...
    if (raw.startsWith('ghost://')) {
      final uri = Uri.tryParse(raw);
      peerId = uri?.queryParameters['peer']?.trim();
      // multiaddr may be in 'addr' or 'multiaddr' param
      multiaddr =
          uri?.queryParameters['addr'] ?? uri?.queryParameters['multiaddr'];
    }
    // 2. Pipe format: ghost_peer|peerId|transportPeerId|multiaddr (4 fields, new format)
    // Legacy: ghost_peer|peerId|multiaddr (3 fields, backward compat)
    else if (raw.startsWith('ghost_peer|')) {
      final parts = raw.split('|');
      if (parts.length >= 2) peerId = parts[1].trim();
      if (parts.length >= 3) {
        final third = parts[2].trim();
        if (third.startsWith('/')) {
          multiaddr = third;
        } else {}
      }
      if (parts.length >= 4) multiaddr = parts[3].trim();
    } else {
      // 3. JSON: {"peerId":"...","addr":"..."} or {"peer":"..."}
      try {
        final decoded = jsonDecode(raw);
        if (decoded is Map<String, dynamic>) {
          peerId = (decoded['peerId'] ?? decoded['peer'] ?? decoded['peer_id'])
              ?.toString()
              .trim();
          multiaddr =
              (decoded['addr'] ?? decoded['multiaddr'] ?? decoded['address'])
                  ?.toString()
                  .trim();
          // addr list
          if (multiaddr == null && decoded['addrs'] is List) {
            final list = decoded['addrs'] as List;
            if (list.isNotEmpty) multiaddr = list.first.toString();
          }
        }
      } catch (_) {
        // not JSON, treat as raw peerId
      }
      peerId ??= raw;
    }

    if (peerId == null || peerId.isEmpty) {
      throw ArgumentError('Peer ID not found in QR data');
    }
    // Basic validation: base64url 32 bytes
    try {
      final decoded = base64Url.decode(peerId);
      if (decoded.length != 32) {
        throw ArgumentError('Invalid peer ID length: expected 32 bytes');
      }
    } catch (e) {
      // also try standard base64 fallback
      try {
        final d2 = base64.decode(peerId);
        if (d2.length != 32) throw ArgumentError('Invalid peer ID length');
      } catch (_) {
        throw ArgumentError('Invalid peer ID format in QR: $e');
      }
    }

    final displayName = peerId.length > 16
        ? '${peerId.substring(0, 8)}...'
        : peerId;
    await saveContact(peerId, displayName, peerId);
  }

  /// Get network stats (local peer ID, connected peers, etc.) for QR sharing.
  Future<String> getNetworkStats() async {
    try {
      return await rust.getNetworkStats();
    } catch (e) {
      return '{}';
    }
  }

  /// Connect to a peer via known multiaddr (QR-discovered).
  Future<void> connectToPeer(String peerId, String multiaddr) async {
    final id = peerId.trim();
    final addr = multiaddr.trim();
    if (id.isEmpty || addr.isEmpty) {
      throw ArgumentError('Peer ID and multiaddr required for direct dial');
    }
    await rust.connectToPeer(peerId: id, multiaddr: addr);
  }

  Future<void> blockUser(String peerId) async {
    if (peerId.trim().isEmpty) throw ArgumentError('Peer ID cannot be empty');
    await rust.blockUser(peerId: peerId.trim(), reason: null);
    _state.blockedUsers[peerId] = true;
  }

  Future<void> unblockUser(String peerId) async {
    if (peerId.trim().isEmpty) throw ArgumentError('Peer ID cannot be empty');
    await rust.unblockUser(peerId: peerId.trim());
    _state.blockedUsers.remove(peerId);
  }

  Future<bool> isUserBlocked(String peerId) async {
    final normalizedPeerId = peerId.trim();
    if (normalizedPeerId.isEmpty) {
      throw ArgumentError('Peer ID cannot be empty');
    }
    final blocked = await rust.isUserBlocked(peerId: normalizedPeerId);
    _state.blockedUsers[normalizedPeerId] = blocked;
    return blocked;
  }

  Future<List<(String, String?, int)>> getBlockedUsers() async {
    final users = await rust.getBlockedUsers();
    return users.map((user) => (user.$1, user.$2, user.$3.toInt())).toList();
  }

  // Phase 1: Trusted Device Management
  Future<void> registerTrustedDevice(
    String deviceId,
    String deviceName,
    String fingerprint,
    String publicKey,
    bool isCurrent,
  ) async {
    try {
      await rust.registerTrustedDevice(
        deviceId: deviceId,
        deviceName: deviceName,
        fingerprint: fingerprint,
        publicKey: publicKey,
        isCurrent: isCurrent,
      );
    } catch (e) {
      throw Exception('Failed to register device: $e');
    }
  }

  Future<List<Map<String, dynamic>>> getTrustedDevices() async {
    try {
      final devices = await rust.getAllTrustedDevices();
      return devices
          .map(
            (d) => {
              'deviceId': d.$1,
              'deviceName': d.$2,
              'fingerprint': d.$3,
              'publicKey': d.$4,
              'isActive': d.$5,
              'lastSeenAt': d.$6,
              'addedAt': d.$6,
            },
          )
          .toList();
    } catch (e) {
      throw Exception('Failed to load trusted devices: $e');
    }
  }

  // Track 4: ghost_link multi-device helpers
  Future<String> generateGhostLink({String? deviceName}) async {
    try {
      return await rust.generateGhostLink(deviceName: deviceName);
    } catch (e) {
      throw Exception('Failed to generate ghost_link: $e');
    }
  }

  Future<bool> verifyGhostLink(String uri) async {
    return rust.verifyGhostLink(uri: uri);
  }

  Future<String> completeGhostPairing(String qrData) async {
    return await rust.completeGhostPairing(qrData: qrData);
  }

  Future<String> getDeviceMerkleRoot(String deviceId) async {
    return rust.getDeviceMerkleRoot(deviceId: deviceId);
  }

  Future<int?> getDeviceChainIndex(String deviceId) async {
    final state = await rust.getDeviceChainState(deviceId: deviceId);
    return state?.$2.toInt();
  }

  Future<void> revokeTrustedDevice(String deviceId) async {
    try {
      await rust.revokeTrustedDevice(deviceId: deviceId);
    } catch (e) {
      throw Exception('Failed to revoke device: $e');
    }
  }

  // Phase 1: Backup Management
  Future<void> createBackup(
    String backupId,
    String deviceId,
    String checksum,
    int encryptedSize,
  ) async {
    try {
      await rust.createBackupExport(
        backupId: backupId,
        deviceId: deviceId,
        checksum: checksum,
        encryptedSize: encryptedSize,
      );
    } catch (e) {
      throw Exception('Failed to create backup: $e');
    }
  }

  Future<List<Map<String, dynamic>>> getBackups() async {
    try {
      final backups = await rust.getBackups();
      return backups
          .map(
            (b) => {
              'backupId': b.$1,
              'timestamp': b.$2,
              'deviceId': b.$3,
              'checksum': b.$4,
            },
          )
          .toList();
    } catch (e) {
      throw Exception('Failed to load backups: $e');
    }
  }

  // Phase 1: Audit Log
  Future<List<Map<String, dynamic>>> getSecurityAuditLog({
    int limit = 100,
  }) async {
    try {
      final logs = await rust.getSecurityAuditLog(limit: limit);
      return logs
          .map(
            (l) => {
              'eventType': l.$1,
              'eventData': l.$2,
              'timestamp': l.$3,
              'severity': l.$4,
            },
          )
          .toList();
    } catch (e) {
      throw Exception('Failed to load audit log: $e');
    }
  }

  // Push Notification Methods
  Future<void> registerPushToken(String token) async {
    final String trimmedToken = token.trim();
    if (trimmedToken.isEmpty || _disposed) return;
    try {
      final myPeerId = await getMyPeerId();
      if (myPeerId.isNotEmpty) {
        await rust.registerPushToken(
          userId: myPeerId,
          token: trimmedToken,
          platform: detectPlatform(),
        );
      }
    } catch (e) {
      final _ = e;
    }
  }

  Future<void> sendPushNotification({
    required String targetToken,
    required String encryptedPayload,
    required String notificationType,
    Map<String, dynamic>? additionalData,
  }) async {
    try {
      await rust.sendPushNotification(
        targetToken: targetToken,
        encryptedPayload: encryptedPayload,
        notificationType: notificationType,
        additionalData: jsonEncode(additionalData ?? {}),
      );
    } catch (e) {
      throw Exception('Failed to send push notification: $e');
    }
  }

  // Helper methods for session management
  Future<String?> _getOrCreateSessionKey(String peerId) async {
    final sessionKeys = await rust.getSessionKeys(peerId: peerId);
    if (sessionKeys.isEmpty) return null;

    final first = sessionKeys.first;
    if (first is! Map) {
      throw const FormatException(
        'Rust returned an invalid session-key record',
      );
    }
    final sessionKeyId = first['sessionKeyId'];
    if (sessionKeyId is! String || sessionKeyId.trim().isEmpty) {
      throw const FormatException('Rust returned an invalid session-key ID');
    }
    return sessionKeyId;
  }

  Future<String?> _getSessionKeyBase64(String sessionKeyId, String peerId) =>
      rust.getSessionKeyBase64(sessionKeyId: sessionKeyId, peerId: peerId);

  // P1: Durable conversation pin/mute/archive/folder/unread (DB-backed + in-memory cache + hydration)
  final Map<String, bool> _pinned = {};
  final Map<String, bool> _muted = {};
  final Map<String, bool> _archived = {};
  final Map<String, String> _folders = {};
  final Map<String, int> _unreadCounts = {};
  bool _conversationsHydrated = false;

  bool isPinned(String conversationId) => _pinned[conversationId] ?? false;
  bool isMuted(String conversationId) => _muted[conversationId] ?? false;
  bool isArchived(String conversationId) => _archived[conversationId] ?? false;
  String folderFor(String conversationId) => _folders[conversationId] ?? 'all';
  int unreadCount(String conversationId) => _unreadCounts[conversationId] ?? 0;

  Future<void> hydrateConversationStates() async {
    if (_conversationsHydrated) return;
    final rows = await rust.getConversationsWithState();
    for (final r in rows) {
      final cid = r.$1;
      _pinned[cid] = r.$5;
      _muted[cid] = r.$6;
      _archived[cid] = r.$7;
      _folders[cid] = r.$8;
      _unreadCounts[cid] = r.$9.toInt();
    }
    _conversationsHydrated = true;
  }

  Future<void> togglePin(String conversationId) async {
    final next = !isPinned(conversationId);
    await rust.setPinned(conversationId: conversationId, pinned: next);
    _pinned[conversationId] = next;
  }

  Future<void> toggleMute(String conversationId) async {
    final next = !isMuted(conversationId);
    await rust.setMuted(conversationId: conversationId, muted: next);
    _muted[conversationId] = next;
  }

  Future<void> toggleArchive(String conversationId) async {
    final next = !isArchived(conversationId);
    await rust.setArchived(conversationId: conversationId, archived: next);
    _archived[conversationId] = next;
  }

  Future<void> setFolder(String conversationId, String folder) async {
    await rust.setFolder(conversationId: conversationId, folder: folder);
    _folders[conversationId] = folder;
  }

  Future<void> setUnreadCount(String conversationId, int count) async {
    await rust.setUnreadCount(
      conversationId: conversationId,
      count: frb.PlatformInt64Util.from(count),
    );
    _unreadCounts[conversationId] = count;
  }

  Future<void> incrementUnread(String conversationId) async {
    final next = unreadCount(conversationId) + 1;
    await rust.setUnreadCount(
      conversationId: conversationId,
      count: frb.PlatformInt64Util.from(next),
    );
    _unreadCounts[conversationId] = next;
  }

  Future<void> markConversationRead(String conversationId) async {
    await rust.setUnreadCount(
      conversationId: conversationId,
      count: frb.PlatformInt64Util.from(0),
    );
    _unreadCounts[conversationId] = 0;
    // Wire IDs are not in _unreadCounts, so use locally cached SimMessages:
    // match by normalized peer and unread text.
    final norm = conversationId.startsWith('conv_')
        ? conversationId.substring(5)
        : conversationId;
    final cached =
        _state.messages[norm] ?? _state.messages[conversationId] ?? [];
    // SimMessage.id is stableMessageId(wireId), so send a conversation-level
    // read marker; callers with wire IDs can send individual receipts.
    if (cached.any((m) => m.senderId != _state.myPeerId)) {
      await _sendReceipt(norm, 'conv:$norm:read', 'read');
      _state.lastSeen[norm] = DateTime.now();
    }
  }

  /// [wireMessageIds] must be Rust message_id strings (not int hashCodes).
  Future<void> markConversationReadWithReceipts(
    String peerId,
    List<String> wireMessageIds,
  ) async {
    await markConversationRead(peerId);
    await sendReadReceiptsForConversation(peerId, wireMessageIds);
  }

  Future<int> sweepExpired() async {
    return (await rust.sweepExpiredMessages()).toInt();
  }

  // Track 5: Searchable Encryption blind index (HKDF + encrypted FTS)
  // searchMessagesFts is now hybrid: blind-index tokens (HMAC-SHA256 via
  // per-device HKDF root) + FTS fallback. No API change required;
  // callers transparently benefit. For strict encrypted-only search (no
  // plaintext FTS), use searchMessagesEncrypted().
  Future<List<(String, String, String, int, String)>> searchMessagesFts(
    String query, {
    String? conversationId,
    int limit = 20,
  }) async {
    if (query.trim().isEmpty) return [];
    final results = await rust.searchMessages(
      query: query,
      conversationId: conversationId,
      limit: limit,
    );
    return results.map((r) => (r.$1, r.$2, r.$3, r.$4, r.$5)).toList();
  }

  /// Encrypted-only search via blind index tokens (no FTS plaintext).
  /// Uses the Rust blind-index implementation without FTS plaintext fallback.
  Future<List<(String, String, String, int, String)>> searchMessagesEncrypted(
    String query, {
    String? conversationId,
    int limit = 20,
  }) async {
    if (query.trim().isEmpty) return [];
    final results = await rust.searchMessagesEncrypted(
      query: query,
      conversationId: conversationId,
      limit: limit,
    );
    return results.map((r) => (r.$1, r.$2, r.$3, r.$4, r.$5)).toList();
  }

  Future<void> indexMessageForSearch(
    String messageId,
    String decryptedContent,
  ) => rust.updateMessageSearchContent(
    messageId: messageId,
    decryptedContent: decryptedContent,
  );

  // Low-level search helpers.
  Future<String> deriveSearchToken(String word, {String? conversationKeyB64}) =>
      rust.deriveSearchToken(
        word: word,
        conversationKeyB64: conversationKeyB64,
      );

  List<String> extractSearchTerms(String content) {
    // Mirrors Rust's extract_search_terms for UI pre-validation.
    final seen = <String>{};
    final out = <String>[];
    for (final raw in content.toLowerCase().split(RegExp(r'[^a-z0-9]+'))) {
      final t = raw.trim();
      if (t.length < 3) continue;
      if (seen.add(t)) out.add(t);
    }
    return out;
  }

  Future<int> indexMessageTokens(
    String messageId,
    String decryptedContent,
  ) async => (await rust.indexMessageTokens(
    messageId: messageId,
    decryptedContent: decryptedContent,
  )).toInt();

  Future<List<String>> getSearchTokens(String messageId) =>
      rust.getSearchTokensForMessage(messageId: messageId);

  // P0: Typing helpers (poll-based, 3s expiry) + P2P broadcast
  Future<void> sendTypingIndicator(String conversationId, bool isTyping) async {
    if (conversationId.isEmpty) return;
    if (isTyping) {
      await rust.startTyping(conversationId: conversationId);
    } else {
      await rust.stopTyping(conversationId: conversationId);
    }
    final peerId = conversationId.startsWith('conv_')
        ? conversationId.substring(5)
        : conversationId;
    if (peerId.isNotEmpty && peerId != _state.myPeerId) {
      final payload = jsonEncode({
        'type': 'typing',
        'conversationId': conversationId,
        'isTyping': isTyping,
        'senderId': _state.myPeerId,
      });
      await rust.sendPeerMessage(
        peerId: peerId,
        encryptedPayload: payload.codeUnits,
      );
    }
    unawaited(drainInboxNow());
  }

  Future<List<String>> getTypingUserIds(String conversationId) async {
    try {
      final rows = await rust.getTypingIndicators(
        conversationId: conversationId,
      );
      return rows
          .map((r) => r.$3)
          .where((id) => id != _state.myPeerId)
          .toList();
    } catch (_) {
      return [];
    }
  }

  // P1: Reply retrieval + durable edit/delete/forward/polls/scheduled/stories
  Future<Map<String, String>?> getReplyForMessage(String messageId) async {
    try {
      final r = await rust.getReply(messageId: messageId);
      if (r == null) return null;
      return {
        'replyId': r.$1,
        'messageId': r.$2,
        'repliedToMessageId': r.$3,
        'repliedToSender': r.$4,
        'repliedToContentPreview': r.$5,
      };
    } catch (_) {
      return null;
    }
  }

  Future<String> editMessage(String messageId, String newPlaintext) async {
    if (messageId.isEmpty || newPlaintext.trim().isEmpty) {
      throw ArgumentError('messageId and newPlaintext required');
    }
    try {
      return await rust.editMessage(
        messageId: messageId,
        newPlaintext: newPlaintext,
      );
    } catch (e) {
      throw Exception('Edit failed: $e');
    }
  }

  Future<void> deleteMessage(
    String messageId, {
    bool forEveryone = true,
  }) async {
    if (messageId.isEmpty) throw ArgumentError('messageId required');
    try {
      await rust.deleteMessage(messageId: messageId, forEveryone: forEveryone);
    } catch (e) {
      throw Exception('Delete failed: $e');
    }
  }

  Future<String> forwardMessage(
    String originalMessageId,
    String targetConversationId,
  ) async {
    if (originalMessageId.isEmpty || targetConversationId.isEmpty) {
      throw ArgumentError('forward args required');
    }
    try {
      return await rust.forwardMessage(
        originalMessageId: originalMessageId,
        targetConversationId: targetConversationId,
      );
    } catch (e) {
      throw Exception('Forward failed: $e');
    }
  }

  Future<bool> isMessageEdited(String messageId) async {
    return rust.isMessageEdited(messageId: messageId);
  }

  Future<bool> isMessageDeleted(String messageId) async {
    final ids = await rust.getDeletedMessageIds();
    return ids.contains(messageId);
  }

  Future<List<String>> getDeletedMessageIdsForRefresh() =>
      rust.getDeletedMessageIds();

  Future<String> createPoll(
    String conversationId, {
    String? groupId,
    required String question,
    required List<String> options,
    bool allowMultiple = false,
    bool isAnonymous = false,
  }) async {
    if (question.trim().isEmpty || options.length < 2) {
      throw ArgumentError('poll needs question + 2 options');
    }
    return await rust.createPoll(
      conversationId: conversationId,
      groupId: groupId,
      question: question,
      options: options,
      allowMultiple: allowMultiple,
      isAnonymous: isAnonymous,
    );
  }

  Future<String> votePoll(String pollId, int optionIndex) async {
    return await rust.votePollApi(
      pollId: pollId,
      optionIndex: frb.PlatformInt64Util.from(optionIndex),
    );
  }

  Future<List<(String, String, String, String, int, int, int)>>
  getPollsForConversation(String conversationId) async {
    try {
      final rows = await rust.getPolls(conversationId: conversationId);
      return rows
          .map((r) => (r.$1, r.$2, r.$3, r.$4, r.$5, r.$6, r.$7.toInt()))
          .toList();
    } catch (_) {
      return [];
    }
  }

  Future<List<(String, String, int)>> getPollVotes(String pollId) async {
    try {
      final rows = await rust.getPollResults(pollId: pollId);
      return rows.map((r) => (r.$1, r.$2, r.$3.toInt())).toList();
    } catch (_) {
      return [];
    }
  }

  Future<void> closePoll(String pollId) async {
    await rust.closePollApi(pollId: pollId);
  }

  Future<String> scheduleMessage(
    String conversationId,
    String plaintext,
    DateTime when,
  ) async {
    if (conversationId.isEmpty || plaintext.trim().isEmpty) {
      throw ArgumentError('conversationId/plaintext required');
    }
    return await rust.scheduleMessageApi(
      conversationId: conversationId,
      plaintext: plaintext,
      scheduledAt: frb.PlatformInt64Util.from(when.millisecondsSinceEpoch),
    );
  }

  Future<List<(String, String, String, List<int>)>> getDueScheduled() async {
    final rows = await rust.getDueScheduled();
    return rows.map((r) => (r.$1, r.$2, r.$3, r.$4.toList())).toList();
  }

  Future<void> saveMessage(String messageId) async {
    await rust.saveMessageApi(messageId: messageId);
  }

  Future<List<(String, String, String, String?, int, int)>>
  getMyStoriesList() async {
    try {
      return await rust_stories.getMyStories();
    } catch (_) {
      return [];
    }
  }

  Future<String> createStory({
    required String mediaType,
    required List<int> encryptedPayload,
    required List<int> nonce,
    String? caption,
  }) async {
    return rust_stories.createStoryApi(
      mediaType: mediaType,
      encryptedPayload: encryptedPayload,
      nonce: nonce,
      caption: caption,
    );
  }

  Future<void> setVerified(String peerId, bool verified) async {
    await rust.setVerified(peerId: peerId, verified: verified);
  }

  Future<bool> isVerified(String peerId) async {
    return rust.isVerified(peerId: peerId);
  }

  // ── Track 3: Channels / Broadcast ─────────────────────────────────────
  final Map<String, ChannelInfo> _channelsCache = {};

  Future<String> createChannel(
    String name, {
    String? description,
    bool isPublic = false,
    bool isBroadcast = false,
  }) async {
    final n = name.trim();
    if (n.isEmpty) throw ArgumentError('Channel name required');
    final id = await rust.createChannel(
      name: n,
      description: description,
      isPublic: isPublic,
      isBroadcast: isBroadcast,
    );
    _channelsCache[id] = ChannelInfo(
      id: id,
      name: n,
      description: description ?? '',
      isPublic: isPublic,
      isBroadcast: isBroadcast,
      inviteLink: 'ghost://channel?cid=$id',
    );
    return id;
  }

  Future<List<ChannelInfo>> _loadChannelsViaRust() async {
    try {
      final rows = await rust.getChannels();
      return rows
          .map(
            (r) => ChannelInfo(
              id: r.$1,
              name: r.$2,
              description: r.$3,
              ownerId: r.$4,
              isPublic: r.$5 != 0,
              isBroadcast: r.$6 != 0,
              inviteLink: r.$7,
              subscriberCount: r.$8,
              createdAt: r.$9,
            ),
          )
          .toList();
    } catch (_) {
      return _channelsCache.values.toList();
    }
  }

  Future<List<ChannelInfo>> getChannels() async {
    return _loadChannelsViaRust();
  }

  Future<List<ChannelInfo>> getPublicChannels({int limit = 50}) async {
    try {
      final rows = await rust.getPublicChannels(limit: limit);
      return rows
          .map(
            (r) => ChannelInfo(
              id: r.$1,
              name: r.$2,
              description: r.$3,
              ownerId: r.$4,
              isPublic: true,
              subscriberCount: r.$5,
              inviteLink: r.$6,
              createdAt: r.$7,
            ),
          )
          .toList();
    } catch (_) {
      return _channelsCache.values.where((c) => c.isPublic).toList();
    }
  }

  Future<List<(String, String, String)>> getChannelMembers(
    String channelId,
  ) async {
    try {
      return await rust.getChannelMembers(channelId: channelId);
    } catch (_) {
      return [];
    }
  }

  Future<void> subscribeChannel(String channelId) async {
    await rust.subscribeChannel(channelId: channelId);
  }

  Future<void> unsubscribeChannel(String channelId) async {
    await rust.unsubscribeChannel(channelId: channelId);
    _channelsCache.remove(channelId);
  }

  Future<String> sendChannelMessage(String channelId, String text) async {
    if (text.trim().isEmpty) throw ArgumentError('text empty');
    return rust.sendChannelMessage(channelId: channelId, text: text);
  }

  Future<void> addChannelAdmin(String channelId, String userId) async {
    try {
      await rust.addChannelAdmin(channelId: channelId, userId: userId);
    } catch (e) {
      rethrow;
    }
  }

  Future<void> removeChannelAdmin(String channelId, String userId) async {
    try {
      await rust.removeChannelAdmin(channelId: channelId, userId: userId);
    } catch (e) {
      rethrow;
    }
  }

  Future<void> deleteChannel(String channelId) async {
    await rust.deleteChannel(channelId: channelId);
    _channelsCache.remove(channelId);
  }

  Future<String> createBroadcastList(String name, List<String> recipients) =>
      rust.createBroadcastList(name: name, recipientIds: recipients);

  Future<String> sendBroadcastMessage(String broadcastId, String text) =>
      rust.sendBroadcastMessage(broadcastId: broadcastId, text: text);

  // Call Signaling Methods — unified transport via ghost-call-* gossipsub.
  // Previously this used sendPrivateMessage (encrypted inbox) which is not
  // observed by the Rust call receiver. Now we go through the canonical
  // sendCallSignaling → ghost-call-{toPeerId} topic and canonicalize type to
  // camelCase ("iceCandidate") so Dart and Rust agree.
  Future<void> sendCallSignaling(CallSignalingMessage msg) async {
    try {
      // Ensure we are subscribed (covers race where initBackend raced with first call)
      if (_state.myPeerId.isEmpty) {
        _state.myPeerId = await getMyPeerId();
      }
      // Map our Dart enum to Rust FFI enum (identical variant names, different type).
      rust.CallSignalType rustType;
      switch (msg.type) {
        case CallSignalType.offer:
          rustType = rust.CallSignalType.offer;
          break;
        case CallSignalType.answer:
          rustType = rust.CallSignalType.answer;
          break;
        case CallSignalType.iceCandidate:
          rustType = rust.CallSignalType.iceCandidate;
          break;
        case CallSignalType.hangup:
          rustType = rust.CallSignalType.hangup;
          break;
        case CallSignalType.reject:
          rustType = rust.CallSignalType.reject;
          break;
        case CallSignalType.screenShareStart:
          rustType = rust.CallSignalType.screenShareStart;
          break;
        case CallSignalType.screenShareStop:
          rustType = rust.CallSignalType.screenShareStop;
          break;
      }
      await rust.sendCallSignaling(
        signalType: rustType,
        callId: msg.callId,
        fromPeerId: msg.fromPeerId,
        toPeerId: msg.toPeerId,
        payload: msg.payload,
        sdpMid: msg.sdpMid,
        sdpMlineIndex: msg.sdpMLineIndex,
      );
      unawaited(drainInboxNow());
    } catch (e) {
      throw Exception('Failed to send call signaling: $e');
    }
  }

  Future<message_model.ChatMessage?> getMessage(String messageId) async {
    if (messageId.trim().isEmpty) {
      throw ArgumentError('Message ID cannot be empty');
    }
    final numericId = int.tryParse(messageId);
    final stableId = stableMessageId(messageId);
    for (final messages in _state.messages.values) {
      for (final message in messages) {
        if (message.id == stableId || message.id == numericId) {
          return message_model.ChatMessage.fromSimMessage(
            message,
            _state.myPeerId,
          );
        }
      }
    }
    return null;
  }

  // ════════════════════════════════════════════════════════════════════════
  // Privacy & Security Features (Username, Read Receipts, Typing, Chat Lock, Sealed Sender, Registration Lock, Incognito Keyboard)
  // ════════════════════════════════════════════════════════════════════════

  // --- Username/Handle ---
  Future<void> setUsername(String username) async {
    await rust.setUsername(username: username);
  }

  Future<String?> getUsername() async {
    return await rust.getUsername();
  }

  Future<void> removeUsername() async {
    await rust.removeUsername();
  }

  Future<(String, String)?> resolveUsername(String username) async {
    try {
      final result = await rust.resolveUsername(username: username);
      if (result == null) return null;
      return (result.$1, result.$2);
    } catch (_) {
      return null;
    }
  }

  Future<bool> isUsernameAvailable(String username) async {
    return await rust.isUsernameAvailable(username: username);
  }

  // --- Read Receipts (per-conversation + global) ---
  Future<void> setConversationReadReceipts(
    String conversationId,
    bool enabled,
  ) async {
    await rust.setConversationReadReceipts(
      conversationId: conversationId,
      enabled: enabled,
    );
  }

  Future<void> setGlobalReadReceipts(bool enabled) async {
    await rust.setGlobalReadReceipts(enabled: enabled);
  }

  Future<bool> getGlobalReadReceipts() async {
    return await rust.getGlobalReadReceipts();
  }

  Future<bool> getConversationReadReceipts(String conversationId) async {
    return rust.getConversationReadReceipts(conversationId: conversationId);
  }

  // --- Typing Indicators (per-conversation + global) ---
  Future<void> setConversationTypingIndicators(
    String conversationId,
    bool enabled,
  ) async {
    await rust.setConversationTypingIndicators(
      conversationId: conversationId,
      enabled: enabled,
    );
  }

  Future<void> setGlobalTypingIndicators(bool enabled) async {
    await rust.setGlobalTypingIndicators(enabled: enabled);
  }

  Future<bool> getGlobalTypingIndicators() async {
    return await rust.getGlobalTypingIndicators();
  }

  Future<bool> getConversationTypingIndicators(String conversationId) async {
    return rust.getConversationTypingIndicators(conversationId: conversationId);
  }

  // --- Per-Chat Biometric Lock ---
  Future<void> setConversationChatLock(
    String conversationId,
    bool enabled,
    bool biometric,
  ) async {
    await rust.setConversationChatLock(
      conversationId: conversationId,
      enabled: enabled,
      biometric: biometric,
    );
  }

  Future<(bool, bool)> getConversationChatLock(String conversationId) async {
    return rust.getConversationChatLock(conversationId: conversationId);
  }

  // --- Disappearing Messages Timer ---
  Future<void> setConversationDisappearingTimer(
    String conversationId,
    int timerMs,
  ) async {
    await rust.setConversationDisappearingTimer(
      conversationId: conversationId,
      timerMs: timerMs,
    );
  }

  // --- Sealed Sender (per-conversation + global) ---
  Future<void> setConversationSealedSender(
    String conversationId,
    bool enabled,
  ) async {
    await rust.setConversationSealedSender(
      conversationId: conversationId,
      enabled: enabled,
    );
  }

  Future<void> setGlobalSealedSender(
    bool enabled,
    bool allowNonContacts,
  ) async {
    await rust.setGlobalSealedSender(
      enabled: enabled,
      allowNonContacts: allowNonContacts,
    );
  }

  Future<(bool, bool, int)?> getSealedSenderConfig() async {
    return await rust.getSealedSenderConfig();
  }

  // --- Registration Lock (PIN for re-registration) ---
  Future<void> setRegistrationLock(String pin) async {
    await rust.setRegistrationLock(pin: pin);
  }

  Future<bool> verifyRegistrationLock(String pin) async {
    return rust.verifyRegistrationLock(pin: pin);
  }

  Future<void> removeRegistrationLock() async {
    await rust.removeRegistrationLock();
  }

  Future<bool> getRegistrationLockStatus() async {
    return await rust.getRegistrationLockStatus();
  }

  // --- Incognito Keyboard ---
  Future<void> setIncognitoKeyboard({
    required bool enabled,
    required bool disableLearning,
    required bool disableSuggestions,
    required bool disableAutocorrect,
  }) async {
    await rust.setIncognitoKeyboard(
      enabled: enabled,
      disableLearning: disableLearning,
      disableSuggestions: disableSuggestions,
      disableAutocorrect: disableAutocorrect,
    );
  }

  Future<(bool, bool, bool, bool, int)?> getIncognitoKeyboardConfig() async {
    return await rust.getIncognitoKeyboardConfig();
  }

  // --- Username Discovery (claim/verify for async QR-free onboarding) ---
  Future<String> createUsernameClaim(
    String username,
    List<int> signature,
    int expiresAt,
  ) async {
    return await rust.createUsernameClaim(
      username: username,
      signature: signature,
      expiresAt: expiresAt,
    );
  }

  Future<String?> verifyUsernameClaim(
    String username,
    List<int> signature,
  ) async {
    return rust.verifyUsernameClaim(username: username, signature: signature);
  }

  Future<void> consumeUsernameClaim(String username) async {
    await rust.consumeUsernameClaim(username: username);
  }
}
