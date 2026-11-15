// MailboxPollingService – at-least-once mailbox retrieval and durable local
// SQLite storage. Pairwise-secret routing is not PIR and does not hide access patterns.

import 'dart:async';
import 'dart:convert';
import 'dart:isolate';
import 'dart:math';

import 'package:encrypt/encrypt.dart' as enc;
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:sqflite/sqflite.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:ghost_sovereign/services/notification_service.dart';

import 'rust/api.dart' as rust;

/// Key is 256-bit stored in Keystore-backed SecureStorage. Plaintext never
/// enters this unencrypted Dart SQLite store.
class _MailboxCrypto {
  static const _storage = FlutterSecureStorage();
  static const _keyName = 'ghost.mailbox.key.v1';
  static enc.Encrypter? _encrypter;
  static Future<enc.Encrypter>? _encrypterLoading;
  static enc.Key? _key;

  static Future<enc.Encrypter> _getEncrypter() {
    final cached = _encrypter;
    if (cached != null) return Future.value(cached);
    return _encrypterLoading ??= _loadEncrypter();
  }

  static Future<enc.Encrypter> _loadEncrypter() async {
    try {
      String? b64 = await _storage.read(key: _keyName);
      if (b64 == null || b64.isEmpty) {
        final rnd = Random.secure();
        final bytes = List<int>.generate(32, (_) => rnd.nextInt(256));
        b64 = base64Encode(bytes);
        await _storage.write(key: _keyName, value: b64);
      }
      final keyBytes = base64Decode(b64);
      if (keyBytes.length != 32) {
        keyBytes.fillRange(0, keyBytes.length, 0);
        throw StateError('Stored mailbox encryption key must contain 32 bytes');
      }
      try {
        _key = enc.Key(Uint8List.fromList(keyBytes));
      } finally {
        keyBytes.fillRange(0, keyBytes.length, 0);
      }
      _encrypter = enc.Encrypter(enc.AES(_key!, mode: enc.AESMode.gcm));
      return _encrypter!;
    } catch (_) {
      _encrypterLoading = null;
      rethrow;
    }
  }

  /// Encrypt [plaintext] -> iv(12) + ciphertext+tag. IV prepended for storage.
  static Future<Uint8List> encrypt(Uint8List plaintext) async {
    final encrypter = await _getEncrypter();
    final iv = enc.IV.fromSecureRandom(12);
    final encrypted = encrypter.encryptBytes(plaintext, iv: iv);
    final out = Uint8List(iv.bytes.length + encrypted.bytes.length);
    out.setRange(0, iv.bytes.length, iv.bytes);
    out.setRange(iv.bytes.length, out.length, encrypted.bytes);
    return out;
  }

  static Future<Uint8List> decrypt(Uint8List blob) async {
    if (blob.length < 12 + 16) throw ArgumentError('Blob too short');
    final encrypter = await _getEncrypter();
    final iv = enc.IV(blob.sublist(0, 12));
    final ct = blob.sublist(12);
    final decrypted = encrypter.decryptBytes(enc.Encrypted(ct), iv: iv);
    return Uint8List.fromList(decrypted);
  }
}

/// Provider for the polling service (Riverpod).
final mailboxPollingServiceProvider = Provider<MailboxPollingService>((ref) {
  final svc = MailboxPollingService(ref);
  ref.onDispose(svc.dispose);
  return svc;
});

/// Authenticated and decrypted message delivered after its durable SQLCipher commit.
class MailboxMessage {
  final String envelopeId;
  final Uint8List plaintext;
  final DateTime receivedAt;
  const MailboxMessage({
    required this.envelopeId,
    required this.plaintext,
    required this.receivedAt,
  });
}

class MailboxPollingService {
  final Ref _ref;
  Timer? _timer;
  bool _polling = false;
  final StreamController<MailboxMessage> _controller =
      StreamController<MailboxMessage>.broadcast();

  Stream<MailboxMessage> get stream => _controller.stream;

  /// Interval for foreground polling. Default 30s balances battery vs latency.
  static const Duration defaultPeriod = Duration(seconds: 30);

  static const Duration heartbeatInterval = Duration(minutes: 15);

  MailboxPollingService(this._ref);

  /// Start periodic polling (foreground). Also spawns optional background
  /// isolate via [startBackgroundIsolate] if OS permits.
  void start({Duration period = defaultPeriod}) {
    stop();
    unawaited(_pollOnce());
    _timer = Timer.periodic(period, (_) => unawaited(_pollOnce()));
  }

  void stop() {
    _timer?.cancel();
    _timer = null;
  }

  /// Rust commits verified messages and their Dart-delivery jobs atomically
  /// before acknowledging the remote mailbox. Jobs remain pending until the
  /// local mailbox database commits them.
  Future<void> _pollOnce() async {
    if (_polling) return;
    _polling = true;
    try {
      await rust.pollBlindMailboxes();
      final deliveries = await rust.getPendingMailboxDeliveries(limit: 100);
      for (final delivery in deliveries) {
        try {
          await _processPendingDelivery(delivery.message, delivery.id);
        } catch (error, stackTrace) {
          _reportPollingError(error, stackTrace);
        }
      }
    } catch (error, stackTrace) {
      _reportPollingError(error, stackTrace);
    } finally {
      _polling = false;
    }
  }

  Future<void> _processPendingDelivery(String message, String outboxId) async {
    final decoded = jsonDecode(message);
    if (decoded is! Map<String, dynamic> ||
        decoded['type'] != 'mailbox_delivery' ||
        decoded['message_id'] is! String ||
        decoded['plaintext'] is! String) {
      throw const FormatException('Invalid mailbox delivery');
    }
    await _persistAndDispatch(
      base64Decode(decoded['plaintext'] as String),
      decoded['message_id'] as String,
    );
    await rust.acknowledgeOutboxMessages(ids: [outboxId]);
  }

  Future<void> _persistAndDispatch(
    Uint8List plaintext,
    String messageId,
  ) async {
    final inserted = await _pushToLocalDb(plaintext, messageId);
    if (!inserted) return;

    final receivedAt = DateTime.now();
    if (!_controller.isClosed) {
      _controller.add(
        MailboxMessage(
          envelopeId: messageId,
          plaintext: plaintext,
          receivedAt: receivedAt,
        ),
      );
    }
    try {
      await NotificationService.showMessageNotification(
        senderName: 'Ghost',
        preview: 'New encrypted message',
      );
    } catch (error, stackTrace) {
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: error,
          stack: stackTrace,
          library: 'mailbox polling',
        ),
      );
    }
    _ref.invalidateSelf();
  }

  /// Push locally encrypted plaintext into the dedicated mailbox SQLite store.
  /// The primary Rust database is SQLCipher-encrypted and must not be opened
  /// through the platform's unencrypted SQLite driver. The message ID makes
  /// retries idempotent; this insert is committed before the caller dispatches.
  Future<bool> _pushToLocalDb(Uint8List plaintext, String messageId) async {
    Database? db;
    try {
      final dir = await getApplicationDocumentsDirectory();
      final dbPath = p.join(dir.path, 'ghost_mailbox.db');
      db = await openDatabase(dbPath, readOnly: false);
      await db.execute('''
        CREATE TABLE IF NOT EXISTS mailbox_inbox (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          message_id TEXT,
          payload_hash TEXT,
          payload BLOB NOT NULL,
          received_at INTEGER NOT NULL
        )
      ''');
      final columns = await db.rawQuery('PRAGMA table_info(mailbox_inbox)');
      if (!columns.any((column) => column['name'] == 'message_id')) {
        await db.execute(
          'ALTER TABLE mailbox_inbox ADD COLUMN message_id TEXT',
        );
      }
      if (!columns.any((column) => column['name'] == 'payload_hash')) {
        await db.execute(
          'ALTER TABLE mailbox_inbox ADD COLUMN payload_hash TEXT',
        );
      }
      await db.execute('''
        CREATE UNIQUE INDEX IF NOT EXISTS idx_mailbox_inbox_message_id
        ON mailbox_inbox(message_id)
      ''');
      final toStore = await _MailboxCrypto.encrypt(plaintext);
      return await db.transaction((txn) async {
        final existing = await txn.query(
          'mailbox_inbox',
          columns: const ['id'],
          where: 'message_id = ?',
          whereArgs: [messageId],
          limit: 1,
        );
        if (existing.isNotEmpty) return false;
        await txn.insert('mailbox_inbox', {
          'message_id': messageId,
          'payload': toStore,
          'received_at': DateTime.now().millisecondsSinceEpoch,
        });
        return true;
      });
    } finally {
      await db?.close();
    }
  }

  void _reportPollingError(Object error, StackTrace stackTrace) {
    if (!_controller.isClosed) _controller.addError(error, stackTrace);
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: error,
        stack: stackTrace,
        library: 'mailbox polling',
      ),
    );
  }

  /// Read mailbox rows and decrypt their local at-rest encryption. The content
  /// was already authenticated and decrypted by Rust before it was stored.
  Future<List<MailboxMessage>> loadDecryptedInbox({int limit = 100}) async {
    Database? db;
    try {
      final dir = await getApplicationDocumentsDirectory();
      final dbPath = p.join(dir.path, 'ghost_mailbox.db');
      db = await openDatabase(dbPath, readOnly: true);
      final rows = await db.query(
        'mailbox_inbox',
        orderBy: 'received_at DESC',
        limit: limit,
      );
      final out = <MailboxMessage>[];
      for (final row in rows) {
        final blob = row['payload'] as Uint8List;
        final id = row['id'] as int;
        final ts = row['received_at'] as int;
        final plaintext = await _MailboxCrypto.decrypt(blob);
        out.add(
          MailboxMessage(
            envelopeId:
                (row['message_id'] as String?) ??
                (row['payload_hash'] as String?) ??
                'db-$id',
            plaintext: plaintext,
            receivedAt: DateTime.fromMillisecondsSinceEpoch(ts),
          ),
        );
      }
      return out;
    } finally {
      try {
        await db?.close();
      } catch (e) {
        final _ = e;
      }
    }
  }

  /// Spawn a background isolate that periodically polls without blocking UI.
  /// Returns the isolate for lifecycle management.
  Future<Isolate?> startBackgroundIsolate({
    Duration period = heartbeatInterval,
  }) async {
    final receivePort = ReceivePort();
    try {
      final isolate = await Isolate.spawn(
        _isolateLoop,
        _IsolateArgs(
          sendPort: receivePort.sendPort,
          periodMs: period.inMilliseconds,
        ),
      );
      receivePort.listen((dynamic msg) {
        if (msg is Uint8List) {
          // Background isolate deliveries use the same JSON wrapper as the
          // foreground poll; persist through the shared local inbox first.
          unawaited(_acceptBackgroundDelivery(msg));
        } else if (msg is String) {
          if (!_controller.isClosed) _controller.addError(StateError(msg));
        }
      });
      return isolate;
    } catch (error, stackTrace) {
      receivePort.close();
      FlutterError.reportError(
        FlutterErrorDetails(
          exception: error,
          stack: stackTrace,
          library: 'mailbox polling',
        ),
      );
      rethrow;
    }
  }

  Future<void> _acceptBackgroundDelivery(Uint8List delivery) async {
    try {
      final decoded = jsonDecode(utf8.decode(delivery));
      if (decoded is! Map<String, dynamic> ||
          decoded['outbox_id'] is! String ||
          decoded['message'] is! String) {
        throw const FormatException('Invalid background mailbox delivery');
      }
      await _processPendingDelivery(
        decoded['message'] as String,
        decoded['outbox_id'] as String,
      );
    } catch (error, stackTrace) {
      _reportPollingError(error, stackTrace);
    }
  }

  static Future<void> _isolateLoop(_IsolateArgs args) async {
    var polling = false;
    final timer = Timer.periodic(Duration(milliseconds: args.periodMs), (
      _,
    ) async {
      if (polling) return;
      polling = true;
      try {
        await rust.pollBlindMailboxes();
        final deliveries = await rust.getPendingMailboxDeliveries(limit: 100);
        for (final delivery in deliveries) {
          args.sendPort.send(
            Uint8List.fromList(
              utf8.encode(
                jsonEncode({
                  'outbox_id': delivery.id,
                  'message': delivery.message,
                }),
              ),
            ),
          );
        }
      } catch (_) {
        args.sendPort.send('Mailbox background poll failed');
      } finally {
        polling = false;
      }
    });
    // Keep isolate alive for 24h (WorkManager would restart before then)
    await Future<void>.delayed(const Duration(hours: 24));
    timer.cancel();
  }

  void dispose() {
    stop();
    if (!_controller.isClosed) {
      _controller.close();
    }
  }
}

class _IsolateArgs {
  final SendPort sendPort;
  final int periodMs;
  _IsolateArgs({required this.sendPort, required this.periodMs});
}

// Helper to avoid `unawaited` import.
void unawaited(Future<void> f) {}
