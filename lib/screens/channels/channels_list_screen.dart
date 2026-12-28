import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/models/channel.dart';
import 'package:ghost_sovereign/providers/channels_provider.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import '../../l10n/ux_copy.dart';
import 'channel_chat_screen.dart';

class ChannelsListScreen extends ConsumerStatefulWidget {
  const ChannelsListScreen({super.key});
  @override
  ConsumerState<ChannelsListScreen> createState() => _ChannelsListScreenState();
}

class _ChannelsListScreenState extends ConsumerState<ChannelsListScreen> {
  final _search = TextEditingController();
  bool _showPublic = false;
  String _myPeerId = '';

  @override
  void initState() {
    super.initState();
    unawaited(
      Future<void>.microtask(
        () => ref.read(channelsProvider.notifier).refresh(),
      ),
    );
    unawaited(
      Future<void>.microtask(() async {
        try {
          final id = await ref.read(rustServiceProvider).getMyPeerId();
          if (mounted) setState(() => _myPeerId = id);
        } catch (e) {
          final _ = e;
        }
      }),
    );
  }

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final channels = ref.watch(channelsProvider);
    final loadState = ref.watch(channelsLoadStateProvider);
    final q = _search.text.toLowerCase();
    final filtered = channels
        .where(
          (c) =>
              q.isEmpty ||
              c.name.toLowerCase().contains(q) ||
              c.description.toLowerCase().contains(q),
        )
        .toList();
    return Scaffold(
      appBar: AppBar(
        title: const Text('Channels'),
        actions: [
          IconButton(
            icon: const Icon(Icons.refresh),
            tooltip: 'Refresh channels',
            onPressed: () => ref.read(channelsProvider.notifier).refresh(),
          ),
        ],
        bottom: PreferredSize(
          preferredSize: const Size.fromHeight(56),
          child: Padding(
            padding: const EdgeInsets.all(12),
            child: TextField(
              controller: _search,
              decoration: InputDecoration(
                hintText: 'Search channels...',
                prefixIcon: const Icon(Icons.search),
                isDense: true,
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(12),
                ),
              ),
              onChanged: (_) => setState(() {}),
            ),
          ),
        ),
      ),
      body: Column(
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            child: Wrap(
              alignment: WrapAlignment.center,
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: 8,
              children: [
                ChoiceChip(
                  label: const Text('My channels'),
                  selected: !_showPublic,
                  onSelected: (_) => setState(() => _showPublic = false),
                ),
                ChoiceChip(
                  label: const Text('Public discover'),
                  selected: _showPublic,
                  onSelected: (_) => setState(() => _showPublic = true),
                ),
                IconButton(
                  icon: const Icon(Icons.add_link),
                  tooltip: 'Join via invite link',
                  onPressed: _showJoinDialog,
                ),
              ],
            ),
          ),
          if (_showPublic) _PublicDiscover(),
          if (!_showPublic)
            Expanded(
              child: loadState.when(
                loading: () => channels.isEmpty
                    ? const Center(child: CircularProgressIndicator())
                    : _channelList(filtered),
                error: (error, _) => _loadError(error),
                data: (_) => filtered.isEmpty
                    ? _emptyChannels()
                    : _channelList(filtered),
              ),
            ),
        ],
      ),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: _showCreateDialog,
        icon: const Icon(Icons.add),
        label: const Text('Create channel'),
      ),
    );
  }

  Widget _channelList(List<ChannelInfo> channels) => ListView.builder(
    itemCount: channels.length,
    itemBuilder: (_, i) {
      final c = channels[i];
      return ListTile(
        leading: CircleAvatar(
          backgroundColor: c.isBroadcast ? Colors.deepPurple : Colors.teal,
          child: Icon(
            c.isBroadcast ? Icons.campaign : Icons.live_tv,
            color: Colors.white,
          ),
        ),
        title: Text(
          c.name,
          style: const TextStyle(fontWeight: FontWeight.w600),
        ),
        subtitle: Text(
          '${c.subscriberCount} subscribers • ${c.isPublic ? 'Public' : 'Private'}${c.isBroadcast ? ' • Broadcast' : ''}\n${c.description}',
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
        ),
        isThreeLine: true,
        trailing: PopupMenuButton<String>(
          tooltip: 'Channel actions',
          onSelected: (v) => _handleMenu(v, c),
          itemBuilder: (_) => [
            const PopupMenuItem(value: 'open', child: Text('Open')),
            const PopupMenuItem(value: 'invite', child: Text('Invite link')),
            const PopupMenuItem(
              value: 'leave',
              child: Text('Leave', style: TextStyle(color: Colors.red)),
            ),
            if (_myPeerId.isNotEmpty && c.ownerId == _myPeerId)
              const PopupMenuItem(
                value: 'delete',
                child: Text('Delete', style: TextStyle(color: Colors.red)),
              ),
          ],
        ),
        onTap: () => Navigator.push(
          context,
          MaterialPageRoute(
            builder: (_) =>
                ChannelChatScreen(channelId: c.id, channelName: c.name),
          ),
        ),
      );
    },
  );

  Widget _emptyChannels() => LayoutBuilder(
    builder: (context, constraints) => SingleChildScrollView(
      child: ConstrainedBox(
        constraints: BoxConstraints(minHeight: constraints.maxHeight),
        child: Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  Icons.campaign_outlined,
                  size: 64,
                  color: Theme.of(context).colorScheme.onSurfaceVariant,
                ),
                const SizedBox(height: 16),
                Text(
                  'No channels yet',
                  style: Theme.of(context).textTheme.titleLarge,
                ),
                const SizedBox(height: 8),
                Text(
                  'Create a channel or discover public channels to follow.',
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                    color: Theme.of(context).colorScheme.onSurfaceVariant,
                  ),
                ),
                const SizedBox(height: 16),
                FilledButton.icon(
                  onPressed: _showCreateDialog,
                  icon: const Icon(Icons.add),
                  label: const Text('Create channel'),
                ),
              ],
            ),
          ),
        ),
      ),
    ),
  );

  Widget _loadError(Object error) => Center(
    child: Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(
            Icons.cloud_off_outlined,
            size: 56,
            color: Theme.of(context).colorScheme.error,
          ),
          const SizedBox(height: 12),
          Text(
            'Channels could not be loaded',
            style: Theme.of(context).textTheme.titleMedium,
          ),
          const SizedBox(height: 8),
          Text(
            error.toString(),
            textAlign: TextAlign.center,
            style: Theme.of(context).textTheme.bodySmall,
          ),
          const SizedBox(height: 12),
          OutlinedButton.icon(
            onPressed: () => ref.read(channelsProvider.notifier).refresh(),
            icon: const Icon(Icons.refresh),
            label: const Text('Try again'),
          ),
        ],
      ),
    ),
  );

  void _handleMenu(String v, ChannelInfo c) async {
    if (v == 'open') {
      if (!context.mounted) return;
      unawaited(
        Navigator.push(
          context,
          MaterialPageRoute(
            builder: (_) =>
                ChannelChatScreen(channelId: c.id, channelName: c.name),
          ),
        ),
      );
    } else if (v == 'invite') {
      if (!context.mounted) return;
      await showDialog(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Text(c.name),
          content: SelectableText(c.inviteLink),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Close'),
            ),
          ],
        ),
      );
    } else if (v == 'leave') {
      try {
        await ref.read(channelsProvider.notifier).unsubscribe(c.id);
        if (mounted) {
          ScaffoldMessenger.of(
            context,
          ).showSnackBar(const SnackBar(content: Text('Left channel')));
        }
      } catch (e) {
        if (mounted) {
          ScaffoldMessenger.of(
            context,
          ).showSnackBar(SnackBar(content: Text(UxCopy.rustError(context, e))));
        }
      }
    } else if (v == 'delete') {
      final ok = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Delete channel?'),
          content: const Text(
            'Only owner can delete. This deactivates the channel.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: Text(AppLocalizations.of(context)!.cancel),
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
          await ref.read(channelsProvider.notifier).delete(c.id);
          if (mounted) {
            ScaffoldMessenger.of(
              context,
            ).showSnackBar(const SnackBar(content: Text('Channel deleted')));
          }
        } catch (e) {
          if (mounted) {
            ScaffoldMessenger.of(context).showSnackBar(
              SnackBar(content: Text(UxCopy.rustError(context, e))),
            );
          }
        }
      }
    }
  }

  void _showCreateDialog() {
    final nameCtrl = TextEditingController();
    final descCtrl = TextEditingController();
    bool isPublic = false;
    bool isBroadcast = false;
    showDialog(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setS) => AlertDialog(
          title: const Text('Create channel'),
          content: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                TextField(
                  controller: nameCtrl,
                  decoration: const InputDecoration(
                    labelText: 'Name *',
                    hintText: 'Tech News',
                  ),
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: descCtrl,
                  decoration: const InputDecoration(
                    labelText: 'Description',
                    hintText: 'Daily updates...',
                  ),
                ),
                const SizedBox(height: 12),
                SwitchListTile(
                  title: const Text('Public channel'),
                  subtitle: const Text('Anyone can discover & join'),
                  value: isPublic,
                  onChanged: (v) => setS(() => isPublic = v),
                ),
                SwitchListTile(
                  title: const Text('Broadcast mode'),
                  subtitle: const Text('Admin-only posting (like Telegram)'),
                  value: isBroadcast,
                  onChanged: (v) => setS(() => isBroadcast = v),
                ),
              ],
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: Text(AppLocalizations.of(context)!.cancel),
            ),
            FilledButton(
              onPressed: () async {
                final name = nameCtrl.text.trim();
                if (name.isEmpty) return;
                Navigator.pop(ctx);
                try {
                  final id = await ref
                      .read(channelsProvider.notifier)
                      .createChannel(
                        name,
                        description: descCtrl.text.trim().isEmpty
                            ? null
                            : descCtrl.text.trim(),
                        isPublic: isPublic,
                        isBroadcast: isBroadcast,
                      );
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text('Channel created: $id')),
                    );
                  }
                } catch (e) {
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text(UxCopy.rustError(context, e))),
                    );
                  }
                }
              },
              child: Text(AppLocalizations.of(context)!.create),
            ),
          ],
        ),
      ),
    );
  }

  void _showJoinDialog() {
    final ctrl = TextEditingController();
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Join channel'),
        content: TextField(
          controller: ctrl,
          decoration: const InputDecoration(
            hintText: 'Channel ID or ghost://channel?cid=...',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          FilledButton(
            onPressed: () async {
              var raw = ctrl.text.trim();
              if (raw.isEmpty) return;
              // parse invite link
              if (raw.contains('cid=')) {
                final uri = Uri.tryParse(raw);
                raw = uri?.queryParameters['cid'] ?? raw;
              }
              Navigator.pop(ctx);
              try {
                await ref.read(channelsProvider.notifier).subscribe(raw);
                if (mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('Subscribed to channel')),
                  );
                }
              } catch (e) {
                if (mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(content: Text(UxCopy.rustError(context, e))),
                  );
                }
              }
            },
            child: const Text('Join'),
          ),
        ],
      ),
    );
  }
}

class _PublicDiscover extends ConsumerStatefulWidget {
  @override
  ConsumerState<_PublicDiscover> createState() => _PublicDiscoverState();
}

class _PublicDiscoverState extends ConsumerState<_PublicDiscover> {
  List<ChannelInfo> _public = [];
  bool _loading = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final rust = ref.read(rustServiceProvider);
      final list = await rust.getPublicChannels(limit: 50);
      if (!mounted) return;
      setState(() {
        _public = list;
        _loading = false;
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _error = UxCopy.rustError(context, e);
        _loading = false;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_loading) {
      return const Expanded(child: Center(child: CircularProgressIndicator()));
    }
    if (_error != null) {
      return Expanded(
        child: Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  Icons.cloud_off_outlined,
                  size: 56,
                  color: Theme.of(context).colorScheme.error,
                ),
                const SizedBox(height: 12),
                const Text('Public channels could not be loaded'),
                const SizedBox(height: 8),
                Text(_error!, textAlign: TextAlign.center),
                const SizedBox(height: 12),
                OutlinedButton.icon(
                  onPressed: _load,
                  icon: const Icon(Icons.refresh),
                  label: const Text('Try again'),
                ),
              ],
            ),
          ),
        ),
      );
    }
    if (_public.isEmpty) {
      return Expanded(
        child: Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(
                Icons.public_off_outlined,
                size: 56,
                color: Theme.of(context).colorScheme.onSurfaceVariant,
              ),
              const SizedBox(height: 12),
              const Text('No public channels to discover yet'),
            ],
          ),
        ),
      );
    }
    return Expanded(
      child: ListView.builder(
        itemCount: _public.length,
        itemBuilder: (_, i) {
          final c = _public[i];
          return ListTile(
            leading: const CircleAvatar(child: Icon(Icons.public)),
            title: Text(c.name),
            subtitle: Text('${c.subscriberCount} subscribers'),
            trailing: FilledButton.tonal(
              onPressed: () async {
                try {
                  await ref.read(channelsProvider.notifier).subscribe(c.id);
                  if (context.mounted) {
                    ScaffoldMessenger.of(
                      context,
                    ).showSnackBar(const SnackBar(content: Text('Subscribed')));
                  }
                } catch (e) {
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text(UxCopy.rustError(context, e))),
                    );
                  }
                }
              },
              child: const Text('Join'),
            ),
          );
        },
      ),
    );
  }
}
