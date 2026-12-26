import 'dart:io';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path_provider/path_provider.dart';

class StorageScreen extends ConsumerStatefulWidget {
  const StorageScreen({super.key});

  @override
  ConsumerState<StorageScreen> createState() => _StorageScreenState();
}

class _StorageScreenState extends ConsumerState<StorageScreen> {
  int _dbBytes = -1;
  int _cacheBytes = -1;
  int _docsBytes = -1;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<int> _dirSize(Directory dir) async {
    int total = 0;
    try {
      await for (final e in dir.list(recursive: true, followLinks: false)) {
        try {
          if (e is File) total += await e.length();
        } catch (_) {
          final _ = null;
        }
      }
    } catch (_) {
      final _ = null;
    }
    return total;
  }

  Future<void> _load() async {
    try {
      final docs = await getApplicationDocumentsDirectory();
      final cache = await getApplicationCacheDirectory();
      // DB file
      int db = 0;
      try {
        final f = File('${docs.path}/ghost_sovereign.db');
        if (f.existsSync()) db = await f.length();
      } catch (_) {
        final _ = null;
      }
      final c = await _dirSize(cache);
      final d = await _dirSize(docs);
      if (mounted) setState(() { _dbBytes = db; _cacheBytes = c; _docsBytes = d; });
    } catch (_) {
      if (mounted) setState(() { _dbBytes = 0; _cacheBytes = 0; _docsBytes = 0; });
    }
  }

  String _fmt(int bytes) {
    if (bytes < 0) return '…';
    if (bytes < 1024) return '$bytes B';
    if (bytes < 1024 * 1024) return '${(bytes / 1024).toStringAsFixed(1)} KB';
    if (bytes < 1024 * 1024 * 1024) return '${(bytes / 1024 / 1024).toStringAsFixed(1)} MB';
    return '${(bytes / 1024 / 1024 / 1024).toStringAsFixed(2)} GB';
  }

  Future<void> _clearCache() async {
    try {
      final cache = await getApplicationCacheDirectory();
      await for (final e in cache.list()) {
        try {
          if (e is File) await e.delete();
          if (e is Directory) await e.delete(recursive: true);
        } catch (_) {
          final _ = null;
        }
      }
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Cache cleared')));
      await _load();
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Clear failed: $e')));
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Storage')),
      body: ListView(
        children: [
          ListTile(
            leading: const Icon(Icons.storage),
            title: const Text('Encrypted database'),
            subtitle: const Text('Messages, keys, groups (SQLCipher/encrypted at rest)'),
            trailing: Text(_fmt(_dbBytes), style: const TextStyle(fontFamily: 'monospace')),
          ),
          ListTile(
            leading: const Icon(Icons.folder),
            title: const Text('Documents (media)'),
            trailing: Text(_fmt(_docsBytes), style: const TextStyle(fontFamily: 'monospace')),
          ),
          ListTile(
            leading: const Icon(Icons.cached),
            title: const Text('Cache (link previews, thumbnails)'),
            trailing: Text(_fmt(_cacheBytes), style: const TextStyle(fontFamily: 'monospace')),
          ),
          const Divider(),
          Padding(
            padding: const EdgeInsets.all(16),
            child: FilledButton.tonalIcon(
              icon: const Icon(Icons.delete_outline),
              label: const Text('Clear cache'),
              onPressed: _clearCache,
            ),
          ),
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 16),
            child: Text(
              'Database is never cleared here — use Backup & Restore to export before reinstalling.',
              style: TextStyle(fontSize: 11, color: Colors.grey),
            ),
          ),
        ],
      ),
    );
  }
}
