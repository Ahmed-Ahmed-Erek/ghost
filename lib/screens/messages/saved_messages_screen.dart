import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/saved_messages_service.dart';
import 'package:ghost_sovereign/models/message.dart';
import 'package:ghost_sovereign/services/rust_service.dart'
    show rustServiceProvider;

class SavedMessagesScreen extends ConsumerStatefulWidget {
  const SavedMessagesScreen({super.key});

  @override
  ConsumerState<SavedMessagesScreen> createState() =>
      _SavedMessagesScreenState();
}

class _SavedMessagesScreenState extends ConsumerState<SavedMessagesScreen> {
  String? _selectedFolderId;
  final TextEditingController _searchController = TextEditingController();
  String _searchQuery = '';

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final foldersAsync = ref.watch(savedMessagesFoldersProvider);
    final messagesAsync = ref.watch(savedMessagesProvider(_selectedFolderId));

    return Scaffold(
      appBar: AppBar(
        title: const Text('Saved Messages'),
        actions: [
          IconButton(
            icon: const Icon(Icons.create_new_folder),
            onPressed: _showCreateFolderDialog,
            tooltip: 'Create folder',
          ),
          IconButton(
            icon: const Icon(Icons.filter_list),
            onPressed: _showFolderSelector,
            tooltip: 'Filter by folder',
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
                hintText: 'Search saved messages...',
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
          // Folder tabs
          foldersAsync.when(
            data: (folders) => SizedBox(
              height: 50,
              child: ListView(
                scrollDirection: Axis.horizontal,
                padding: const EdgeInsets.symmetric(horizontal: 16),
                children: [
                  _buildFolderChip(
                    null,
                    'All',
                    Icons.inbox,
                    folders.isEmpty ? true : _selectedFolderId == null,
                  ),
                  ...folders.map(
                    (folder) => _buildFolderChip(
                      folder.folderId,
                      folder.name,
                      _getFolderIcon(folder.icon),
                      _selectedFolderId == folder.folderId,
                    ),
                  ),
                ],
              ),
            ),
            loading: () => const SizedBox(
              height: 50,
              child: Center(child: CircularProgressIndicator()),
            ),
            error: (_, __) => const SizedBox.shrink(),
          ),
          const Divider(height: 1),
          // Messages list
          Expanded(
            child: messagesAsync.when(
              data: (messages) {
                if (messages.isEmpty) {
                  return _buildEmptyState();
                }
                final filteredMessages = _searchQuery.isEmpty
                    ? messages
                    : messages
                          .where(
                            (m) => m.messageId.toLowerCase().contains(
                              _searchQuery.toLowerCase(),
                            ),
                          )
                          .toList();

                if (filteredMessages.isEmpty) {
                  return _buildNoResultsState();
                }

                return ListView.builder(
                  padding: const EdgeInsets.all(16),
                  itemCount: filteredMessages.length,
                  itemBuilder: (context, index) {
                    final item = filteredMessages[index];
                    return _buildSavedMessageItem(item);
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

  Widget _buildFolderChip(
    String? folderId,
    String name,
    IconData icon,
    bool isSelected,
  ) {
    return Padding(
      padding: const EdgeInsets.only(right: 8),
      child: FilterChip(
        avatar: Icon(icon, size: 18, color: isSelected ? Colors.white : null),
        label: Text(name),
        selected: isSelected,
        onSelected: (_) {
          setState(() => _selectedFolderId = folderId);
        },
        selectedColor: Theme.of(context).colorScheme.primaryContainer,
      ),
    );
  }

  Widget _buildSavedMessageItem(SavedMessageItem item) {
    return FutureBuilder<ChatMessage?>(
      future: _getMessage(item.messageId),
      builder: (context, snapshot) {
        if (!snapshot.hasData || snapshot.data == null) {
          return Card(
            margin: const EdgeInsets.only(bottom: 12),
            child: ListTile(
              leading: const Icon(Icons.bookmark, color: Colors.grey),
              title: Text('Message ${item.messageId.substring(0, 8)}...'),
              subtitle: Text('Saved ${_formatDate(item.savedAt)}'),
              trailing: _buildItemActions(item),
            ),
          );
        }

        final message = snapshot.data!;
        return Card(
          margin: const EdgeInsets.only(bottom: 12),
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
                        Icons.bookmark,
                        size: 16,
                        color: Theme.of(context).colorScheme.primary,
                      ),
                      const SizedBox(width: 8),
                      Text(
                        'Saved ${_formatDate(item.savedAt)}',
                        style: Theme.of(
                          context,
                        ).textTheme.bodySmall?.copyWith(color: Colors.grey),
                      ),
                      if (item.folderId != null) ...[
                        const Spacer(),
                        _buildFolderBadge(item.folderId!),
                      ],
                    ],
                  ),
                  const SizedBox(height: 8),
                  _buildMessagePreview(message),
                  if (item.notes != null && item.notes!.isNotEmpty) ...[
                    const SizedBox(height: 8),
                    Container(
                      padding: const EdgeInsets.all(8),
                      decoration: BoxDecoration(
                        color: Theme.of(
                          context,
                        ).colorScheme.surfaceContainerHighest,
                        borderRadius: BorderRadius.circular(8),
                      ),
                      child: Row(
                        children: [
                          const Icon(Icons.note_alt, size: 16),
                          const SizedBox(width: 8),
                          Expanded(child: Text(item.notes!)),
                        ],
                      ),
                    ),
                  ],
                  const SizedBox(height: 8),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: [_buildItemActions(item)],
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

  Widget _buildFolderBadge(String folderId) {
    return FutureBuilder<List<SavedMessageFolder>>(
      future: ref.read(savedMessagesServiceProvider).getFolders(),
      builder: (context, snapshot) {
        if (!snapshot.hasData) return const SizedBox.shrink();
        final folder = snapshot.data!.firstWhere(
          (f) => f.folderId == folderId,
          orElse: () => SavedMessageFolder(
            folderId: '',
            name: '',
            createdAt: DateTime.now(),
            updatedAt: DateTime.now(),
            isDefault: false,
          ),
        );
        if (folder.folderId.isEmpty) return const SizedBox.shrink();
        return Container(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
          decoration: BoxDecoration(
            color: folder.color != null
                ? Color(int.parse(folder.color!.replaceFirst('#', '0xFF')))
                : Theme.of(context).colorScheme.primaryContainer,
            borderRadius: BorderRadius.circular(12),
          ),
          child: Text(
            folder.name,
            style: Theme.of(context).textTheme.labelSmall?.copyWith(
              color: folder.color != null
                  ? Colors.white
                  : Theme.of(context).colorScheme.onPrimaryContainer,
            ),
          ),
        );
      },
    );
  }

  Widget _buildItemActions(SavedMessageItem item) {
    return PopupMenuButton<String>(
      icon: const Icon(Icons.more_vert, size: 20),
      onSelected: (value) => _handleAction(value, item),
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
          value: 'move',
          child: ListTile(
            leading: Icon(Icons.drive_file_move),
            title: Text('Move to folder'),
            contentPadding: EdgeInsets.zero,
          ),
        ),
        const PopupMenuItem(
          value: 'notes',
          child: ListTile(
            leading: Icon(Icons.edit_note),
            title: Text('Edit notes'),
            contentPadding: EdgeInsets.zero,
          ),
        ),
        const PopupMenuItem(
          value: 'unsave',
          child: ListTile(
            leading: Icon(Icons.bookmark_remove, color: Colors.red),
            title: Text('Remove', style: TextStyle(color: Colors.red)),
            contentPadding: EdgeInsets.zero,
          ),
        ),
      ],
    );
  }

  Future<void> _handleAction(String action, SavedMessageItem item) async {
    switch (action) {
      case 'open':
        final message = await _getMessage(item.messageId);
        if (message != null) _openMessageContext(message);
        break;
      case 'move':
        _showMoveToFolderDialog(item);
        break;
      case 'notes':
        _showEditNotesDialog(item);
        break;
      case 'unsave':
        await ref
            .read(savedMessagesNotifierProvider.notifier)
            .unsaveMessage(item.messageId);
        break;
    }
  }

  void _showMoveToFolderDialog(SavedMessageItem item) {
    showDialog(
      context: context,
      builder: (context) => FutureBuilder<List<SavedMessageFolder>>(
        future: ref.read(savedMessagesServiceProvider).getFolders(),
        builder: (context, snapshot) {
          if (!snapshot.hasData) {
            return const Center(child: CircularProgressIndicator());
          }
          return AlertDialog(
            title: const Text('Move to folder'),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                ListTile(
                  leading: const Icon(Icons.inbox),
                  title: const Text('All (no folder)'),
                  onTap: () {
                    ref
                        .read(savedMessagesNotifierProvider.notifier)
                        .saveMessage(messageId: item.messageId, folderId: null);
                    Navigator.pop(context);
                  },
                ),
                ...snapshot.data!.map(
                  (folder) => ListTile(
                    leading: Icon(_getFolderIcon(folder.icon)),
                    title: Text(folder.name),
                    onTap: () {
                      ref
                          .read(savedMessagesNotifierProvider.notifier)
                          .saveMessage(
                            messageId: item.messageId,
                            folderId: folder.folderId,
                          );
                      Navigator.pop(context);
                    },
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }

  void _showEditNotesDialog(SavedMessageItem item) {
    final controller = TextEditingController(text: item.notes ?? '');
    showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Edit notes'),
        content: TextField(
          controller: controller,
          maxLines: 3,
          decoration: const InputDecoration(hintText: 'Add notes...'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          ElevatedButton(
            onPressed: () async {
              await ref
                  .read(savedMessagesNotifierProvider.notifier)
                  .saveMessage(
                    messageId: item.messageId,
                    notes: controller.text,
                  );
              if (!context.mounted) return;
              Navigator.pop(context);
            },
            child: Text(AppLocalizations.of(context)!.save),
          ),
        ],
      ),
    );
  }

  void _showCreateFolderDialog() {
    final nameController = TextEditingController();
    String? selectedIcon;
    String? selectedColor;
    final icons = ['folder', 'star', 'label', 'bookmark', 'favorite', 'flag'];
    final colors = [
      '#2196F3',
      '#4CAF50',
      '#FF9800',
      '#E91E63',
      '#9C27B0',
      '#00BCD4',
    ];

    showDialog(
      context: context,
      builder: (context) => StatefulBuilder(
        builder: (context, setState) => AlertDialog(
          title: const Text('Create folder'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextField(
                controller: nameController,
                decoration: const InputDecoration(labelText: 'Folder name'),
                autofocus: true,
              ),
              const SizedBox(height: 16),
              const Text('Icon'),
              Wrap(
                spacing: 8,
                children: icons
                    .map(
                      (icon) => ChoiceChip(
                        label: Icon(_getFolderIcon(icon)),
                        selected: selectedIcon == icon,
                        onSelected: (selected) => setState(
                          () => selectedIcon = selected ? icon : null,
                        ),
                      ),
                    )
                    .toList(),
              ),
              const SizedBox(height: 16),
              const Text('Color'),
              Wrap(
                spacing: 8,
                children: colors
                    .map(
                      (color) => ChoiceChip(
                        label: Container(
                          width: 24,
                          height: 24,
                          color: Color(
                            int.parse(color.replaceFirst('#', '0xFF')),
                          ),
                        ),
                        selected: selectedColor == color,
                        onSelected: (selected) => setState(
                          () => selectedColor = selected ? color : null,
                        ),
                      ),
                    )
                    .toList(),
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: Text(AppLocalizations.of(context)!.cancel),
            ),
            ElevatedButton(
              onPressed: () async {
                if (nameController.text.trim().isNotEmpty) {
                  await ref
                      .read(savedMessagesServiceProvider)
                      .createFolder(
                        name: nameController.text.trim(),
                        icon: selectedIcon,
                        color: selectedColor,
                      );
                  if (!context.mounted) return;
                  Navigator.pop(context);
                }
              },
              child: Text(AppLocalizations.of(context)!.create),
            ),
          ],
        ),
      ),
    );
  }

  void _showFolderSelector() {
    showModalBottomSheet(
      context: context,
      builder: (context) => FutureBuilder<List<SavedMessageFolder>>(
        future: ref.read(savedMessagesServiceProvider).getFolders(),
        builder: (context, snapshot) {
          if (!snapshot.hasData) {
            return const Center(child: CircularProgressIndicator());
          }
          return Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              ListTile(
                leading: const Icon(Icons.inbox),
                title: const Text('All messages'),
                selected: _selectedFolderId == null,
                onTap: () {
                  setState(() => _selectedFolderId = null);
                  Navigator.pop(context);
                },
              ),
              ...snapshot.data!.map(
                (folder) => ListTile(
                  leading: Icon(_getFolderIcon(folder.icon)),
                  title: Text(folder.name),
                  selected: _selectedFolderId == folder.folderId,
                  onTap: () {
                    setState(() => _selectedFolderId = folder.folderId);
                    Navigator.pop(context);
                  },
                ),
              ),
            ],
          );
        },
      ),
    );
  }

  void _openMessageContext(ChatMessage message) {
    // Navigate to the chat screen with the message highlighted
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

  IconData _getFolderIcon(String? iconName) {
    switch (iconName) {
      case 'star':
        return Icons.star;
      case 'label':
        return Icons.label;
      case 'bookmark':
        return Icons.bookmark;
      case 'favorite':
        return Icons.favorite;
      case 'flag':
        return Icons.flag;
      default:
        return Icons.folder;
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
          Icon(Icons.bookmark_border, size: 80, color: Colors.grey[400]),
          const SizedBox(height: 16),
          Text(
            'No saved messages yet',
            style: Theme.of(
              context,
            ).textTheme.headlineSmall?.copyWith(color: Colors.grey),
          ),
          const SizedBox(height: 8),
          Text(
            'Long-press any message to save it',
            style: Theme.of(
              context,
            ).textTheme.bodyMedium?.copyWith(color: Colors.grey),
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
            'No results for "$_searchQuery"',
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
            'Error loading saved messages',
            style: Theme.of(context).textTheme.headlineSmall,
          ),
          const SizedBox(height: 8),
          Text(
            error,
            style: Theme.of(
              context,
            ).textTheme.bodyMedium?.copyWith(color: Colors.grey),
          ),
          const SizedBox(height: 16),
          ElevatedButton(
            onPressed: () =>
                ref.invalidate(savedMessagesProvider(_selectedFolderId)),
            child: const Text('Retry'),
          ),
        ],
      ),
    );
  }
}
