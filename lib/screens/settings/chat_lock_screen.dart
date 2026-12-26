// lib/screens/settings/chat_lock_screen.dart
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart'
    show rustServiceProvider;
import 'package:ghost_sovereign/src/rust/api.dart' as rust;

class ChatLockScreen extends ConsumerStatefulWidget {
  const ChatLockScreen({super.key});

  @override
  ConsumerState<ChatLockScreen> createState() => _ChatLockScreenState();
}

class _ChatLockScreenState extends ConsumerState<ChatLockScreen> {
  final Map<String, (bool, bool)> _chatLocks = {};
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _loadChatLocks();
  }

  Future<void> _loadChatLocks() async {
    setState(() => _loading = true);
    try {
      final conversations = await rust.getConversationsWithState();
      final locks = <String, (bool, bool)>{};
      for (final conv in conversations) {
        try {
          final settings = await ref
              .read(rustServiceProvider)
              .getConversationChatLock(conv.$1);
          locks[conv.$1] = (settings.$1, settings.$2);
        } catch (_) {
          locks[conv.$1] = (false, true);
        }
      }
      if (mounted) {
        setState(() {
          _chatLocks.addAll(locks);
          _loading = false;
        });
      }
    } catch (e) {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Chat Lock'),
        actions: [
          IconButton(
            icon: const Icon(Icons.lock_outline),
            onPressed: () => _showGlobalChatLockSettings(),
            tooltip: 'Global Chat Lock Settings',
          ),
        ],
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : _chatLocks.isEmpty
              ? _buildEmptyState()
              : ListView.builder(
                  padding: const EdgeInsets.all(16),
                  itemCount: _chatLocks.length,
                  itemBuilder: (context, index) {
                    final entry = _chatLocks.entries.elementAt(index);
                    final conversationId = entry.key;
                    final (enabled, biometric) = entry.value;
                    return _buildChatLockTile(
                        conversationId, enabled, biometric);
                  },
                ),
    );
  }

  Widget _buildEmptyState() {
    return Center(
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(Icons.lock_outline, size: 80, color: Colors.grey[400]),
          const SizedBox(height: 16),
          Text(
            'No chats locked yet',
            style: Theme.of(context)
                .textTheme
                .headlineSmall
                ?.copyWith(color: Colors.grey),
          ),
          const SizedBox(height: 8),
          Text(
            'Lock individual conversations with biometric authentication',
            style: Theme.of(context)
                .textTheme
                .bodyMedium
                ?.copyWith(color: Colors.grey),
            textAlign: TextAlign.center,
          ),
        ],
      ),
    );
  }

  Widget _buildChatLockTile(
      String conversationId, bool enabled, bool biometric) {
    return FutureBuilder<List<dynamic>>(
      future: rust.getConversationsWithState(),
      builder: (context, snapshot) {
        String peerName = conversationId;
        String? lastMessage;
        if (snapshot.hasData) {
          for (final conv in snapshot.data!) {
            if (conv.$1 == conversationId) {
              peerName = conv.$2 is String ? conv.$2 as String : conversationId;
              lastMessage = conv.$3 is String ? conv.$3 as String : null;
              break;
            }
          }
        }

        return Card(
          margin: const EdgeInsets.only(bottom: 12),
          child: ListTile(
            leading: CircleAvatar(
              backgroundColor: enabled
                  ? Colors.green
                  : Theme.of(context).colorScheme.surfaceContainerHighest,
              child: Icon(
                enabled ? Icons.lock_rounded : Icons.lock_open_rounded,
                color: enabled ? Colors.white : Colors.grey,
              ),
            ),
            title: Text(peerName),
            subtitle: Text(
              lastMessage ?? 'No messages yet',
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.bodySmall,
            ),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (enabled && biometric)
                  const Icon(Icons.fingerprint, size: 18, color: Colors.green),
                const SizedBox(width: 8),
                Switch(
                  value: enabled,
                  onChanged: (v) => _toggleChatLock(conversationId, v),
                ),
              ],
            ),
            onTap: () =>
                _showChatLockOptions(conversationId, enabled, biometric),
          ),
        );
      },
    );
  }

  Future<void> _toggleChatLock(String conversationId, bool enabled) async {
    if (!enabled) {
      // Just disable
      await ref
          .read(rustServiceProvider)
          .setConversationChatLock(conversationId, false, true);
      if (!mounted) return;
      setState(() {
        _chatLocks[conversationId] = (false, true);
      });
      return;
    }

    // Enable - show biometric option
    final biometric = await _showBiometricChoice();
    if (biometric == null) return;

    await ref
        .read(rustServiceProvider)
        .setConversationChatLock(conversationId, true, biometric);
    if (!mounted) return;
    setState(() {
      _chatLocks[conversationId] = (true, biometric);
    });
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
          content: Text(
              'Chat ${biometric ? 'locked with biometric' : 'locked (PIN only)'}')),
    );
  }

  Future<bool?> _showBiometricChoice() async {
    return await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Lock this chat?'),
        content: const Text('Require biometric to open this chat.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('PIN Only'),
          ),
          ElevatedButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Use Biometric'),
          ),
        ],
      ),
    );
  }

  Future<void> _showChatLockOptions(
      String conversationId, bool enabled, bool biometric) async {
    await showModalBottomSheet(
      context: context,
      builder: (context) => Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          ListTile(
            leading: Icon(enabled ? Icons.lock_open : Icons.lock,
                color: enabled ? Colors.red : Colors.green),
            title: Text(enabled ? 'Unlock Chat' : 'Lock Chat'),
            subtitle: Text(enabled
                ? 'Remove biometric requirement'
                : 'Enable biometric lock'),
            onTap: () async {
              Navigator.pop(context);
              if (enabled) {
                await ref
                    .read(rustServiceProvider)
                    .setConversationChatLock(conversationId, false, true);
                if (!mounted) return;
                setState(() => _chatLocks[conversationId] = (false, true));
              } else {
                final choice = await _showBiometricChoice();
                if (choice == null || !mounted) return;
                await ref
                    .read(rustServiceProvider)
                    .setConversationChatLock(conversationId, true, choice);
                if (mounted) {
                  setState(() => _chatLocks[conversationId] = (true, choice));
                }
              }
            },
          ),
          if (enabled) ...[
            const Divider(),
            ListTile(
              leading: Icon(biometric ? Icons.fingerprint : Icons.pin,
                  color: biometric ? Colors.green : Colors.grey),
              title: Text(
                  biometric ? 'Switch to PIN Only' : 'Switch to Biometric'),
              onTap: () async {
                Navigator.pop(context);
                final newBiometric = !biometric;
                await ref.read(rustServiceProvider).setConversationChatLock(
                    conversationId, true, newBiometric);
                if (!context.mounted) return;
                setState(
                    () => _chatLocks[conversationId] = (true, newBiometric));
                ScaffoldMessenger.of(context).showSnackBar(
                  SnackBar(
                      content: Text(newBiometric
                          ? 'Switched to Biometric'
                          : 'Switched to PIN Only')),
                );
              },
            ),
          ],
        ],
      ),
    );
  }

  Future<void> _showGlobalChatLockSettings() async {
    await showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Global Chat Lock Settings'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Configure default behavior for new chat locks.',
              style: TextStyle(fontSize: 13),
            ),
            const SizedBox(height: 16),
            SwitchListTile(
              title: const Text('Default to Biometric'),
              subtitle: const Text('New locked chats use biometric by default'),
              value: true,
              onChanged: (v) {},
            ),
            SwitchListTile(
              title: const Text('Auto-lock on App Background'),
              subtitle:
                  const Text('Lock all chats when app goes to background'),
              value: true,
              onChanged: (v) {},
            ),
            SwitchListTile(
              title: const Text('Show Content in Notifications'),
              subtitle: const Text('Show message preview for locked chats'),
              value: false,
              onChanged: (v) {},
            ),
          ],
        ),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('Close')),
        ],
      ),
    );
  }
}
