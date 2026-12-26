import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/pinned_messages_service.dart';
import 'package:ghost_sovereign/models/message.dart';
import 'package:ghost_sovereign/services/rust_service.dart'
    show rustServiceProvider;

class PinnedMessagesScreen extends ConsumerStatefulWidget {
  final String conversationId;
  final String peerName;

  const PinnedMessagesScreen({
    super.key,
    required this.conversationId,
    required this.peerName,
  });

  @override
  ConsumerState<PinnedMessagesScreen> createState() =>
      _PinnedMessagesScreenState();
}

class _PinnedMessagesScreenState extends ConsumerState<PinnedMessagesScreen> {
  @override
  Widget build(BuildContext context) {
    final pinnedAsync = ref.watch(
      pinnedMessagesProvider(widget.conversationId),
    );

    return Scaffold(
      appBar: AppBar(
        title: Text('Pinned in ${widget.peerName}'),
        actions: [
          IconButton(
            icon: const Icon(Icons.push_pin),
            onPressed: _showPinMessageDialog,
            tooltip: 'Pin a message',
          ),
        ],
      ),
      body: pinnedAsync.when(
        data: (pinnedMessages) {
          if (pinnedMessages.isEmpty) {
            return _buildEmptyState();
          }
          return ListView.builder(
            padding: const EdgeInsets.all(16),
            itemCount: pinnedMessages.length,
            itemBuilder: (context, index) {
              final pinned = pinnedMessages[index];
              return _buildPinnedMessageTile(pinned);
            },
          );
        },
        loading: () => const Center(child: CircularProgressIndicator()),
        error: (e, _) => _buildErrorState(e.toString()),
      ),
    );
  }

  Widget _buildPinnedMessageTile(PinnedMessage pinned) {
    return FutureBuilder<ChatMessage?>(
      future: _getMessage(pinned.messageId),
      builder: (context, snapshot) {
        if (!snapshot.hasData || snapshot.data == null) {
          return Card(
            margin: const EdgeInsets.only(bottom: 12),
            child: ListTile(
              leading: const Icon(Icons.push_pin, color: Colors.orange),
              title: Text('Message ${pinned.messageId.substring(0, 8)}...'),
              subtitle: Text('Pinned ${_formatDate(pinned.pinnedAt)}'),
              trailing: _buildPinnedActions(pinned),
            ),
          );
        }

        final message = snapshot.data!;
        return Card(
          margin: const EdgeInsets.only(bottom: 12),
          color: Theme.of(
            context,
          ).colorScheme.primaryContainer.withValues(alpha: 0.1),
          child: InkWell(
            onTap: () => _openMessageContext(message),
            borderRadius: BorderRadius.circular(12),
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Icon(
                        Icons.push_pin,
                        size: 18,
                        color: Theme.of(context).colorScheme.primary,
                      ),
                      const SizedBox(width: 8),
                      Text(
                        'Pinned ${_formatDate(pinned.pinnedAt)}',
                        style: Theme.of(context).textTheme.bodySmall?.copyWith(
                          color: Theme.of(context).colorScheme.primary,
                          fontWeight: FontWeight.w500,
                        ),
                      ),
                      if (pinned.expiresAt != null) ...[
                        const Spacer(),
                        Icon(Icons.schedule, size: 14, color: Colors.orange),
                        const SizedBox(width: 4),
                        Text(
                          'Expires ${_formatDate(pinned.expiresAt!)}',
                          style: Theme.of(
                            context,
                          ).textTheme.bodySmall?.copyWith(color: Colors.orange),
                        ),
                      ],
                    ],
                  ),
                  const SizedBox(height: 8),
                  _buildMessagePreview(message),
                  const SizedBox(height: 8),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: [_buildPinnedActions(pinned)],
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildMessagePreview(ChatMessage message) {
    if (message.textContent != null && message.textContent!.isNotEmpty) {
      return Text(
        message.textContent!,
        maxLines: 3,
        overflow: TextOverflow.ellipsis,
        style: Theme.of(context).textTheme.bodyMedium,
      );
    }
    return Row(
      children: [
        Icon(_getMediaIcon(message.mediaType), size: 20),
        const SizedBox(width: 8),
        Text(
          message.mediaName ?? _getMediaTypeLabel(message.mediaType),
          style: Theme.of(context).textTheme.bodyMedium,
        ),
      ],
    );
  }

  Widget _buildPinnedActions(PinnedMessage pinned) {
    return PopupMenuButton<String>(
      icon: const Icon(Icons.more_vert, size: 20),
      onSelected: (value) => _handleAction(value, pinned),
      itemBuilder: (context) => [
        const PopupMenuItem(
          value: 'open',
          child: ListTile(
            leading: Icon(Icons.open_in_new),
            title: Text('Open in chat'),
            contentPadding: EdgeInsets.zero,
          ),
        ),
        const PopupMenuItem(
          value: 'extend',
          child: ListTile(
            leading: Icon(Icons.schedule),
            title: Text('Extend expiry'),
            contentPadding: EdgeInsets.zero,
          ),
        ),
        const PopupMenuItem(
          value: 'unpin',
          child: ListTile(
            leading: Icon(Icons.push_pin_outlined, color: Colors.red),
            title: Text('Unpin', style: TextStyle(color: Colors.red)),
            contentPadding: EdgeInsets.zero,
          ),
        ),
      ],
    );
  }

  Future<void> _handleAction(String action, PinnedMessage pinned) async {
    switch (action) {
      case 'open':
        final message = await _getMessage(pinned.messageId);
        if (message != null) _openMessageContext(message);
        break;
      case 'extend':
        _showExtendExpiryDialog(pinned);
        break;
      case 'unpin':
        await ref
            .read(
              pinnedMessagesNotifierProvider(widget.conversationId).notifier,
            )
            .unpinMessage(pinned.messageId);
        if (mounted) {
          ScaffoldMessenger.of(
            context,
          ).showSnackBar(const SnackBar(content: Text('Message unpinned')));
        }
        break;
    }
  }

  void _showExtendExpiryDialog(PinnedMessage pinned) {
    DateTime? selectedDate;
    var shouldUpdateExpiry = false;
    showDialog<DateTime?>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Extend pin expiry'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            ListTile(
              title: const Text('24 hours'),
              onTap: () => Navigator.pop(
                context,
                DateTime.now().add(const Duration(hours: 24)),
              ),
            ),
            ListTile(
              title: const Text('7 days'),
              onTap: () => Navigator.pop(
                context,
                DateTime.now().add(const Duration(days: 7)),
              ),
            ),
            ListTile(
              title: const Text('30 days'),
              onTap: () => Navigator.pop(
                context,
                DateTime.now().add(const Duration(days: 30)),
              ),
            ),
            ListTile(
              title: const Text('Never expire'),
              onTap: () {
                shouldUpdateExpiry = true;
                Navigator.pop(context, null);
              },
            ),
            const Divider(),
            ListTile(
              leading: const Icon(Icons.calendar_today),
              title: const Text('Custom date'),
              onTap: () async {
                final date = await showDatePicker(
                  context: context,
                  initialDate:
                      selectedDate ??
                      DateTime.now().add(const Duration(days: 7)),
                  firstDate: DateTime.now(),
                  lastDate: DateTime.now().add(const Duration(days: 365)),
                );
                if (!context.mounted) return;
                if (date != null && mounted) {
                  shouldUpdateExpiry = true;
                  Navigator.pop(context, date);
                }
              },
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
        ],
      ),
    ).then((expiresAt) {
      if (shouldUpdateExpiry && mounted) {
        ref
            .read(
              pinnedMessagesNotifierProvider(widget.conversationId).notifier,
            )
            .pinMessage(messageId: pinned.messageId, expiresAt: expiresAt);
      }
    });
  }

  void _showPinMessageDialog() {
    // This would typically show a message picker
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text('Long-press a message in chat to pin it')),
    );
  }

  void _openMessageContext(ChatMessage message) {
    Navigator.pushNamed(
      context,
      '/chat',
      arguments: {
        'peerId': message.conversationId,
        'highlightMessageId': message.id,
      },
    );
  }

  Future<ChatMessage?> _getMessage(String messageId) async {
    try {
      return await ref.read(rustServiceProvider).getMessage(messageId);
    } catch (_) {
      return null;
    }
  }

  IconData _getMediaIcon(MediaType type) {
    switch (type) {
      case MediaType.image:
        return Icons.image;
      case MediaType.video:
        return Icons.videocam;
      case MediaType.voice:
        return Icons.mic;
      case MediaType.file:
        return Icons.insert_drive_file;
      case MediaType.location:
        return Icons.location_on;
      case MediaType.contact:
        return Icons.contact_page;
      case MediaType.sticker:
        return Icons.sticky_note_2;
      case MediaType.gif:
        return Icons.gif;
      default:
        return Icons.attach_file;
    }
  }

  String _getMediaTypeLabel(MediaType type) {
    switch (type) {
      case MediaType.image:
        return 'Photo';
      case MediaType.video:
        return 'Video';
      case MediaType.voice:
        return 'Voice message';
      case MediaType.file:
        return 'File';
      case MediaType.location:
        return 'Location';
      case MediaType.contact:
        return 'Contact';
      case MediaType.sticker:
        return 'Sticker';
      case MediaType.gif:
        return 'GIF';
      default:
        return 'Media';
    }
  }

  String _formatDate(DateTime date) {
    final now = DateTime.now();
    final diff = now.difference(date);
    if (diff.inDays == 0) {
      if (diff.inHours == 0) return '${diff.inMinutes}m ago';
      return '${diff.inHours}h ago';
    }
    if (diff.inDays == 1) return 'Yesterday';
    if (diff.inDays < 7) return '${diff.inDays}d ago';
    return '${date.day}/${date.month}/${date.year}';
  }

  Widget _buildEmptyState() {
    return Center(
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(Icons.push_pin_outlined, size: 80, color: Colors.grey[400]),
          const SizedBox(height: 16),
          Text(
            'No pinned messages',
            style: Theme.of(
              context,
            ).textTheme.headlineSmall?.copyWith(color: Colors.grey),
          ),
          const SizedBox(height: 8),
          Text(
            'Long-press a message in chat to pin it',
            style: Theme.of(
              context,
            ).textTheme.bodyMedium?.copyWith(color: Colors.grey),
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
          Icon(Icons.error_outline, size: 80, color: Colors.red[400]),
          const SizedBox(height: 16),
          Text(
            'Error loading pinned messages',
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
}
