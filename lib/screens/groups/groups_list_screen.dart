// lib/screens/groups/groups_list_screen.dart
// WhatsApp-parity group list: create, open, leave. Wires the previously
// orphan GroupChatScreen into reachable navigation.
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../../providers/contacts_provider.dart';
import '../../services/rust_service.dart';
import 'group_chat_screen.dart';

class GroupsListScreen extends ConsumerStatefulWidget {
  const GroupsListScreen({super.key});

  @override
  ConsumerState<GroupsListScreen> createState() => _GroupsListScreenState();
}

class _GroupsListScreenState extends ConsumerState<GroupsListScreen> {
  List<GroupInfo> _groups = [];
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _loading = true);
    try {
      final groups = await ref.read(rustServiceProvider).getGroups();
      if (mounted) setState(() => _groups = groups);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Load groups failed: $e')));
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _showCreate() async {
    final nameCtrl = TextEditingController();
    final contacts = ref.read(contactsProvider);
    final selected = <String>{};
    final created = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: const Text('New group'),
          content: SizedBox(
            width: double.maxFinite,
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  TextField(
                    controller: nameCtrl,
                    decoration: const InputDecoration(
                      labelText: 'Group name',
                      border: OutlineInputBorder(),
                    ),
                    maxLength: 64,
                  ),
                  const SizedBox(height: 8),
                  const Align(
                    alignment: Alignment.centerLeft,
                    child: Text(
                      'Members (optional)',
                      style: TextStyle(fontWeight: FontWeight.bold),
                    ),
                  ),
                  if (contacts.isEmpty)
                    const Padding(
                      padding: EdgeInsets.all(8),
                      child: Text(
                        'No contacts yet — add via QR first.',
                        style: TextStyle(fontSize: 12, color: Colors.grey),
                      ),
                    ),
                  for (final c in contacts)
                    CheckboxListTile(
                      dense: true,
                      title: Text(
                        c.displayName,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: Text(
                        c.peerId.length > 20
                            ? '${c.peerId.substring(0, 12)}…'
                            : c.peerId,
                        style: const TextStyle(
                          fontSize: 11,
                          fontFamily: 'monospace',
                        ),
                      ),
                      value: selected.contains(c.peerId),
                      onChanged: (v) => setDialogState(() {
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
              onPressed: () {
                if (nameCtrl.text.trim().isEmpty) return;
                Navigator.pop(ctx, true);
              },
              child: Text(AppLocalizations.of(context)!.create),
            ),
          ],
        ),
      ),
    );
    if (created != true) return;
    try {
      await ref
          .read(rustServiceProvider)
          .createGroup(nameCtrl.text.trim(), selected.toList());
      await _load();
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(const SnackBar(content: Text('Group created')));
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Create failed: $e')));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Groups'),
        actions: [
          IconButton(
            icon: const Icon(Icons.refresh),
            tooltip: 'Refresh',
            onPressed: _load,
          ),
        ],
      ),
      floatingActionButton: FloatingActionButton(
        onPressed: _showCreate,
        tooltip: 'New group',
        child: const Icon(Icons.group_add),
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : RefreshIndicator(
              onRefresh: _load,
              child: _groups.isEmpty
                  ? ListView(
                      children: const [
                        SizedBox(height: 80),
                        Center(
                          child: Text(
                            'No groups yet — create one to chat with many.',
                          ),
                        ),
                      ],
                    )
                  : ListView.builder(
                      itemCount: _groups.length,
                      itemBuilder: (_, i) {
                        final g = _groups[i];
                        return ListTile(
                          leading: CircleAvatar(
                            child: Text(
                              g.name.isNotEmpty ? g.name[0].toUpperCase() : 'G',
                            ),
                          ),
                          title: Text(
                            g.name,
                            style: const TextStyle(fontWeight: FontWeight.bold),
                          ),
                          subtitle: Text(
                            '${g.members.length} member${g.members.length == 1 ? '' : 's'}',
                          ),
                          trailing: const Icon(Icons.chevron_right, size: 20),
                          onTap: () => Navigator.push(
                            context,
                            MaterialPageRoute(
                              builder: (_) => GroupChatScreen(
                                groupId: g.id,
                                groupName: g.name,
                              ),
                            ),
                          ).then((_) => _load()),
                        );
                      },
                    ),
            ),
    );
  }
}
