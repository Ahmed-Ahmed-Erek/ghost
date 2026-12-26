// lib/screens/calls/calls_history_screen.dart
// Signal/WhatsApp parity: recent call log drained from the Rust outbox
// plus locally observed signaling events.
import 'dart:convert';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust;
import 'call_screen.dart';

class CallLogEntry {
  final String peerId;
  final String type;
  final int timestamp;
  final String raw;
  const CallLogEntry(
      {required this.peerId,
      required this.type,
      required this.timestamp,
      required this.raw});
}

class CallsHistoryScreen extends ConsumerStatefulWidget {
  const CallsHistoryScreen({super.key});

  @override
  ConsumerState<CallsHistoryScreen> createState() =>
      _CallsHistoryScreenState();
}

class _CallsHistoryScreenState extends ConsumerState<CallsHistoryScreen> {
  List<CallLogEntry> _calls = [];
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _loading = true);
    try {
      final msgs = await rust.getCallSignalingMessages();
      final entries = <CallLogEntry>[];
      for (final m in msgs) {
        try {
          final j = jsonDecode(m) as Map<String, dynamic>;
          entries.add(CallLogEntry(
            peerId: (j['peerId'] ?? j['peer'] ?? 'unknown').toString(),
            type: (j['type'] ?? 'call').toString(),
            timestamp: (j['timestamp'] is int)
                ? j['timestamp'] as int
                : DateTime.now().millisecondsSinceEpoch,
            raw: m,
          ));
        } catch (_) {
          entries.add(CallLogEntry(
              peerId: 'unknown',
              type: 'call',
              timestamp: DateTime.now().millisecondsSinceEpoch,
              raw: m));
        }
      }
      entries.sort((a, b) => b.timestamp.compareTo(a.timestamp));
      if (mounted) setState(() => _calls = entries);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text('Load failed: $e')));
      }
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  IconData _iconFor(String type) {
    final t = type.toLowerCase();
    if (t.contains('video')) return Icons.videocam;
    if (t.contains('miss')) return Icons.call_missed;
    if (t.contains('reject') || t.contains('decline')) {
      return Icons.call_end;
    }
    return Icons.call;
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Calls'),
        actions: [
          IconButton(
              icon: const Icon(Icons.refresh),
              tooltip: 'Refresh',
              onPressed: _load),
        ],
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : RefreshIndicator(
              onRefresh: () async => _load(),
              child: _calls.isEmpty
                  ? ListView(
                      children: const [
                        SizedBox(height: 80),
                        Center(child: Text('No calls yet')),
                      ],
                    )
                  : ListView.builder(
                      itemCount: _calls.length,
                      itemBuilder: (_, i) {
                        final c = _calls[i];
                        final dt =
                            DateTime.fromMillisecondsSinceEpoch(c.timestamp)
                                .toLocal();
                        return ListTile(
                          leading: CircleAvatar(
                              child: Icon(_iconFor(c.type), size: 20)),
                          title: Text(
                              c.peerId.length > 24
                                  ? '${c.peerId.substring(0, 12)}…'
                                  : c.peerId,
                              style:
                                  const TextStyle(fontFamily: 'monospace')),
                          subtitle: Text(
                              '${c.type} • ${dt.toString().substring(0, 16)}'),
                          trailing: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              IconButton(
                                icon: const Icon(Icons.phone),
                                tooltip: 'Voice call back',
                                onPressed: () => Navigator.push(
                                    context,
                                    MaterialPageRoute(
                                        builder: (_) => CallScreen(
                                            peerId: c.peerId,
                                            peerName: c.peerId,
                                            isVideo: false,
                                            isIncoming: false))),
                              ),
                              IconButton(
                                icon: const Icon(Icons.videocam),
                                tooltip: 'Video call back',
                                onPressed: () => Navigator.push(
                                    context,
                                    MaterialPageRoute(
                                        builder: (_) => CallScreen(
                                            peerId: c.peerId,
                                            peerName: c.peerId,
                                            isVideo: true,
                                            isIncoming: false))),
                              ),
                            ],
                          ),
                        );
                      },
                    ),
            ),
    );
  }
}
