import 'package:ghost_sovereign/src/rust/api.dart' as rust;

class BackupService {
  /// Persist backup metadata via durable Rust DB (GHSTBK02 header handled in Rust db layer).
  /// File-level export/import is exposed via the generated Rust FFI bindings.
  static Future<void> recordBackupMetadata({
    required String backupId,
    required String deviceId,
    required String checksum,
    required int encryptedSize,
  }) async {
    await rust.createBackupExport(
      backupId: backupId,
      deviceId: deviceId,
      checksum: checksum,
      encryptedSize: encryptedSize,
    );
  }

  static Future<List<(String, int, String, String)>> getBackups() {
    // FRB maps PlatformInt64 -> int on Dart side
    return rust.getBackups();
  }

  static Future<void> createBackup(String backupId, String deviceId, String checksum, int encryptedSize) async {
    if (backupId.trim().isEmpty) throw ArgumentError('Backup ID cannot be empty');
    await rust.createBackupExport(backupId: backupId, deviceId: deviceId, checksum: checksum, encryptedSize: encryptedSize);
  }

  /// File-level encrypted backup export (GHSTBK02 + XChaCha20Poly1305) – real FFI.
  static Future<void> exportBackupToFile({
    required String filePath,
    required String passphrase,
  }) async {
    await rust.exportBackupTo(path: filePath, passphrase: passphrase);
  }

  static Future<void> importBackupFromFile({
    required String filePath,
    required String passphrase,
    required String profilePin,
  }) async {
    await rust.importBackupFrom(
      path: filePath,
      passphrase: passphrase,
      pin: profilePin,
    );
  }

  /// Legacy wrapper with metadata record – now also triggers file export if feasible.
  static Future<void> exportBackupToFileWithMetadata({
    required String filePath,
    required String passphrase,
    required String backupId,
    required String deviceId,
    required String checksum,
    required int encryptedSize,
  }) async {
    await exportBackupToFile(filePath: filePath, passphrase: passphrase);
    await createBackup(backupId, deviceId, checksum, encryptedSize);
  }
}
