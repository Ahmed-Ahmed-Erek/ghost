// MailboxPollingService – Zero-Knowledge Blind Mailbox background retrieval
// Integrated with Riverpod, periodic Timer + background Isolate, SQLite push.

import 'dart:async';
import 'dart:convert';
import 'dart:isolate';
import 'dart:math';
import 'dart:typed_data';

import 'package:encrypt/encrypt.dart' as enc;
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:sqflite/sqflite.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:ghost_sovereign/services/notification_service.dart';

import 'rust/api.dart' as rust;

/// Key is 256-bit stored in Keystore-backed SecureStorage. Plaintext never hits SQLite.
class _MailboxCrypto {
  static const _storage = FlutterSecureStorage();
  static const _keyName = 'ghost.mailbox.key.v1';
  static enc.Encrypter? _encrypter;
  static enc.Key? _key;

  static Future<enc.Encrypter> _getEncrypter() async {
    if (_encrypter != null) return _encrypter!;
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

/// Stream payload for UI – decrypted inner message after mailbox retrieval.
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

  /// Single poll cycle: batched PIR retrieval + SQLite push + reactive dispatch.
  Future<void> _pollOnce() async {
    final payloads = await rust.pollBlindMailboxes();
    for (final payload in payloads) {
      await _pushToLocalDb(payload);
      if (!_controller.isClosed) {
        _controller.add(
          MailboxMessage(
            envelopeId: 'mailbox-${DateTime.now().millisecondsSinceEpoch}',
            plaintext: payload,
            receivedAt: DateTime.now(),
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
  }

  /// Push encrypted payload into the dedicated mailbox SQLite store.
  /// The primary Rust database is SQLCipher-encrypted and must not be opened
  /// through the platform's unencrypted SQLite driver.
  Future<void> _pushToLocalDb(Uint8List payload) async {
    Database? db;
    try {
      final dir = await getApplicationDocumentsDirectory();
      final dbPath = p.join(dir.path, 'ghost_mailbox.db');
      db = await openDatabase(dbPath, readOnly: false);
      await db.execute('''
        CREATE TABLE IF NOT EXISTS mailbox_inbox (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          payload BLOB NOT NULL,
          received_at INTEGER NOT NULL
        )
      ''');
      final toStore = await _MailboxCrypto.encrypt(payload);
      await db.insert('mailbox_inbox', {
        'payload': toStore,
        'received_at': DateTime.now().millisecondsSinceEpoch,
      });
    } finally {
      try {
        await db?.close();
      } catch (e) {
        final _ = e;
      }
    }
  }

  /// Read + decrypt all mailbox rows (for UI/debug). Returns plaintext payloads.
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
        final plain = await _MailboxCrypto.decrypt(blob);
        out.add(
          MailboxMessage(
            envelopeId: 'db-$id',
            plaintext: plain,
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
    try {
      final receivePort = ReceivePort();
      final isolate = await Isolate.spawn(
        _isolateLoop,
        _IsolateArgs(
          sendPort: receivePort.sendPort,
          periodMs: period.inMilliseconds,
        ),
      );
      receivePort.listen((dynamic msg) {
        if (msg is Uint8List) {
          if (msg.isNotEmpty && !_controller.isClosed) {
            _controller.add(
              MailboxMessage(
                envelopeId: 'bg-${DateTime.now().millisecondsSinceEpoch}',
                plaintext: msg,
                receivedAt: DateTime.now(),
              ),
            );
          }
        } else if (msg is String) {
          _controller.addError(StateError(msg));
        }
      });
      return isolate;
    } catch (e) {
      return null;
    }
  }

  static Future<void> _isolateLoop(_IsolateArgs args) async {
    final timer = Timer.periodic(Duration(milliseconds: args.periodMs), (
      _,
    ) async {
      try {
        final payloads = await rust.pollBlindMailboxes();
        for (final payload in payloads) {
          args.sendPort.send(payload);
        }
      } catch (_) {
        args.sendPort.send('Mailbox background poll failed');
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
