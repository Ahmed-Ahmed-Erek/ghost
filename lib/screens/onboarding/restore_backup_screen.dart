import 'dart:async';
import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../providers/auth_provider.dart';
import '../../services/backup_service.dart';
import '../home_shell.dart';
import '../lock/lock_screen.dart';

class RestoreBackupScreen extends ConsumerStatefulWidget {
  const RestoreBackupScreen({super.key});

  @override
  ConsumerState<RestoreBackupScreen> createState() => _RestoreBackupScreenState();
}

class _RestoreBackupScreenState extends ConsumerState<RestoreBackupScreen> {
  final _passphraseController = TextEditingController();
  final _profilePinController = TextEditingController();
  bool _loading = false;
  String? _error;

  Future<void> _restore() async {
    final passphrase = _passphraseController.text.trim();
    final profilePin = _profilePinController.text.trim();

    if (passphrase.trim().length < 8) {
      setState(() => _error = 'Enter the backup passphrase (at least 8 characters).');
      return;
    }
    if (profilePin.length < 6 ||
        profilePin.length > 32 ||
        !RegExp(r'^[0-9]+$').hasMatch(profilePin)) {
      setState(() => _error = 'Enter the original profile PIN (6–32 digits).');
      return;
    }

    setState(() {
      _loading = true;
      _error = null;
    });

    try {
      final result = await FilePicker.platform.pickFiles(
        type: FileType.custom,
        allowedExtensions: const ['gbs'],
        allowMultiple: false,
        withData: false,
      );
      if (!mounted || result == null || result.files.isEmpty) return;

      final file = result.files.single;
      final path = file.path;
      if (path == null || path.isEmpty) {
        throw StateError('The selected backup file is not accessible on this device.');
      }

      await BackupService.importBackupFromFile(
        filePath: path,
        passphrase: passphrase,
        profilePin: profilePin,
      );

      // The Rust import validates the backup and PIN, stages the database,
      // restores the identity and sessions, then atomically activates it.
      await ref.read(authProvider.notifier).completeBackupRestore();
      if (!mounted) return;

      _passphraseController.clear();
      _profilePinController.clear();
      unawaited(
        Navigator.of(context).pushAndRemoveUntil(
          MaterialPageRoute<void>(
            builder: (_) => const LockScreen(
              initiallyLocked: false,
              child: HomeShell(),
            ),
          ),
          (_) => false,
        ),
      );
    } catch (error) {
      if (mounted) {
        setState(() => _error = 'Restore failed: $error');
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Restore encrypted backup')),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Icon(Icons.enhanced_encryption, size: 52),
              const SizedBox(height: 16),
              Text(
                'Restore your existing Ghost identity',
                style: Theme.of(context).textTheme.titleLarge,
              ),
              const SizedBox(height: 8),
              const Text(
                'Choose the .gbs backup created by Ghost Sovereign. '
                'This restores the identity keys and saved sessions from that backup. '
                'A mnemonic phrase alone cannot restore the original hybrid identity.',
              ),
              const SizedBox(height: 24),
              TextField(
                controller: _passphraseController,
                obscureText: true,
                autocorrect: false,
                enableSuggestions: false,
                textInputAction: TextInputAction.next,
                decoration: const InputDecoration(
                  labelText: 'Backup passphrase',
                  helperText: 'The passphrase used when this backup was exported.',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: _profilePinController,
                obscureText: true,
                keyboardType: TextInputType.number,
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                maxLength: 32,
                textInputAction: TextInputAction.done,
                onSubmitted: (_) {
                  if (!_loading) _restore();
                },
                decoration: const InputDecoration(
                  labelText: 'Original profile PIN',
                  helperText: 'The PIN protecting the identity inside the backup.',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 20),
              if (_error != null) ...[
                Text(
                  _error!,
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
                const SizedBox(height: 16),
              ],
              FilledButton.icon(
                onPressed: _loading ? null : _restore,
                icon: _loading
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.file_open),
                label: Text(_loading ? 'Restoring…' : 'Choose backup and restore'),
              ),
              const SizedBox(height: 12),
              const Text(
                'The existing device data is not replaced until the encrypted backup '
                'and profile PIN have been validated by the Rust restore layer.',
                style: TextStyle(color: Colors.grey, fontSize: 12),
              ),
            ],
          ),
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
