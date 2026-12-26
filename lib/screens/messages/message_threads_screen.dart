import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/message_threads_service.dart';
import 'package:ghost_sovereign/providers/chat_provider.dart';
import 'package:ghost_sovereign/models/message.dart';
import 'package:ghost_sovereign/widgets/message_bubble.dart';
import 'package:ghost_sovereign/services/rust_service.dart'
    show rustServiceProvider;

class MessageThreadsScreen extends ConsumerStatefulWidget {
  final String conversationId;

  const MessageThreadsScreen({super.key, required this.conversationId});

  @override
  ConsumerState<MessageThreadsScreen> createState() =>
      _MessageThreadsScreenState();
}

class _MessageThreadsScreenState extends ConsumerState<MessageThreadsScreen> {
  final TextEditingController _searchController = TextEditingController();
  String _searchQuery = '';

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final threadsAsync = ref.watch(
      threadsForConversationProvider(widget.conversationId),
    );

    return Scaffold(
      appBar: AppBar(
        title: const Text('Message Threads'),
        actions: [
          IconButton(
            icon: const Icon(Icons.add),
            onPressed: _showCreateThreadDialog,
            tooltip: 'Create thread from message',
          ),
        ],
      ),
      body: Column(
        children: [
          // Search bar
          Padding(
            padding: const EdgeInsets.all(16),
            child: TextField(
              controller: _searchController,
              decoration: InputDecoration(
                hintText: 'Search threads...',
                prefixIcon: const Icon(Icons.search),
                suffixIcon: _searchQuery.isNotEmpty
                    ? IconButton(
                        icon: const Icon(Icons.clear),
                        onPressed: () {
                          _searchController.clear();
                          setState(() => _searchQuery = '');
                        },
                      )
                    : null,
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(12),
                ),
              ),
              onChanged: (value) => setState(() => _searchQuery = value),
            ),
          ),
          // Threads list
          Expanded(
            child: threadsAsync.when(
              data: (threads) {
                if (threads.isEmpty) {
                  return _buildEmptyState();
                }
                final filteredThreads = _searchQuery.isEmpty
                    ? threads
                    : threads
                          .where(
                            (t) =>
                                (t.title?.toLowerCase().contains(
                                      _searchQuery.toLowerCase(),
                                    ) ??
                                    false) ||
                                t.rootMessageId.toLowerCase().contains(
                                  _searchQuery.toLowerCase(),
                                ),
                          )
                          .toList();

                if (filteredThreads.isEmpty) {
                  return _buildNoResultsState();
                }

                return ListView.builder(
                  padding: const EdgeInsets.all(16),
                  itemCount: filteredThreads.length,
                  itemBuilder: (context, index) {
                    final thread = filteredThreads[index];
                    return _buildThreadTile(thread);
                  },
                );
              },
              loading: () => const Center(child: CircularProgressIndicator()),
              error: (e, _) => _buildErrorState(e.toString()),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildThreadTile(MessageThread thread) {
    return Card(
      margin: const EdgeInsets.only(bottom: 12),
      child: InkWell(
        onTap: () => _openThread(thread),
        borderRadius: BorderRadius.circular(12),
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  CircleAvatar(
                    backgroundColor: Theme.of(
                      context,
                    ).colorScheme.primaryContainer,
                    radius: 20,
                    child: Icon(
                      Icons.forum,
                      color: Theme.of(context).colorScheme.onPrimaryContainer,
                      size: 20,
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          thread.title ?? 'Thread',
                          style: Theme.of(context).textTheme.titleMedium
                              ?.copyWith(fontWeight: FontWeight.w600),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                        const SizedBox(height: 4),
                        Text(
                          '${thread.participantCount} participants • ${_formatRelativeTime(thread.lastActivityAt)}',
                          style: Theme.of(
                            context,
                          ).textTheme.bodySmall?.copyWith(color: Colors.grey),
                        ),
                      ],
                    ),
                  ),
                  if (thread.isArchived)
                    Chip(
                      label: const Text('Archived'),
                      backgroundColor: Colors.grey[300],
                    ),
                ],
              ),
              const SizedBox(height: 12),
              // Preview of root message
              FutureBuilder<ChatMessage?>(
                future: _getMessage(thread.rootMessageId),
                builder: (context, snapshot) {
                  if (!snapshot.hasData || snapshot.data == null) {
                    return const SizedBox.shrink();
                  }
                  final message = snapshot.data!;
                  return Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: Theme.of(
                        context,
                      ).colorScheme.surfaceContainerHighest,
                      borderRadius: BorderRadius.circular(8),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            CircleAvatar(
                              radius: 14,
                              backgroundColor: Theme.of(
                                context,
                              ).colorScheme.primaryContainer,
                              child: Text(
                                message.senderId.isNotEmpty
                                    ? message.senderId[0]
                                    : '?',
                                style: TextStyle(
                                  fontSize: 10,
                                  color: Theme.of(
                                    context,
                                  ).colorScheme.onPrimaryContainer,
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            Text(
                              message.senderId,
                              style: Theme.of(context).textTheme.labelSmall,
                            ),
                            const Spacer(),
                            Text(
                              _formatRelativeTime(
                                DateTime.fromMillisecondsSinceEpoch(
                                  message.timestamp,
                                ),
                              ),
                              style: Theme.of(context).textTheme.labelSmall
                                  ?.copyWith(color: Colors.grey),
                            ),
                          ],
                        ),
                        const SizedBox(height: 4),
                        Text(
                          message.textContent ?? _getMediaPreview(message),
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: Theme.of(context).textTheme.bodySmall,
                        ),
                      ],
                    ),
                  );
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildEmptyState() {
    return Center(
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(Icons.forum_outlined, size: 80, color: Colors.grey[400]),
          const SizedBox(height: 16),
          Text(
            'No threads yet',
            style: Theme.of(
              context,
            ).textTheme.headlineSmall?.copyWith(color: Colors.grey),
          ),
          const SizedBox(height: 8),
          Text(
            'Long-press a message to create a thread',
            style: Theme.of(
              context,
            ).textTheme.bodyMedium?.copyWith(color: Colors.grey),
          ),
          const SizedBox(height: 16),
          ElevatedButton.icon(
            onPressed: _showCreateThreadDialog,
            icon: const Icon(Icons.add),
            label: const Text('Create thread'),
          ),
        ],
      ),
    );
  }

  Widget _buildNoResultsState() {
    return Center(
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(Icons.search_off, size: 80, color: Colors.grey[400]),
          const SizedBox(height: 16),
          Text(
            'No threads match "$_searchQuery"',
            style: Theme.of(
              context,
            ).textTheme.headlineSmall?.copyWith(color: Colors.grey),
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
            'Error loading threads',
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

  void _showCreateThreadDialog() {
    // This would typically be opened from a message context menu
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text('Long-press a message to create a thread')),
    );
  }

  void _openThread(MessageThread thread) {
    Navigator.push(
      context,
      MaterialPageRoute(
        builder: (context) => ThreadDetailScreen(
          threadId: thread.threadId,
          conversationId: widget.conversationId,
          threadTitle: thread.title ?? 'Thread',
        ),
      ),
    );
  }

  String _formatRelativeTime(DateTime date) {
    final difference = DateTime.now().difference(date);
    if (difference.isNegative || difference.inSeconds < 60) {
      return 'just now';
    }
    if (difference.inMinutes < 60) {
      return '${difference.inMinutes}m ago';
    }
    if (difference.inHours < 24) {
      return '${difference.inHours}h ago';
    }
    if (difference.inDays < 7) {
      return '${difference.inDays}d ago';
    }
    return '${date.month}/${date.day}/${date.year}';
  }

  Future<ChatMessage?> _getMessage(String messageId) async {
    try {
      return await ref.read(rustServiceProvider).getMessage(messageId);
    } catch (_) {
      return null;
    }
  }

  String _getMediaPreview(ChatMessage message) {
    return '[${_getMediaTypeLabel(message.mediaType)}]';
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
}

class ThreadDetailScreen extends ConsumerStatefulWidget {
  final String threadId;
  final String conversationId;
  final String threadTitle;

  const ThreadDetailScreen({
    super.key,
    required this.threadId,
    required this.conversationId,
    required this.threadTitle,
  });

  @override
  ConsumerState<ThreadDetailScreen> createState() => _ThreadDetailScreenState();
}

class _ThreadDetailScreenState extends ConsumerState<ThreadDetailScreen> {
  final TextEditingController _replyController = TextEditingController();
  bool _isLoading = false;

  @override
  void dispose() {
    _replyController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final messagesAsync = ref.watch(threadMessagesProvider(widget.threadId));

    return Scaffold(
      appBar: AppBar(
        title: Text(widget.threadTitle),
        actions: [
          PopupMenuButton<String>(
            onSelected: _handleThreadAction,
            itemBuilder: (context) => [
              const PopupMenuItem(
                value: 'archive',
                child: Text('Archive thread'),
              ),
              const PopupMenuItem(
                value: 'rename',
                child: Text('Rename thread'),
              ),
            ],
          ),
        ],
      ),
      body: Column(
        children: [
          // Thread messages
          Expanded(
            child: messagesAsync.when(
              data: (messages) {
                if (messages.isEmpty) {
                  return const Center(
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Icon(
                          Icons.forum_outlined,
                          size: 64,
                          color: Colors.grey,
                        ),
                        SizedBox(height: 16),
                        Text('No messages in this thread yet'),
                      ],
                    ),
                  );
                }
                return ListView.builder(
                  padding: const EdgeInsets.all(16),
                  reverse: true,
                  itemCount: messages.length,
                  itemBuilder: (context, index) {
                    final msg = messages[index];
                    return _buildThreadMessage(msg);
                  },
                );
              },
              loading: () => const Center(child: CircularProgressIndicator()),
              error: (e, _) => Center(child: Text('Error: $e')),
            ),
          ),
          // Reply input
          _buildReplyInput(),
        ],
      ),
    );
  }

  Widget _buildThreadMessage(ThreadMessage msg) {
    return FutureBuilder<ChatMessage?>(
      future: _getMessage(msg.messageId),
      builder: (context, snapshot) {
        if (!snapshot.hasData || snapshot.data == null) {
          return ListTile(
            title: Text('Message ${msg.messageId.substring(0, 8)}'),
            subtitle: Text('Sequence: ${msg.sequenceNumber}'),
          );
        }
        final message = snapshot.data!;
        return MessageBubble(message: message);
      },
    );
  }

  Widget _buildReplyInput() {
    return Container(
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(
        color: Theme.of(context).colorScheme.surface,
        border: Border(top: BorderSide(color: Colors.grey[300]!)),
      ),
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: _replyController,
              decoration: InputDecoration(
                hintText: 'Reply to thread...',
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(24),
                ),
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: 16,
                  vertical: 8,
                ),
              ),
              maxLines: null,
              textInputAction: TextInputAction.send,
              onSubmitted: (_) => _sendReply(),
            ),
          ),
          const SizedBox(width: 8),
          IconButton(
            icon: const Icon(Icons.send),
            onPressed: _isLoading ? null : _sendReply,
            color: Theme.of(context).colorScheme.primary,
          ),
        ],
      ),
    );
  }

  Future<void> _sendReply() async {
    final text = _replyController.text.trim();
    if (text.isEmpty || _isLoading) return;

    setState(() => _isLoading = true);
    try {
      await ref
          .read(chatProvider.notifier)
          .sendMessage(
            widget.conversationId,
            text,
            replyTo: widget
                .threadId, // This would need to be handled in chat provider
          );
      _replyController.clear();
      await ref
          .read(messageThreadsServiceProvider)
          .addMessageToThread(
            threadId: widget.threadId,
            messageId: '', // Would need the actual message ID from the send
          );
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Error: $e')));
      }
    } finally {
      if (mounted) setState(() => _isLoading = false);
    }
  }

  void _handleThreadAction(String action) {
    switch (action) {
      case 'archive':
        _archiveThread();
        break;
      case 'rename':
        _renameThread();
        break;
    }
  }

  void _archiveThread() {
    showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Archive thread'),
        content: const Text(
          'Archived threads are hidden but not deleted. Continue?',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          ElevatedButton(
            onPressed: () async {
              await ref
                  .read(messageThreadsServiceProvider)
                  .archiveThread(widget.threadId);
              if (!context.mounted || !mounted) return;
              Navigator.pop(context);
              Navigator.pop(this.context); // Go back to threads list
            },
            child: const Text('Archive'),
          ),
        ],
      ),
    );
  }

  void _renameThread() {
    final controller = TextEditingController(text: widget.threadTitle);
    showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Rename thread'),
        content: TextField(
          controller: controller,
          decoration: const InputDecoration(labelText: 'Thread title'),
          autofocus: true,
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          ElevatedButton(
            onPressed: () {
              // Would need a rename API
              Navigator.pop(context);
            },
            child: Text(AppLocalizations.of(context)!.save),
          ),
        ],
      ),
    );
  }

  Future<ChatMessage?> _getMessage(String messageId) async {
    try {
      return await ref.read(rustServiceProvider).getMessage(messageId);
    } catch (_) {
      return null;
    }
  }
}
