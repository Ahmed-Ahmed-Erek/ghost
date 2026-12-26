// lib/screens/chats/broadcast_lists_screen.dart
// WhatsApp-parity broadcast lists: one-to-many without a group.
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust;
import '../../providers/contacts_provider.dart';

class BroadcastListsScreen extends ConsumerStatefulWidget {
  const BroadcastListsScreen({super.key});

  @override
  ConsumerState<BroadcastListsScreen> createState() =>
      _BroadcastListsScreenState();
}

class _BroadcastListsScreenState extends ConsumerState<BroadcastListsScreen> {
  List<(String, String, PlatformInt64)> _lists = [];
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    setState(() => _loading = true);
    try {
      final rows = await rust.getBroadcastLists();
      if (mounted) setState(() => _lists = rows);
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

  Future<void> _showCreate() async {
    final nameCtrl = TextEditingController();
    final contacts = ref.read(contactsProvider);
    final selected = <String>{};
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setD) => AlertDialog(
          title: const Text('New broadcast list'),
          content: SizedBox(
            width: double.maxFinite,
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  TextField(
                    controller: nameCtrl,
                    decoration: const InputDecoration(
                      labelText: 'List name',
                      border: OutlineInputBorder(),
                    ),
                  ),
                  const SizedBox(height: 8),
                  for (final c in contacts)
                    CheckboxListTile(
                      dense: true,
                      title: Text(
                        c.displayName,
                        overflow: TextOverflow.ellipsis,
                      ),
                      value: selected.contains(c.peerId),
                      onChanged: (v) => setD(() {
                        if (v == true) {
                          selected.add(c.peerId);
                        } else {
                          selected.remove(c.peerId);
                        }
                      }),
                    ),
                ],
              ),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: Text(AppLocalizations.of(context)!.cancel),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: Text(AppLocalizations.of(context)!.create),
            ),
          ],
        ),
      ),
    );
    if (ok != true || nameCtrl.text.trim().isEmpty) return;
    try {
      await rust.createBroadcastList(
        name: nameCtrl.text.trim(),
        recipientIds: selected.toList(),
      );
      await _load();
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Create failed: $e')));
      }
    }
  }

  Future<void> _sendTo(String broadcastId, String name) async {
    final ctrl = TextEditingController();
    final text = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Broadcast to $name'),
        content: TextField(
          controller: ctrl,
          maxLines: 3,
          autofocus: true,
          decoration: const InputDecoration(hintText: 'Message (E2EE fan-out)'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, ctrl.text.trim()),
            child: const Text('Send'),
          ),
        ],
      ),
    );
    if (text == null || text.isEmpty) return;
    try {
      await rust.sendBroadcastMessage(broadcastId: broadcastId, text: text);
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(const SnackBar(content: Text('Broadcast sent')));
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Send failed: $e')));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Broadcast lists')),
      floatingActionButton: FloatingActionButton(
        onPressed: _showCreate,
        tooltip: 'New broadcast',
        child: const Icon(Icons.campaign),
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : _lists.isEmpty
          ? const Center(
              child: Text('No broadcast lists — message many without a group.'),
            )
          : ListView.builder(
              itemCount: _lists.length,
              itemBuilder: (_, i) {
                final e = _lists[i];
                return ListTile(
                  leading: const CircleAvatar(
                    child: Icon(Icons.campaign_outlined),
                  ),
                  title: Text(e.$2),
                  subtitle: Text(
                    e.$1.length > 24 ? '${e.$1.substring(0, 12)}…' : e.$1,
                    style: const TextStyle(
                      fontSize: 11,
                      fontFamily: 'monospace',
                    ),
                  ),
                  trailing: IconButton(
                    icon: const Icon(Icons.send),
                    tooltip: 'Send broadcast',
                    onPressed: () => _sendTo(e.$1, e.$2),
                  ),
                );
              },
            ),
    );
  }
}
