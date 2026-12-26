import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../../providers/chat_provider.dart';
import '../../services/rust_service.dart';
import '../chats/chat_screen.dart';

class SearchScreen extends ConsumerStatefulWidget {
  const SearchScreen({super.key});

  @override
  ConsumerState<SearchScreen> createState() => _SearchScreenState();
}

class _SearchScreenState extends ConsumerState<SearchScreen> {
  final _controller = TextEditingController();
  List<(String, String, String, int, String)> _ftsResults = [];
  bool _isSearchingFts = false;

  Future<void> _doFtsSearch(String query) async {
    if (query.trim().isEmpty) {
      setState(() => _ftsResults = []);
      return;
    }
    setState(() => _isSearchingFts = true);
    try {
      final rust = ref.read(rustServiceProvider);
      final results = await rust.searchMessagesFts(query, limit: 20);
      if (mounted) setState(() => _ftsResults = results);
    } catch (_) {
      if (mounted) setState(() => _ftsResults = []);
    } finally {
      if (mounted) setState(() => _isSearchingFts = false);
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final query = _controller.text;
    final inMemoryResults = ref.watch(searchMessagesProvider(query));
    final showFts = _ftsResults.isNotEmpty;
    return Scaffold(
      appBar: AppBar(
        title: TextField(
          controller: _controller,
          autofocus: true,
          decoration: const InputDecoration(
            hintText: 'Search messages...',
            border: InputBorder.none,
          ),
          onChanged: (v) {
            setState(() {});
            _doFtsSearch(v);
          },
          onSubmitted: _doFtsSearch,
        ),
        actions: [
          if (_isSearchingFts)
            const Padding(
              padding: EdgeInsets.all(12),
              child: SizedBox(
                width: 16,
                height: 16,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            ),
          IconButton(
            icon: const Icon(Icons.search),
            onPressed: () => _doFtsSearch(query),
          ),
        ],
      ),
      body: query.isEmpty
          ? const Center(child: Text('Type to search — FTS + in-memory'))
          : showFts
          ? ListView.builder(
              itemCount: _ftsResults.length,
              itemBuilder: (_, i) {
                final r = _ftsResults[i];
                // r: (messageId, conversationId, senderId, timestamp, snippet)
                return ListTile(
                  title: Text(
                    r.$5.isNotEmpty ? r.$5 : r.$1,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                  subtitle: Text(
                    '${r.$2} • ${DateTime.fromMillisecondsSinceEpoch(r.$4).toLocal().toString().substring(0, 16)}',
                  ),
                  leading: const Icon(Icons.text_snippet),
                  onTap: () => Navigator.push(
                    context,
                    MaterialPageRoute(builder: (_) => ChatScreen(peerId: r.$2)),
                  ),
                );
              },
            )
          : inMemoryResults.isEmpty
          ? Center(child: Text(AppLocalizations.of(context)!.noSearchResults))
          : ListView.builder(
              itemCount: inMemoryResults.length,
              itemBuilder: (_, i) => ListTile(
                title: Text(inMemoryResults[i].textContentOrEmpty),
                subtitle: Text(inMemoryResults[i].conversationId),
                onTap: () => Navigator.push(
                  context,
                  MaterialPageRoute(
                    builder: (_) =>
                        ChatScreen(peerId: inMemoryResults[i].conversationId),
                  ),
                ),
              ),
            ),
    );
  }
}
