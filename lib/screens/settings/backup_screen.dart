// lib/screens/settings/backup_screen.dart
import 'dart:io';
import 'package:crypto/crypto.dart';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path_provider/path_provider.dart';

import '../../providers/auth_provider.dart';
import '../../services/backup_service.dart';
import '../../services/rust_service.dart';

class BackupScreen extends ConsumerStatefulWidget {
  const BackupScreen({super.key});

  @override
  ConsumerState<BackupScreen> createState() => _BackupScreenState();
}

class _BackupScreenState extends ConsumerState<BackupScreen> {
  final _passphraseController = TextEditingController();
  final _profilePinController = TextEditingController();
  bool _loading = false;
  String? _statusMessage;

  Future<void> _exportBackup() async {
    final passphrase = _passphraseController.text.trim();
    if (passphrase.length < 8) {
      setState(() => _statusMessage = 'Passphrase must be at least 8 characters long.');
      return;
    }

    String? dir;
    try {
      dir = await FilePicker.platform.getDirectoryPath(
        dialogTitle: 'Choose backup destination folder',
      );
    } catch (_) {
      final _ = null;
    }
    // Android 13+ scoped storage fallback: use app documents dir if picker cancelled/unsupported
    if (dir == null || dir.isEmpty) {
      try {
        final appDir = await getApplicationDocumentsDirectory();
        dir = appDir.path;
      } catch (_) {
        setState(() => _statusMessage = 'No folder selected and app directory unavailable.');
        return;
      }
    }

    final output = '$dir/ghost-backup-${DateTime.now().millisecondsSinceEpoch}.gbs';

    setState(() {
      _loading = true;
      _statusMessage = null;
    });

    try {
      await BackupService.exportBackupToFile(
        filePath: output,
        passphrase: passphrase,
      );
      final backupFile = File(output);
      final size = await backupFile.length();
      if (size == 0) {
        throw StateError('Exported backup is empty');
      }
      final checksum = (await sha256.bind(backupFile.openRead()).first)
          .toString();
      await BackupService.recordBackupMetadata(
        backupId: 'manual-${DateTime.now().millisecondsSinceEpoch}',
        deviceId: 'local-device',
        checksum: checksum,
        encryptedSize: size,
      );
      if (!mounted) return;
      setState(() => _statusMessage = 'Encrypted backup exported successfully.');
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Backup exported successfully.')),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _statusMessage = 'Export failed: ${e.toString()}');
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Export failed: ${e.toString()}')),
      );
    } finally {
      if (mounted) {
        setState(() => _loading = false);
      }
    }
  }

  Future<void> _importBackup() async {
    if (ref.read(rustServiceProvider).isInitialized) {
      setState(() {
        _statusMessage =
            'In-place restore is blocked while P2P networking is active. '
            'Export the backup here, then restore it on the destination device '
            'during first-run onboarding, before creating an identity.';
      });
      return;
    }

    final passphrase = _passphraseController.text.trim();
    final profilePin = _profilePinController.text;
    if (passphrase.length < 8) {
      setState(() => _statusMessage = 'Passphrase must be at least 8 characters long.');
      return;
    }
    if (profilePin.length < 6) {
      setState(() => _statusMessage = 'Enter the profile PIN used to protect this backup.');
      return;
    }

    final result = await FilePicker.platform.pickFiles(
      type: FileType.custom,
      allowedExtensions: const ['gbs'],
      allowMultiple: false,
    );

    final path = result == null || result.files.isEmpty
        ? null
        : result.files.single.path;
    if (path == null || path.isEmpty) {
      return;
    }

    setState(() {
      _loading = true;
      _statusMessage = null;
    });

    try {
      await BackupService.importBackupFromFile(
        filePath: path,
        passphrase: passphrase,
        profilePin: profilePin,
      );
      await ref.read(authProvider.notifier).completeBackupRestore();
      if (!mounted) return;
      setState(() => _statusMessage = 'Backup restored successfully.');
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Backup restored successfully.')),
      );
    } catch (e) {
      if (!mounted) return;
      setState(() => _statusMessage = 'Restore failed: ${e.toString()}');
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Restore failed: ${e.toString()}')),
      );
    } finally {
      if (mounted) {
        setState(() => _loading = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Backup & Restore')),
      body: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Encrypted backup',
              style: TextStyle(fontSize: 20, fontWeight: FontWeight.bold),
            ),
            const SizedBox(height: 12),
            const Text(
              'Export an encrypted backup here. Restore it on a destination device during first-run onboarding, before the P2P network starts.',
              style: TextStyle(color: Colors.grey),
            ),
            const SizedBox(height: 20),
            TextField(
              controller: _passphraseController,
              obscureText: true,
              decoration: const InputDecoration(
                labelText: 'Backup passphrase',
                helperText: 'Minimum 8 characters',
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _profilePinController,
              obscureText: true,
              keyboardType: TextInputType.number,
              decoration: const InputDecoration(
                labelText: 'Profile PIN for restore',
                helperText: 'Separate from the backup passphrase',
              ),
            ),
            const SizedBox(height: 20),
            Row(
              children: [
                Expanded(
                  child: ElevatedButton.icon(
                    onPressed: _loading ? null : _exportBackup,
                    icon: const Icon(Icons.file_upload),
                    label: const Text('Export backup'),
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: _loading ? null : _importBackup,
                    icon: const Icon(Icons.file_download),
                    label: const Text('Restore backup'),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 20),
            if (_loading)
              const Center(child: CircularProgressIndicator()),
            if (_statusMessage != null)
              Container(
                width: double.infinity,
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: Theme.of(context).colorScheme.surfaceContainerHighest,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Text(_statusMessage!),
              ),
            const SizedBox(height: 24),
            const Divider(),
            const SizedBox(height: 8),
            const Text(
              'Recovery baseline',
              style: TextStyle(fontSize: 18, fontWeight: FontWeight.bold),
            ),
            const SizedBox(height: 8),
            const Text(
              'This backup flow is the first production-grade recovery mechanism for the app and is designed to be compatible with the existing Rust backup layer.',
              style: TextStyle(color: Colors.grey),
            ),
          ],
        ),
      ),
    );
  }

  @override
  void dispose() {
    _passphraseController.dispose();
    _profilePinController.dispose();
    super.dispose();
  }
}
