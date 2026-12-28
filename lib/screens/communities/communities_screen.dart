import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust;
import '../../services/rust_service.dart';
import '../groups/group_chat_screen.dart';

/// A community is a named collection of existing group IDs. Membership fan-out
/// reuses the group wire protocol; no new Rust FFI required for P0.
/// Communities are persisted in the SQLCipher-backed Rust database.
class Community {
  final String id;
  final String name;
  final String description;
  final List<String> groupIds;
  const Community({
    required this.id,
    required this.name,
    this.description = '',
    this.groupIds = const [],
  });

  Community copyWith({
    String? name,
    String? description,
    List<String>? groupIds,
  }) => Community(
    id: id,
    name: name ?? this.name,
    description: description ?? this.description,
    groupIds: groupIds ?? this.groupIds,
  );
}

final communitiesProvider =
    NotifierProvider<CommunitiesNotifier, List<Community>>(
      CommunitiesNotifier.new,
    );

class CommunitiesNotifier extends Notifier<List<Community>> {
  bool _loadStarted = false;
  late Future<void> _loadFuture;

  @override
  List<Community> build() {
    if (!_loadStarted) {
      _loadStarted = true;
      _loadFuture = _load();
      unawaited(
        _loadFuture.then<void>(
          (_) {},
          onError: (Object error, StackTrace stackTrace) {
            FlutterError.reportError(
              FlutterErrorDetails(
                exception: error,
                stack: stackTrace,
                library: 'communities',
                context: ErrorDescription(
                  'while loading encrypted communities',
                ),
              ),
            );
          },
        ),
      );
    }
    return const [];
  }

  Future<void> _load() async {
    final records = await rust.loadCommunities();
    state = [
      for (final record in records)
        Community(
          id: record.communityId,
          name: record.name,
          description: record.description,
          groupIds: record.groupIds,
        ),
    ];
  }

  Future<void> create(String name, String description) async {
    final id = 'community_${DateTime.now().millisecondsSinceEpoch}';
    final community = Community(
      id: id,
      name: name.trim(),
      description: description.trim(),
    );
    await _loadFuture;
    await rust.saveCommunity(
      communityId: community.id,
      name: community.name,
      description: community.description,
      groupIds: community.groupIds,
    );
    state = [...state, community];
  }

  Future<void> addGroup(String communityId, String groupId) async {
    await _loadFuture;
    final updated = [
      for (final c in state)
        if (c.id == communityId && !c.groupIds.contains(groupId))
          c.copyWith(groupIds: [...c.groupIds, groupId])
        else
          c,
    ];
    await _saveCommunity(updated, communityId);
    state = updated;
  }

  Future<void> removeGroup(String communityId, String groupId) async {
    await _loadFuture;
    final updated = [
      for (final c in state)
        if (c.id == communityId)
          c.copyWith(groupIds: c.groupIds.where((g) => g != groupId).toList())
        else
          c,
    ];
    await _saveCommunity(updated, communityId);
    state = updated;
  }

  Future<void> delete(String communityId) async {
    await _loadFuture;
    await rust.deleteCommunity(communityId: communityId);
    state = state.where((c) => c.id != communityId).toList();
  }

  Future<void> _saveCommunity(
    List<Community> communities,
    String communityId,
  ) async {
    final community = communities.firstWhere((item) => item.id == communityId);
    await rust.saveCommunity(
      communityId: community.id,
      name: community.name,
      description: community.description,
      groupIds: community.groupIds,
    );
  }
}

class CommunitiesScreen extends ConsumerWidget {
  const CommunitiesScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final communities = ref.watch(communitiesProvider);
    return Scaffold(
      appBar: AppBar(title: const Text('Communities')),
      floatingActionButton: FloatingActionButton(
        onPressed: () => _showCreate(context, ref),
        tooltip: 'New community',
        child: const Icon(Icons.add),
      ),
      body: communities.isEmpty
          ? const Center(
              child: Text(
                'No communities yet — create one to bundle related groups.',
              ),
            )
          : ListView.builder(
              itemCount: communities.length,
              itemBuilder: (_, i) {
                final c = communities[i];
                return Card(
                  margin: const EdgeInsets.symmetric(
                    horizontal: 12,
                    vertical: 6,
                  ),
                  child: ExpansionTile(
                    leading: const Icon(Icons.groups),
                    title: Text(
                      c.name,
                      style: const TextStyle(fontWeight: FontWeight.bold),
                    ),
                    subtitle: Text(
                      c.description.isEmpty
                          ? '${c.groupIds.length} groups'
                          : '${c.description} • ${c.groupIds.length} groups',
                    ),
                    children: [
                      for (final gid in c.groupIds)
                        ListTile(
                          leading: const Icon(Icons.group, size: 20),
                          title: Text(
                            gid.length > 24 ? '${gid.substring(0, 12)}…' : gid,
                            style: const TextStyle(fontSize: 13),
                          ),
                          trailing: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              IconButton(
                                icon: const Icon(Icons.open_in_new, size: 20),
                                tooltip: 'Open group chat',
                                onPressed: () async {
                                  String name = gid;
                                  try {
                                    final groups = await ref
                                        .read(rustServiceProvider)
                                        .getGroups();
                                    final match = groups.where(
                                      (g) => g.id == gid,
                                    );
                                    if (match.isNotEmpty) {
                                      name = match.first.name;
                                    }
                                  } catch (_) {
                                    final _ = null;
                                  }
                                  if (context.mounted) {
                                    unawaited(
                                      Navigator.push(
                                      context,
                                      MaterialPageRoute(
                                        builder: (_) => GroupChatScreen(
                                          groupId: gid,
                                          groupName: name,
                                        ),
                                      ),
                                      ),
                                    );
                                  }
                                },
                              ),
                              IconButton(
                                icon: const Icon(
                                  Icons.remove_circle_outline,
                                  size: 20,
                                ),
                                onPressed: () async {
                                  try {
                                    await ref
                                        .read(communitiesProvider.notifier)
                                        .removeGroup(c.id, gid);
                                  } catch (error) {
                                    if (context.mounted) {
                                      ScaffoldMessenger.of(
                                        context,
                                      ).showSnackBar(
                                        SnackBar(
                                          content: Text(
                                            'Remove group failed: $error',
                                          ),
                                        ),
                                      );
                                    }
                                  }
                                },
                                tooltip: 'Remove from community',
                              ),
                            ],
                          ),
                        ),
                      ListTile(
                        leading: const Icon(Icons.add, size: 20),
                        title: const Text('Add group…'),
                        onTap: () => _showAddGroup(context, ref, c),
                      ),
                      ListTile(
                        leading: const Icon(
                          Icons.delete_outline,
                          size: 20,
                          color: Colors.red,
                        ),
                        title: const Text(
                          'Delete community',
                          style: TextStyle(color: Colors.red),
                        ),
                        subtitle: const Text(
                          'Groups are kept',
                          style: TextStyle(fontSize: 11),
                        ),
                        onTap: () async {
                          final ok = await showDialog<bool>(
                            context: context,
                            builder: (ctx) => AlertDialog(
                              title: const Text('Delete community?'),
                              content: Text(
                                'Remove "${c.name}"? Groups are kept.',
                              ),
                              actions: [
                                TextButton(
                                  onPressed: () => Navigator.pop(ctx, false),
                                  child: Text(
                                    AppLocalizations.of(context)!.cancel,
                                  ),
                                ),
                                FilledButton(
                                  onPressed: () => Navigator.pop(ctx, true),
                                  child: const Text('Delete'),
                                ),
                              ],
                            ),
                          );
                          if (ok == true) {
                            try {
                              await ref
                                  .read(communitiesProvider.notifier)
                                  .delete(c.id);
                            } catch (error) {
                              if (context.mounted) {
                                ScaffoldMessenger.of(context).showSnackBar(
                                  SnackBar(
                                    content: Text(
                                      'Delete community failed: $error',
                                    ),
                                  ),
                                );
                              }
                            }
                          }
                        },
                      ),
                    ],
                  ),
                );
              },
            ),
    );
  }

  void _showCreate(BuildContext context, WidgetRef ref) {
    final name = TextEditingController();
    final desc = TextEditingController();
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('New community'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: name,
              decoration: const InputDecoration(labelText: 'Name'),
            ),
            TextField(
              controller: desc,
              decoration: const InputDecoration(
                labelText: 'Description (optional)',
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          FilledButton(
            onPressed: () async {
              if (name.text.trim().isEmpty) return;
              try {
                await ref
                    .read(communitiesProvider.notifier)
                    .create(name.text, desc.text);
                if (ctx.mounted) Navigator.pop(ctx);
              } catch (error) {
                if (context.mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(content: Text('Create community failed: $error')),
                  );
                }
              }
            },
            child: Text(AppLocalizations.of(context)!.create),
          ),
        ],
      ),
    );
  }

  void _showAddGroup(BuildContext context, WidgetRef ref, Community c) async {
    try {
      final groups = await ref.read(rustServiceProvider).getGroups();
      if (!context.mounted) return;
      await showDialog(
        // ignore: use_build_context_synchronously
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Add group'),
          content: SizedBox(
            width: double.maxFinite,
            child: ListView.builder(
              shrinkWrap: true,
              itemCount: groups.length,
              itemBuilder: (_, i) => ListTile(
                title: Text(groups[i].name),
                subtitle: Text(
                  '${groups[i].members.length} members',
                  style: const TextStyle(fontSize: 11),
                ),
                onTap: () async {
                  try {
                    await ref
                        .read(communitiesProvider.notifier)
                        .addGroup(c.id, groups[i].id);
                    if (ctx.mounted) Navigator.pop(ctx);
                  } catch (error) {
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text('Add group failed: $error')),
                      );
                    }
                  }
                },
              ),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Close'),
            ),
          ],
        ),
      );
    } catch (e) {
      if (context.mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Load groups failed: $e')));
      }
    }
  }
}
