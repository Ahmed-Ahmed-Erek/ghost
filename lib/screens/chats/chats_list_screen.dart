import 'dart:async';

import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../../providers/chat_provider.dart';
import '../../providers/contacts_provider.dart';
import '../../services/rust_service.dart';
import '../../models/message.dart';
import 'chat_screen.dart';
import '../contacts/add_contact_screen.dart';
import '../search/search_screen.dart';
import '../groups/groups_list_screen.dart';
import '../chats/broadcast_lists_screen.dart';
import '../calls/calls_history_screen.dart';
import '../../utils/app_utils.dart';

class ChatsListScreen extends ConsumerStatefulWidget {
  const ChatsListScreen({super.key});

  @override
  ConsumerState<ChatsListScreen> createState() => _ChatsListScreenState();
}

class _ChatsListScreenState extends ConsumerState<ChatsListScreen> {
  final _searchController = TextEditingController();
  bool _showArchived = false;
  String _filter = 'all'; // all, unread, groups, work/friends/family
  String _folderFilter = 'all';

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final contacts = ref.watch(contactsProvider);
    final chatState = ref.watch(chatProvider);
    final rustService = ref.watch(rustServiceProvider);

    final filteredContacts = contacts.where((c) {
      final peerId = c.peerId;
      final isArchived = rustService.isArchived(peerId);
      if (!_showArchived && isArchived) return false;
      if (_showArchived && !isArchived) return false;
      if (_filter == 'unread' && rustService.unreadCount(peerId) == 0) {
        return false;
      }
      if (_folderFilter != 'all' &&
          rustService.folderFor(peerId) != _folderFilter) {
        return false;
      }
      // groups filter handled via groups list separately; for contacts list show all
      final q = _searchController.text.toLowerCase();
      if (q.isNotEmpty &&
          !c.displayName.toLowerCase().contains(q) &&
          !peerId.toLowerCase().contains(q) &&
          !(c.displayName.toLowerCase().contains(q))) {
        return false;
      }
      return true;
    }).toList();

    // sort: pinned first, then by last message timestamp desc
    filteredContacts.sort((a, b) {
      final aPinned = rustService.isPinned(a.peerId) ? 0 : 1;
      final bPinned = rustService.isPinned(b.peerId) ? 0 : 1;
      if (aPinned != bPinned) return aPinned.compareTo(bPinned);
      final aLast =
          chatState.where((m) => m.conversationId == a.peerId).isNotEmpty
          ? chatState.where((m) => m.conversationId == a.peerId).last.timestamp
          : 0;
      final bLast =
          chatState.where((m) => m.conversationId == b.peerId).isNotEmpty
          ? chatState.where((m) => m.conversationId == b.peerId).last.timestamp
          : 0;
      return bLast.compareTo(aLast);
    });

    return Scaffold(
      appBar: AppBar(
        title: const Text(
          'Ghost Sovereign',
          style: TextStyle(fontWeight: FontWeight.bold),
        ),
        actions: [
          IconButton(
            icon: const Icon(Icons.search),
            tooltip: 'Global search',
            onPressed: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const SearchScreen()),
            ),
          ),
          IconButton(
            icon: const Icon(Icons.group),
            tooltip: 'Groups',
            onPressed: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const GroupsListScreen()),
            ),
          ),
          IconButton(
            icon: const Icon(Icons.call),
            tooltip: 'Call history',
            onPressed: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const CallsHistoryScreen()),
            ),
          ),
          PopupMenuButton<String>(
            tooltip: 'More',
            onSelected: (v) {
              if (v == 'broadcast') {
                Navigator.push(
                  context,
                  MaterialPageRoute(
                    builder: (_) => const BroadcastListsScreen(),
                  ),
                );
              }
            },
            itemBuilder: (_) => const [
              PopupMenuItem(value: 'broadcast', child: Text('Broadcast lists')),
            ],
          ),
        ],
        bottom: PreferredSize(
          preferredSize: const Size.fromHeight(88),
          child: Column(
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                child: TextField(
                  controller: _searchController,
                  decoration: InputDecoration(
                    hintText: 'Search conversations...',
                    prefixIcon: const Icon(Icons.search),
                    suffixIcon: _searchController.text.isNotEmpty
                        ? IconButton(
                            icon: const Icon(Icons.clear),
                            onPressed: () =>
                                setState(() => _searchController.clear()),
                          )
                        : null,
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(12),
                    ),
                    isDense: true,
                  ),
                  onChanged: (_) => setState(() {}),
                ),
              ),
              SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                child: Row(
                  children: [
                    ChoiceChip(
                      label: const Text('All'),
                      selected: _filter == 'all' && _folderFilter == 'all',
                      onSelected: (_) => setState(() {
                        _filter = 'all';
                        _folderFilter = 'all';
                      }),
                    ),
                    const SizedBox(width: 6),
                    ChoiceChip(
                      label: const Text('Unread'),
                      selected: _filter == 'unread',
                      onSelected: (_) => setState(() => _filter = 'unread'),
                    ),
                    const SizedBox(width: 6),
                    ChoiceChip(
                      label: const Text('Work'),
                      selected: _folderFilter == 'work',
                      onSelected: (_) => setState(
                        () => _folderFilter = _folderFilter == 'work'
                            ? 'all'
                            : 'work',
                      ),
                    ),
                    ChoiceChip(
                      label: const Text('Friends'),
                      selected: _folderFilter == 'friends',
                      onSelected: (_) => setState(
                        () => _folderFilter = _folderFilter == 'friends'
                            ? 'all'
                            : 'friends',
                      ),
                    ),
                    ChoiceChip(
                      label: const Text('Family'),
                      selected: _folderFilter == 'family',
                      onSelected: (_) => setState(
                        () => _folderFilter = _folderFilter == 'family'
                            ? 'all'
                            : 'family',
                      ),
                    ),
                    const SizedBox(width: 6),
                    FilterChip(
                      label: Text(_showArchived ? 'Archived' : 'Active'),
                      selected: _showArchived,
                      onSelected: (v) => setState(() => _showArchived = v),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
      body: filteredContacts.isEmpty
          ? _emptyState(context)
          : ListView.builder(
              itemCount: filteredContacts.length,
              itemBuilder: (context, index) {
                final c = filteredContacts[index];
                final lastMsgs = chatState
                    .where((m) => m.conversationId == c.peerId)
                    .toList();
                final last = lastMsgs.isNotEmpty ? lastMsgs.last : null;
                final unread = rustService.unreadCount(c.peerId);
                final isPinned = rustService.isPinned(c.peerId);
                final isMuted = rustService.isMuted(c.peerId);
                final isArchived = rustService.isArchived(c.peerId);
                return Dismissible(
                  key: ValueKey(c.peerId),
                  background: Container(
                    color: Colors.blueGrey,
                    alignment: Alignment.centerLeft,
                    padding: const EdgeInsets.only(left: 16),
                    child: Icon(isArchived ? Icons.unarchive : Icons.archive),
                  ),
                  secondaryBackground: Container(
                    color: Colors.orange,
                    alignment: Alignment.centerRight,
                    padding: const EdgeInsets.only(right: 16),
                    child: const Icon(Icons.push_pin),
                  ),
                  confirmDismiss: (dir) async {
                    if (dir == DismissDirection.startToEnd) {
                      await rustService.toggleArchive(c.peerId);
                      setState(() {});
                    } else {
                      await rustService.togglePin(c.peerId);
                      setState(() {});
                    }

                    return false;
                  },
                  child: ListTile(
                    leading: Stack(
                      children: [
                        CircleAvatar(
                          backgroundColor: Theme.of(
                            context,
                          ).colorScheme.primary,
                          child: Text(
                            c.displayName.isNotEmpty
                                ? c.displayName[0].toUpperCase()
                                : '?',
                          ),
                        ),
                        if (c.isOnline)
                          Positioned(
                            right: 0,
                            bottom: 0,
                            child: Container(
                              width: 12,
                              height: 12,
                              decoration: BoxDecoration(
                                color: Colors.green,
                                shape: BoxShape.circle,
                                border: Border.all(
                                  color: Colors.white,
                                  width: 2,
                                ),
                              ),
                            ),
                          ),
                      ],
                    ),
                    title: Row(
                      children: [
                        if (isPinned)
                          const Padding(
                            padding: EdgeInsets.only(right: 4),
                            child: Icon(
                              Icons.push_pin,
                              size: 14,
                              color: Colors.orange,
                            ),
                          ),
                        if (isMuted)
                          const Padding(
                            padding: EdgeInsets.only(right: 4),
                            child: Icon(
                              Icons.volume_off,
                              size: 14,
                              color: Colors.grey,
                            ),
                          ),
                        Expanded(
                          child: Text(
                            c.displayName,
                            style: TextStyle(
                              fontWeight: unread > 0
                                  ? FontWeight.bold
                                  : FontWeight.normal,
                            ),
                          ),
                        ),
                      ],
                    ),
                    subtitle: last != null
                        ? Text(
                            last.textContent ?? '[${last.mediaType.name}]',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          )
                        : null,
                    trailing: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      crossAxisAlignment: CrossAxisAlignment.end,
                      children: [
                        if (last != null)
                          Text(
                            formatTimestamp(last.timestamp),
                            style: const TextStyle(fontSize: 12),
                          ),
                        const SizedBox(height: 4),
                        Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (isMuted)
                              const Icon(
                                Icons.notifications_off,
                                size: 14,
                                color: Colors.grey,
                              ),
                            if (unread > 0)
                              Container(
                                margin: const EdgeInsets.only(left: 6),
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 6,
                                  vertical: 2,
                                ),
                                decoration: BoxDecoration(
                                  color: isMuted
                                      ? Colors.grey
                                      : Theme.of(context).colorScheme.primary,
                                  borderRadius: BorderRadius.circular(10),
                                ),
                                child: Text(
                                  '$unread',
                                  style: const TextStyle(
                                    color: Colors.white,
                                    fontSize: 11,
                                  ),
                                ),
                              ),
                            if (last != null && last.isMine)
                              Padding(
                                padding: const EdgeInsets.only(left: 4),
                                child: Icon(
                                  last.status == MessageStatus.seen
                                      ? Icons.done_all
                                      : last.status == MessageStatus.delivered
                                      ? Icons.done_all
                                      : last.status == MessageStatus.sent
                                      ? Icons.check
                                      : Icons.access_time,
                                  size: 14,
                                  color: last.status == MessageStatus.seen
                                      ? Colors.blue
                                      : Colors.grey,
                                ),
                              ),
                          ],
                        ),
                      ],
                    ),
                    onTap: () async {
                      try {
                        await ref
                            .read(chatProvider.notifier)
                            .markConversationRead(c.peerId);
                      } catch (error) {
                        if (context.mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(
                              content: Text('Could not mark conversation read: $error'),
                            ),
                          );
                        }
                        return;
                      }
                      if (!context.mounted) return;
                      setState(() {});
                      Navigator.push(
                        context,
                        MaterialPageRoute(
                          builder: (_) => ChatScreen(
                            peerId: c.peerId,
                            peerName: c.displayName,
                          ),
                        ),
                      );
                    },
                    onLongPress: () => _showContextMenu(
                      context,
                      c.peerId,
                      isPinned,
                      isMuted,
                      isArchived,
                    ),
                  ),
                );
              },
            ),
      floatingActionButton: FloatingActionButton(
        onPressed: () => Navigator.push(
          context,
          MaterialPageRoute(builder: (_) => const AddContactScreen()),
        ),
        child: const Icon(Icons.add_comment),
      ),
    );
  }

  Widget _emptyState(BuildContext context) => Center(
    child: Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(
            _showArchived ? Icons.archive_outlined : Icons.forum_outlined,
            size: 64,
            color: Theme.of(context).colorScheme.onSurfaceVariant,
          ),
          const SizedBox(height: 16),
          Text(
            _showArchived
                ? 'No archived conversations'
                : 'No conversations yet',
            style: Theme.of(context).textTheme.titleLarge,
            textAlign: TextAlign.center,
          ),
          const SizedBox(height: 8),
          Text(
            _showArchived
                ? 'Archived chats will appear here.'
                : 'Add a contact to start a private conversation.',
            textAlign: TextAlign.center,
            style: Theme.of(context).textTheme.bodyMedium?.copyWith(
              color: Theme.of(context).colorScheme.onSurfaceVariant,
            ),
          ),
          if (!_showArchived) ...[
            const SizedBox(height: 16),
            FilledButton.icon(
              onPressed: () => Navigator.push(
                context,
                MaterialPageRoute(builder: (_) => const AddContactScreen()),
              ),
              icon: const Icon(Icons.person_add_alt_1),
              label: Text(AppLocalizations.of(context)!.contactAddTitle),
            ),
          ],
        ],
      ),
    ),
  );

  void _showContextMenu(
    BuildContext context,
    String peerId,
    bool isPinned,
    bool isMuted,
    bool isArchived,
  ) {
    final rustService = ref.read(rustServiceProvider);
    final curFolder = rustService.folderFor(peerId);
    showModalBottomSheet(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            ListTile(
              leading: Icon(
                isPinned ? Icons.push_pin_outlined : Icons.push_pin,
              ),
              title: Text(isPinned ? 'Unpin' : 'Pin'),
              onTap: () async {
                await rustService.togglePin(peerId);
                if (!context.mounted) return;
                setState(() {});
                Navigator.pop(ctx);
              },
            ),
            ListTile(
              leading: Icon(
                isMuted ? Icons.notifications_active : Icons.notifications_off,
              ),
              title: Text(isMuted ? 'Unmute' : 'Mute'),
              onTap: () async {
                await rustService.toggleMute(peerId);
                if (!context.mounted) return;
                setState(() {});
                Navigator.pop(ctx);
              },
            ),
            ListTile(
              leading: Icon(isArchived ? Icons.unarchive : Icons.archive),
              title: Text(isArchived ? 'Unarchive' : 'Archive'),
              onTap: () async {
                await rustService.toggleArchive(peerId);
                if (!context.mounted) return;
                setState(() {});
                Navigator.pop(ctx);
              },
            ),
            PopupMenuButton<String>(
              onSelected: (String f) async {
                await rustService.setFolder(peerId, f);
                if (!context.mounted) return;
                setState(() {});
                Navigator.pop(ctx);
              },
              itemBuilder: (_) => const [
                PopupMenuItem<String>(value: 'all', child: Text('Folder: All')),
                PopupMenuItem<String>(value: 'work', child: Text('Work')),
                PopupMenuItem<String>(value: 'friends', child: Text('Friends')),
                PopupMenuItem<String>(value: 'family', child: Text('Family')),
              ],
              child: ListTile(
                leading: const Icon(Icons.folder),
                title: Text('Folder: $curFolder'),
                trailing: const Icon(Icons.arrow_drop_down),
              ),
            ),
            ListTile(
              leading: const Icon(Icons.search),
              title: Text(AppLocalizations.of(context)!.searchConversation),
              onTap: () {
                Navigator.pop(ctx);
                Navigator.push(
                  context,
                  MaterialPageRoute(
                    builder: (_) => _InChatSearch(peerId: peerId),
                  ),
                );
              },
            ),
            ListTile(
              leading: const Icon(Icons.block, color: Colors.red),
              title: Text(
                AppLocalizations.of(context)!.blockUser,
                style: TextStyle(color: Colors.red),
              ),
              onTap: () async {
                Navigator.pop(ctx);
                try {
                  await rustService.blockUser(peerId);
                  if (context.mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(
                        content: Text(
                          AppLocalizations.of(context)!.userBlocked,
                        ),
                      ),
                    );
                  }
                } catch (e) {
                  if (context.mounted) {
                    ScaffoldMessenger.of(
                      context,
                    ).showSnackBar(SnackBar(content: Text('Block failed: $e')));
                  }
                }
              },
            ),
          ],
        ),
      ),
    );
  }
}

class _InChatSearch extends ConsumerWidget {
  final String peerId;
  const _InChatSearch({required this.peerId});
  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final controller = TextEditingController();
    return Scaffold(
      appBar: AppBar(title: const Text('Search in chat')),
      body: StatefulBuilder(
        builder: (ctx, setS) {
          final q = controller.text;
          final res = q.isEmpty
              ? const <ChatMessage>[]
              : ref.watch(
                  searchInConversationProvider((
                    conversationId: peerId,
                    query: q,
                  )),
                );
          return Column(
            children: [
              Padding(
                padding: const EdgeInsets.all(12),
                child: TextField(
                  controller: controller,
                  decoration: const InputDecoration(
                    hintText: 'Type to search...',
                  ),
                  onChanged: (_) => setS(() {}),
                ),
              ),
              Expanded(
                child: res.isEmpty
                    ? Center(
                        child: Text(
                          AppLocalizations.of(context)!.noSearchResults,
                        ),
                      )
                    : ListView.builder(
                        itemCount: res.length,
                        itemBuilder: (_, i) {
                          final item = res[i];
                          final text = item.textContentOrEmpty;
                          final conversation = item.conversationId;
                          return ListTile(
                            title: Text(text),
                            subtitle: Text(conversation),
                          );
                        },
                      ),
              ),
            ],
          );
        },
      ),
    );
  }
}
