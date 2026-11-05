import 'dart:typed_data';

typedef LegacyMailboxTransaction = Future<void> Function(
  Future<void> Function(LegacyMailboxMigrationWriter writer) migrate,
);

abstract interface class LegacyMailboxMigrationWriter {
  Future<bool> wasMigrated(String sourcePath, int sourceRowId);

  Future<int?> findMatchingRow(
    int sourceRowId,
    Uint8List payload,
    int receivedAt,
  );

  Future<int> insertRow(Uint8List payload, int receivedAt);

  Future<void> recordMigration(
    String sourcePath,
    int sourceRowId,
    int targetRowId,
  );
}

Future<void> migrateLegacyMailboxRows({
  required String sourcePath,
  required List<Map<String, Object?>> rows,
  required LegacyMailboxTransaction transaction,
}) async {
  await transaction((writer) async {
    for (final row in rows) {
      final sourceRowId = row['id'];
      final payload = row['payload'];
      final receivedAt = row['received_at'];
      if (sourceRowId is! int ||
          payload is! Uint8List ||
          receivedAt is! int) {
        throw StateError('Legacy mailbox row has an invalid schema');
      }

      if (await writer.wasMigrated(sourcePath, sourceRowId)) continue;

      final matchingRow = await writer.findMatchingRow(
        sourceRowId,
        payload,
        receivedAt,
      );
      final targetRowId =
          matchingRow ?? await writer.insertRow(payload, receivedAt);
      await writer.recordMigration(sourcePath, sourceRowId, targetRowId);
    }
  });
}
