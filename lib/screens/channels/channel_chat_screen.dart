import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/providers/channels_provider.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/widgets/message_bubble.dart';

class ChannelChatScreen extends ConsumerStatefulWidget {
  final String channelId;
  final String channelName;
  const ChannelChatScreen({
    super.key,
    required this.channelId,
    required this.channelName,
  });

  @override
  ConsumerState<ChannelChatScreen> createState() => _ChannelChatScreenState();
}

class _ChannelChatScreenState extends ConsumerState<ChannelChatScreen> {
  final _controller = TextEditingController();
  bool _isAdmin = false;
  bool _loadingRole = true;
  List<String> _members = [];

  @override
  void initState() {
    super.initState();
    _checkRole();
    _loadMembers();
  }

  Future<void> _checkRole() async {
    try {
      final rust = ref.read(rustServiceProvider);
      final myId = await rust.getMyPeerId();
      final members = await rust.getChannelMembers(widget.channelId);
      final my = members.where((m) => m.$1 == myId).toList();
      final role = my.isNotEmpty ? my.first.$3 : 'subscriber';
      if (mounted) {
        setState(() {
          _isAdmin = role == 'owner' || role == 'admin';
          _loadingRole = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loadingRole = false);
    }
  }

  Future<void> _loadMembers() async {
    try {
      final rust = ref.read(rustServiceProvider);
      final members = await rust.getChannelMembers(widget.channelId);
      if (mounted) setState(() => _members = members.map((e) => e.$1).toList());
    } catch (e) {
      final _ = e;
    }
  }

  void _send() async {
    final text = _controller.text.trim();
    if (text.isEmpty) return;
    _controller.clear();
    try {
      await ref.read(channelsProvider.notifier).send(widget.channelId, text);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Send failed: $e')));
      }
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final messages = ref.watch(messagesForChannelProvider(widget.channelId));
    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(widget.channelName),
            Text(
              '${_members.length} subscribers ${_isAdmin ? '• Admin' : '• Read-only'}',
              style: TextStyle(
                fontSize: 12,
                color: _isAdmin ? Colors.greenAccent : Colors.grey[400],
              ),
            ),
          ],
        ),
        actions: [
          IconButton(
            icon: const Icon(Icons.people),
            onPressed: _showMembers,
            tooltip: 'Members',
          ),
          PopupMenuButton<String>(
            onSelected: (v) async {
              if (v == 'invite') {
                final rust = ref.read(rustServiceProvider);
                final chans = await rust.getChannels();
                final ch = chans
                    .where((c) => c.id == widget.channelId)
                    .toList();
                final link = ch.isNotEmpty
                    ? ch.first.inviteLink
                    : 'ghost://channel?cid=${widget.channelId}';
                if (!context.mounted) return;
                await showDialog(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    title: const Text('Invite link'),
                    content: SelectableText(link),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.pop(ctx),
                        child: const Text('Close'),
                      ),
                    ],
                  ),
                );
              } else if (v == 'leave') {
                final ok = await showDialog<bool>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    title: const Text('Leave channel?'),
                    content: const Text('You will stop receiving broadcasts.'),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.pop(ctx, false),
                        child: Text(AppLocalizations.of(context)!.cancel),
                      ),
                      FilledButton(
                        onPressed: () => Navigator.pop(ctx, true),
                        child: const Text('Leave'),
                      ),
                    ],
                  ),
                );
                if (ok == true) {
                  try {
                    await ref
                        .read(channelsProvider.notifier)
                        .unsubscribe(widget.channelId);
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        const SnackBar(content: Text('Left channel')),
                      );
                      Navigator.pop(context);
                    }
                  } catch (e) {
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text('Leave failed: $e')),
                      );
                    }
                  }
                }
              }
            },
            itemBuilder: (_) => [
              const PopupMenuItem(value: 'invite', child: Text('Invite link')),
              const PopupMenuItem(
                value: 'leave',
                child: Text('Leave', style: TextStyle(color: Colors.red)),
              ),
            ],
          ),
        ],
      ),
      body: Column(
        children: [
          Expanded(
            child: messages.isEmpty
                ? const Center(
                    child: Text('No broadcasts yet — channel is silent.'),
                  )
                : ListView.builder(
                    reverse: true,
                    itemCount: messages.length,
                    itemBuilder: (_, i) => MessageBubble(message: messages[i]),
                  ),
          ),
          if (_loadingRole)
            const LinearProgressIndicator()
          else if (!_isAdmin)
            Container(
              width: double.infinity,
              color: Colors.amber.withValues(alpha: 0.15),
              padding: const EdgeInsets.all(12),
              child: const Row(
                children: [
                  Icon(Icons.visibility, size: 16, color: Colors.amber),
                  SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      'Read-only: only admins can broadcast to this channel.',
                      style: TextStyle(fontSize: 12, color: Colors.amber),
                    ),
                  ),
                ],
              ),
            )
          else
            _buildInputBar(),
        ],
      ),
    );
  }

  Widget _buildInputBar() {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
      color: Theme.of(context).colorScheme.surfaceContainerHighest,
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: _controller,
              maxLines: null,
              decoration: const InputDecoration.collapsed(
                hintText: 'Broadcast to channel',
              ),
              onSubmitted: (_) => _send(),
            ),
          ),
          IconButton(icon: const Icon(Icons.send), onPressed: _send),
        ],
      ),
    );
  }

  void _showMembers() {
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Subscribers (${_members.length})'),
        content: SizedBox(
          width: double.maxFinite,
          height: 300,
          child: ListView.builder(
            itemCount: _members.length,
            itemBuilder: (_, i) => ListTile(
              title: Text(
                _members[i].length > 16
                    ? '${_members[i].substring(0, 8)}…'
                    : _members[i],
              ),
              subtitle: Text(_members[i]),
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
  }
}
