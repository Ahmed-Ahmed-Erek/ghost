// lib/screens/settings/blocked_users_screen.dart
// Signal-parity blocked list with unblock.
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../../services/rust_service.dart';

class BlockedUsersScreen extends ConsumerStatefulWidget {
  const BlockedUsersScreen({super.key});

  @override
  ConsumerState<BlockedUsersScreen> createState() =>
      _BlockedUsersScreenState();
}

class _BlockedUsersScreenState extends ConsumerState<BlockedUsersScreen> {
  List<(String, String?, int)> _blocked = [];
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _loading = true);
    try {
      final rows = await ref.read(rustServiceProvider).getBlockedUsers();
      if (mounted) setState(() => _blocked = rows);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('Load failed: $e')));
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _unblock(String peerId) async {
    try {
      await ref.read(rustServiceProvider).unblockUser(peerId);
      await _load();
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(const SnackBar(content: Text('User unblocked')));
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('Unblock failed: $e')));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Blocked users')),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : RefreshIndicator(
              onRefresh: () async => _load(),
              child: _blocked.isEmpty
                  ? ListView(
                      children: const [
                        SizedBox(height: 80),
                        Center(child: Text('No blocked users')),
                      ],
                    )
                  : ListView.builder(
                      itemCount: _blocked.length,
                      itemBuilder: (_, i) {
                        final e = _blocked[i];
                        final peerId = e.$1;
                        final name = (e.$2?.isNotEmpty == true)
                            ? e.$2!
                            : (peerId.length > 20
                                ? '${peerId.substring(0, 12)}…'
                                : peerId);
                        return ListTile(
                          leading: const CircleAvatar(
                              child: Icon(Icons.block, size: 20)),
                          title: Text(name),
                          subtitle: Text(peerId,
                              style: const TextStyle(
                                  fontSize: 11, fontFamily: 'monospace')),
                          trailing: TextButton(
                            onPressed: () => _unblock(peerId),
                            child: const Text('Unblock'),
                          ),
                        );
                      },
                    ),
            ),
    );
  }
}
