import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/src/legacy_mailbox_migration.dart';
import 'package:ghost_sovereign/services/rust_service.dart';

class _MailboxRow {
  final Uint8List payload;
  final int receivedAt;

  const _MailboxRow(this.payload, this.receivedAt);
}

class _MemoryMigrationWriter implements LegacyMailboxMigrationWriter {
  final Map<int, _MailboxRow> rows = {};
  final Map<(String, int), int> migrations = {};
  int nextId = 1;
  bool failOnRecord = false;

  @override
  Future<bool> wasMigrated(String sourcePath, int sourceRowId) async =>
      migrations.containsKey((sourcePath, sourceRowId));

  @override
  Future<int?> findMatchingRow(
    int sourceRowId,
    Uint8List payload,
    int receivedAt,
  ) async {
    final row = rows[sourceRowId];
    if (row == null ||
        row.receivedAt != receivedAt ||
        row.payload.length != payload.length) {
      return null;
    }
    for (var index = 0; index < payload.length; index++) {
      if (row.payload[index] != payload[index]) return null;
    }
    return sourceRowId;
  }

  @override
  Future<int> insertRow(Uint8List payload, int receivedAt) async {
    final id = nextId++;
    rows[id] = _MailboxRow(Uint8List.fromList(payload), receivedAt);
    return id;
  }

  @override
  Future<void> recordMigration(
    String sourcePath,
    int sourceRowId,
    int targetRowId,
  ) async {
    if (failOnRecord) throw StateError('migration fixture failure');
    migrations[(sourcePath, sourceRowId)] = targetRowId;
  }
}

Future<void> _migrateRows(
  _MemoryMigrationWriter writer,
  List<Map<String, Object?>> rows,
) {
  return migrateLegacyMailboxRows(
    sourcePath: '/legacy/ghost_sovereign.db',
    rows: rows,
    transaction: (migrate) async {
      final oldRows = Map<int, _MailboxRow>.from(writer.rows);
      final oldMigrations = Map<(String, int), int>.from(writer.migrations);
      final oldNextId = writer.nextId;
      try {
        await migrate(writer);
      } catch (_) {
        writer.rows
          ..clear()
          ..addAll(oldRows);
        writer.migrations
          ..clear()
          ..addAll(oldMigrations);
        writer.nextId = oldNextId;
        rethrow;
      }
    },
  );
}

void main() {
  test('legacy mailbox migration is enabled on Android', () {
    expect(
      shouldMigrateLegacyMailboxInbox(
        isAndroid: true,
        isIOS: false,
        isMacOS: false,
      ),
      isTrue,
    );
  });

  test('legacy mailbox migration remains enabled on iOS and macOS', () {
    expect(
      shouldMigrateLegacyMailboxInbox(
        isAndroid: false,
        isIOS: true,
        isMacOS: false,
      ),
      isTrue,
    );
    expect(
      shouldMigrateLegacyMailboxInbox(
        isAndroid: false,
        isIOS: false,
        isMacOS: true,
      ),
      isTrue,
    );
  });

  test('legacy mailbox migration is disabled on unsupported desktop targets', () {
    expect(
      shouldMigrateLegacyMailboxInbox(
        isAndroid: false,
        isIOS: false,
        isMacOS: false,
      ),
      isFalse,
    );
  });

  group('legacy mailbox data migration', () {
    test('preserves colliding legacy IDs and does not duplicate on retry', () async {
      final writer = _MemoryMigrationWriter()
        ..rows[1] = _MailboxRow(Uint8List.fromList([9, 9]), 10)
        ..nextId = 2;
      final sourceRows = [
        {'id': 1, 'payload': Uint8List.fromList([1, 2]), 'received_at': 20},
      ];

      await _migrateRows(writer, sourceRows);
      await _migrateRows(writer, sourceRows);

      expect(writer.rows, hasLength(2));
      expect(writer.rows[1]!.payload, [9, 9]);
      expect(writer.rows[2]!.payload, [1, 2]);
      expect(writer.migrations[('/legacy/ghost_sovereign.db', 1)], 2);
      expect(sourceRows.single['payload'], [1, 2]);
    });

    test('recognizes an identical row copied by the earlier migration', () async {
      final payload = Uint8List.fromList([3, 4, 5]);
      final writer = _MemoryMigrationWriter()
        ..rows[7] = _MailboxRow(payload, 30)
        ..nextId = 8;

      await _migrateRows(writer, [
        {'id': 7, 'payload': Uint8List.fromList(payload), 'received_at': 30},
      ]);
      await _migrateRows(writer, [
        {'id': 7, 'payload': Uint8List.fromList(payload), 'received_at': 30},
      ]);

      expect(writer.rows, hasLength(1));
      expect(writer.migrations[('/legacy/ghost_sovereign.db', 7)], 7);
    });

    test('rolls back destination changes and propagates transaction errors', () async {
      final writer = _MemoryMigrationWriter()
        ..failOnRecord = true;
      final sourceRows = [
        {'id': 2, 'payload': Uint8List.fromList([6]), 'received_at': 40},
      ];

      await expectLater(_migrateRows(writer, sourceRows), throwsStateError);

      expect(writer.rows, isEmpty);
      expect(writer.migrations, isEmpty);
      expect(sourceRows.single['payload'], [6]);
    });

    test('rejects malformed legacy rows before changing destination', () async {
      final writer = _MemoryMigrationWriter();

      await expectLater(
        _migrateRows(writer, [
          {'id': 3, 'payload': 'not-a-blob', 'received_at': 50},
        ]),
        throwsStateError,
      );

      expect(writer.rows, isEmpty);
      expect(writer.migrations, isEmpty);
    });
  });
}
