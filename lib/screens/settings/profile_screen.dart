// lib/screens/settings/profile_screen.dart
// Sovereign identity is immutable (key-derived). This screen shows the
// local profile honestly instead of faking an edit that Rust cannot persist.
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust;
import '../../services/rust_service.dart';

class ProfileScreen extends ConsumerStatefulWidget {
  const ProfileScreen({super.key});

  @override
  ConsumerState<ProfileScreen> createState() => _ProfileScreenState();
}

class _ProfileScreenState extends ConsumerState<ProfileScreen> {
  rust.Profile? _profile;
  String _myPeerId = '';
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    setState(() => _loading = true);
    try {
      final p = await rust.loadLocalProfile();
      String pid = '';
      try {
        pid = await ref.read(rustServiceProvider).getMyPeerId();
      } catch (_) {
        final _ = null;
      }
      if (mounted) {
        setState(() {
          _profile = p;
          _myPeerId = pid;
        });
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Load failed: $e')));
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Profile')),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : ListView(
              padding: const EdgeInsets.all(16),
              children: [
                const Center(
                  child: Icon(
                    Icons.account_circle,
                    size: 88,
                    color: Color(0xFF00E5FF),
                  ),
                ),
                const SizedBox(height: 12),
                Center(
                  child: Text(
                    _profile?.displayName.isNotEmpty == true
                        ? _profile!.displayName
                        : 'Ghost user',
                    style: const TextStyle(
                      fontSize: 22,
                      fontWeight: FontWeight.bold,
                    ),
                  ),
                ),
                const SizedBox(height: 4),
                const Center(
                  child: Text(
                    'Sovereign identity • key-derived • immutable',
                    style: TextStyle(fontSize: 12, color: Colors.grey),
                  ),
                ),
                const SizedBox(height: 20),
                _row('User ID', _profile?.userId ?? '—'),
                _row('Peer ID', _myPeerId.isEmpty ? '—' : _myPeerId),
                _row('Display name', _profile?.displayName ?? '—'),
                const SizedBox(height: 12),
                const Text(
                  'To change your display name, restore your identity on a new profile — '
                  'the name is bound to your keys so contacts always verify the same sovereign.',
                  style: TextStyle(fontSize: 12, color: Colors.grey),
                ),
              ],
            ),
    );
  }

  Widget _row(String label, String value) {
    return Card(
      margin: const EdgeInsets.symmetric(vertical: 6),
      child: ListTile(
        title: Text(
          label,
          style: const TextStyle(fontSize: 12, color: Colors.grey),
        ),
        subtitle: SelectableText(
          value,
          style: const TextStyle(fontSize: 14, fontFamily: 'monospace'),
        ),
        trailing: IconButton(
          icon: const Icon(Icons.copy, size: 18),
          tooltip: 'Copy',
          onPressed: () {
            Clipboard.setData(ClipboardData(text: value));
            ScaffoldMessenger.of(context).showSnackBar(
              SnackBar(content: Text(AppLocalizations.of(context)!.copied)),
            );
          },
        ),
      ),
    );
  }
}
