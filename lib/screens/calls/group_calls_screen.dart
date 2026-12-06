import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/providers/groups_provider.dart';
import 'package:ghost_sovereign/services/group_calls_service.dart';
import 'package:ghost_sovereign/services/rust_service.dart'
    show rustServiceProvider;
import 'package:ghost_sovereign/src/calls/call_limits.dart';
import 'package:ghost_sovereign/screens/calls/call_screen.dart';
import '../../l10n/ux_copy.dart';

class GroupCallsScreen extends ConsumerStatefulWidget {
  const GroupCallsScreen({super.key});

  @override
  ConsumerState<GroupCallsScreen> createState() => _GroupCallsScreenState();
}

class _GroupCallsScreenState extends ConsumerState<GroupCallsScreen> {
  final TextEditingController _groupNameController = TextEditingController();
  bool _isCreating = false;

  @override
  void dispose() {
    _groupNameController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final groupsAsync = ref.watch(groupsProvider);
    final activeCallAsync = ref.watch(groupCallNotifierProvider);

    return Scaffold(
      appBar: AppBar(
        title: const Text('Group Calls'),
        actions: [
          IconButton(
            icon: const Icon(Icons.add),
            onPressed: _isCreating ? null : _showCreateGroupCallDialog,
            tooltip: 'Start group call',
          ),
        ],
      ),
      body: Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
            child: Semantics(
              label:
                  'Group calls support up to $maxGroupCallParticipants participants total',
              child: Text(
                'Up to $maxGroupCallParticipants participants per call, including you.',
                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  color: Theme.of(context).colorScheme.onSurfaceVariant,
                ),
                textAlign: TextAlign.center,
              ),
            ),
          ),
          // Active call banner
          activeCallAsync.when(
            data: (call) {
              if (call != null) {
                return _buildActiveCallBanner(call);
              }
              return const SizedBox.shrink();
            },
            loading: () => const SizedBox.shrink(),
            error: (_, __) => const SizedBox.shrink(),
          ),
          // Groups list
          Expanded(
            child: groupsAsync.when(
              data: (groups) {
                if (groups.isEmpty) {
                  return _buildEmptyState();
                }
                return ListView.builder(
                  padding: const EdgeInsets.all(16),
                  itemCount: groups.length,
                  itemBuilder: (context, index) {
                    final group = groups[index];
                    return _buildGroupCallTile(group);
                  },
                );
              },
              loading: () => const Center(child: CircularProgressIndicator()),
              error: (e, _) => _buildErrorState(UxCopy.rustError(context, e)),
            ),
          ),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _isCreating ? null : _showCreateGroupCallDialog,
        icon: const Icon(Icons.video_call),
        label: const Text('Start call'),
      ),
    );
  }

  Widget _buildActiveCallBanner(GroupCallSession call) {
    return Container(
      padding: const EdgeInsets.all(16),
      color: Theme.of(context).colorScheme.primaryContainer,
      child: Row(
        children: [
          CircleAvatar(
            backgroundColor: Theme.of(context).colorScheme.primary,
            child: Icon(
              Icons.video_call,
              color: Theme.of(context).colorScheme.onPrimary,
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Active group call',
                  style: Theme.of(context).textTheme.titleMedium?.copyWith(
                    color: Theme.of(context).colorScheme.onPrimaryContainer,
                  ),
                ),
                Text(
                  '${call.participants.length}/${call.maxParticipants} participants',
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: Theme.of(
                      context,
                    ).colorScheme.onPrimaryContainer.withValues(alpha: 0.8),
                  ),
                ),
              ],
            ),
          ),
          PopupMenuButton<bool>(
            tooltip: 'Choose audio or video',
            onSelected: (isVideo) async {
              await _joinCall(call.callId, call.groupId, isVideo: isVideo);
            },
            itemBuilder: (context) => const [
              PopupMenuItem<bool>(
                value: false,
                child: Text('Join with audio'),
              ),
              PopupMenuItem<bool>(
                value: true,
                child: Text('Join with video'),
              ),
            ],
            child: const Padding(
              padding: EdgeInsets.symmetric(horizontal: 12, vertical: 8),
              child: Text('Join'),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildGroupCallTile(GroupInfo group) {
    return Card(
      margin: const EdgeInsets.only(bottom: 12),
      child: ListTile(
        leading: CircleAvatar(
          backgroundColor: Theme.of(context).colorScheme.primaryContainer,
          child: Text(
            group.groupName.isNotEmpty ? group.groupName[0].toUpperCase() : '?',
            style: TextStyle(
              color: Theme.of(context).colorScheme.onPrimaryContainer,
            ),
          ),
        ),
        title: Text(group.groupName),
        subtitle: Text('${group.memberCount} members • Tap to start call'),
        trailing: IconButton(
          icon: const Icon(Icons.video_call),
          onPressed: () async {
            await _startGroupCall(group.groupId, group.groupName, isVideo: true);
          },
          tooltip: 'Start group call',
        ),
        onTap: () => _showGroupCallOptions(group.groupId, group.groupName),
      ),
    );
  }

  Widget _buildEmptyState() {
    return Center(
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(
            Icons.video_call_outlined,
            size: 80,
            color: Theme.of(context).colorScheme.onSurfaceVariant,
          ),
          const SizedBox(height: 16),
          Text(
            'No groups yet',
            style: Theme.of(context).textTheme.headlineSmall,
          ),
          const SizedBox(height: 8),
          Text(
            'Create a group to start group calls',
            style: Theme.of(context).textTheme.bodyMedium?.copyWith(
              color: Theme.of(context).colorScheme.onSurfaceVariant,
            ),
          ),
          const SizedBox(height: 16),
          ElevatedButton.icon(
            onPressed: _showCreateGroupCallDialog,
            icon: const Icon(Icons.add),
            label: const Text('Create group'),
          ),
        ],
      ),
    );
  }

  Widget _buildErrorState(String error) {
    return Center(
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(
            Icons.error_outline,
            size: 80,
            color: Theme.of(context).colorScheme.error,
          ),
          const SizedBox(height: 16),
          Text(
            'Error loading groups',
            style: Theme.of(context).textTheme.headlineSmall,
          ),
          const SizedBox(height: 8),
          Text(
            error,
            style: Theme.of(
              context,
            ).textTheme.bodyMedium?.copyWith(color: Colors.grey),
          ),
        ],
      ),
    );
  }

  Future<void> _showCreateGroupCallDialog() async {
    await showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Start group call'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: _groupNameController,
              decoration: const InputDecoration(labelText: 'Group name'),
              autofocus: true,
            ),
            const SizedBox(height: 16),
            const Text('Select a group or create a new one'),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          ElevatedButton(
            onPressed: _isCreating
                ? null
                : () async {
                    if (_groupNameController.text.trim().isNotEmpty) {
                      Navigator.pop(context);
                      await _createGroupAndCall(
                        _groupNameController.text.trim(),
                      );
                    }
                  },
            child: const Text('Start'),
          ),
        ],
      ),
    );
  }

  Future<void> _createGroupAndCall(String groupName) async {
    setState(() => _isCreating = true);
    try {
      // First create the group
      final group = await ref
          .read(rustServiceProvider)
          .createGroup(groupName, []);
      // Then start the group call
      final callId = await ref
          .read(groupCallNotifierProvider.notifier)
          .createCall(
            groupId: group.id,
            maxParticipants: maxGroupCallParticipants,
            recordingEnabled: false,
            screenShareEnabled: true,
          );
      await _joinCall(callId, group.id, isVideo: true);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(UxCopy.rustError(context, e))));
      }
    } finally {
      if (mounted) setState(() => _isCreating = false);
    }
  }

  Future<void> _startGroupCall(
    String groupId,
    String groupName, {
    required bool isVideo,
  }) async {
    final callId = await ref
        .read(groupCallNotifierProvider.notifier)
        .createCall(
          groupId: groupId,
          maxParticipants: maxGroupCallParticipants,
          recordingEnabled: false,
          screenShareEnabled: true,
        );
    await _joinCall(callId, groupId, isVideo: isVideo);
  }

  void _showGroupCallOptions(String groupId, String groupName) {
    showModalBottomSheet(
      context: context,
      builder: (context) => Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ListTile(
            leading: const Icon(Icons.video_call),
            title: const Text('Start video call'),
            onTap: () async {
              Navigator.pop(context);
              await _startGroupCall(groupId, groupName, isVideo: true);
            },
          ),
          ListTile(
            leading: const Icon(Icons.call),
            title: const Text('Start audio call'),
            onTap: () async {
              Navigator.pop(context);
              await _startGroupCall(groupId, groupName, isVideo: false);
            },
          ),
          ListTile(
            leading: const Icon(Icons.settings),
            title: const Text('Call settings'),
            onTap: () {
              Navigator.pop(context);
              _showCallSettings(groupId);
            },
          ),
        ],
      ),
    );
  }

  void _showCallSettings(String groupId) {
    showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Call settings'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            SwitchListTile(
              title: const Text('Recording enabled'),
              value: false,
              onChanged: (v) {},
            ),
            SwitchListTile(
              title: const Text('Screen sharing'),
              value: true,
              onChanged: (v) {},
            ),
            ListTile(
              title: const Text('Max participants'),
              subtitle: const Text('$maxGroupCallParticipants'),
              onTap: () {},
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  Future<void> _joinCall(
    String callId,
    String groupId, {
    required bool isVideo,
  }) async {
    try {
      await ref.read(groupCallNotifierProvider.notifier).joinCall(callId);
      final localPeerId = await ref.read(rustServiceProvider).getMyPeerId();
      final groups = await ref.read(rustServiceProvider).getGroups();
      final matchingGroups = groups
          .where((candidate) => candidate.id == groupId)
          .toList();
      if (matchingGroups.isEmpty) {
        throw StateError('Group $groupId is not available locally');
      }

      // Every participant must build the same mesh roster. The active session's
      // participant list grows as people join, which would otherwise make the
      // signed group-offer envelopes disagree between existing and new peers.
      final peerIds = matchingGroups.single.members
          .map((peerId) => peerId.trim())
          .where((peerId) => peerId.isNotEmpty && peerId != localPeerId)
          .toSet()
          .toList()
        ..sort();
      if (!mounted) return;
      await Navigator.push(
        context,
        MaterialPageRoute(
          builder: (context) => CallScreen(
            peerId: 'group_$callId',
            peerName: 'Group Call',
            isVideo: isVideo,
            groupId: groupId,
            groupCallId: callId,
            groupPeerIds: peerIds,
          ),
        ),
      );
    } catch (error) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('Unable to join group call: $error')),
        );
      }
    }
  }
}
