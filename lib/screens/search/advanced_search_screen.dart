import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/advanced_search_service.dart';
import 'package:ghost_sovereign/services/rust_service.dart';

class AdvancedSearchScreen extends ConsumerStatefulWidget {
  final String? initialQuery;
  final String? conversationId;

  const AdvancedSearchScreen({
    super.key,
    this.initialQuery,
    this.conversationId,
  });

  @override
  ConsumerState<AdvancedSearchScreen> createState() =>
      _AdvancedSearchScreenState();
}

class _AdvancedSearchScreenState extends ConsumerState<AdvancedSearchScreen> {
  final TextEditingController _queryController = TextEditingController();
  final _formKey = GlobalKey<FormState>();

  String? _selectedConversationId;
  String? _selectedSenderId;
  final List<String> _selectedMediaTypes = [];
  DateTime? _dateFrom;
  DateTime? _dateTo;
  bool _hasMedia = false;
  bool _hasLinks = false;
  bool _hasPolls = false;
  bool _isPinned = false;
  bool _isSaved = false;
  bool _isSearching = false;

  static const List<String> _mediaTypeOptions = [
    'image',
    'video',
    'audio',
    'voice',
    'file',
    'location',
    'contact',
    'sticker',
    'gif',
  ];

  @override
  void initState() {
    super.initState();
    if (widget.initialQuery != null) {
      _queryController.text = widget.initialQuery!;
    }
    if (widget.conversationId != null) {
      _selectedConversationId = widget.conversationId;
    }
  }

  @override
  void dispose() {
    _queryController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final resultsAsync = ref.watch(advancedSearchNotifierProvider);

    return Scaffold(
      appBar: AppBar(
        title: const Text('Advanced Search'),
        actions: [
          if (_hasActiveFilters)
            IconButton(
              icon: const Icon(Icons.clear_all),
              onPressed: _clearAllFilters,
              tooltip: 'Clear all filters',
            ),
          PopupMenuButton<String>(
            onSelected: _handleFilterAction,
            itemBuilder: (context) => [
              const PopupMenuItem(
                value: 'save_filter',
                child: ListTile(
                  leading: Icon(Icons.save_alt),
                  title: Text('Save as filter'),
                  contentPadding: EdgeInsets.zero,
                ),
              ),
              const PopupMenuItem(
                value: 'manage_filters',
                child: ListTile(
                  leading: Icon(Icons.manage_search),
                  title: Text('Manage filters'),
                  contentPadding: EdgeInsets.zero,
                ),
              ),
            ],
          ),
        ],
      ),
      body: Column(
        children: [
          // Search bar with filters toggle
          _buildSearchBar(),
          // Active filters chips
          if (_hasActiveFilters) _buildActiveFiltersChips(),
          // Results
          Expanded(
            child: resultsAsync.when(
              data: (results) {
                if (results.isEmpty && !_isSearching) {
                  return _buildEmptyState();
                }
                if (results.isEmpty && _isSearching) {
                  return const Center(child: CircularProgressIndicator());
                }
                return ListView.builder(
                  padding: const EdgeInsets.all(16),
                  itemCount: results.length,
                  itemBuilder: (context, index) {
                    final result = results[index];
                    return _buildSearchResult(result);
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

  void _showFiltersBottomSheet() {
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      builder: (context) => SizedBox(
        height: MediaQuery.sizeOf(context).height * 0.7,
        child: _buildFiltersBottomSheet(),
      ),
    );
  }

  bool get _hasActiveFilters {
    return _selectedConversationId != null ||
        _selectedSenderId != null ||
        _selectedMediaTypes.isNotEmpty ||
        _dateFrom != null ||
        _dateTo != null ||
        _hasMedia ||
        _hasLinks ||
        _hasPolls ||
        _isPinned ||
        _isSaved;
  }

  Widget _buildSearchBar() {
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: _queryController,
              decoration: InputDecoration(
                hintText: 'Search messages...',
                prefixIcon: const Icon(Icons.search),
                suffixIcon: _queryController.text.isNotEmpty
                    ? IconButton(
                        icon: const Icon(Icons.clear),
                        onPressed: () => _queryController.clear(),
                      )
                    : null,
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(12),
                ),
              ),
              onSubmitted: (_) => _performSearch(),
            ),
          ),
          const SizedBox(width: 12),
          IconButton(
            icon: Icon(
              Icons.tune,
              color: _hasActiveFilters
                  ? Theme.of(context).colorScheme.primary
                  : null,
            ),
            onPressed: _showFiltersBottomSheet,
            tooltip: 'Filters',
          ),
          IconButton(
            icon: const Icon(Icons.search),
            onPressed: _performSearch,
            tooltip: 'Search',
          ),
        ],
      ),
    );
  }

  Widget _buildActiveFiltersChips() {
    final chips = <Widget>[];

    if (_selectedConversationId != null) {
      chips.add(
        _buildFilterChip(
          'Conversation',
          () => setState(() => _selectedConversationId = null),
        ),
      );
    }
    if (_selectedSenderId != null) {
      chips.add(
        _buildFilterChip(
          'From: $_selectedSenderId',
          () => setState(() => _selectedSenderId = null),
        ),
      );
    }
    if (_selectedMediaTypes.isNotEmpty) {
      chips.add(
        _buildFilterChip(
          'Media: ${_selectedMediaTypes.join(", ")}',
          () => setState(() => _selectedMediaTypes.clear()),
        ),
      );
    }
    if (_dateFrom != null) {
      chips.add(
        _buildFilterChip(
          'From: ${_formatDate(_dateFrom!)}',
          () => setState(() => _dateFrom = null),
        ),
      );
    }
    if (_dateTo != null) {
      chips.add(
        _buildFilterChip(
          'To: ${_formatDate(_dateTo!)}',
          () => setState(() => _dateTo = null),
        ),
      );
    }
    if (_hasMedia) {
      chips.add(
        _buildFilterChip('Has media', () => setState(() => _hasMedia = false)),
      );
    }
    if (_hasLinks) {
      chips.add(
        _buildFilterChip('Has links', () => setState(() => _hasLinks = false)),
      );
    }
    if (_hasPolls) {
      chips.add(
        _buildFilterChip('Has polls', () => setState(() => _hasPolls = false)),
      );
    }
    if (_isPinned) {
      chips.add(
        _buildFilterChip('Pinned', () => setState(() => _isPinned = false)),
      );
    }
    if (_isSaved) {
      chips.add(
        _buildFilterChip('Saved', () => setState(() => _isSaved = false)),
      );
    }

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
      child: Wrap(spacing: 8, runSpacing: 4, children: chips),
    );
  }

  Widget _buildFilterChip(String label, VoidCallback onDelete) {
    return InputChip(
      label: Text(label),
      onDeleted: onDelete,
      deleteIconColor: Theme.of(context).colorScheme.onSurfaceVariant,
    );
  }

  Widget _buildFiltersBottomSheet() {
    return DraggableScrollableSheet(
      initialChildSize: 0.6,
      minChildSize: 0.4,
      maxChildSize: 0.95,
      expand: false,
      builder: (context, scrollController) => Container(
        decoration: BoxDecoration(
          color: Theme.of(context).colorScheme.surface,
          borderRadius: const BorderRadius.vertical(top: Radius.circular(20)),
        ),
        child: SingleChildScrollView(
          controller: scrollController,
          padding: const EdgeInsets.all(16),
          child: Form(
            key: _formKey,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Center(
                  child: Container(
                    width: 40,
                    height: 4,
                    margin: const EdgeInsets.only(bottom: 16),
                    decoration: BoxDecoration(
                      color: Colors.grey[300],
                      borderRadius: BorderRadius.circular(2),
                    ),
                  ),
                ),
                Text(
                  'Filters',
                  style: Theme.of(context).textTheme.headlineSmall,
                ),
                const SizedBox(height: 16),
                _buildFilterSection(
                  'Conversation',
                  _buildConversationSelector(),
                ),
                _buildFilterSection('From user', _buildSenderSelector()),
                _buildFilterSection('Media types', _buildMediaTypeSelector()),
                _buildFilterSection('Date range', _buildDateRangeSelector()),
                _buildFilterSection('Content', _buildContentFilters()),
                const SizedBox(height: 16),
                Row(
                  children: [
                    Expanded(
                      child: OutlinedButton(
                        onPressed: _clearAllFilters,
                        child: const Text('Clear all'),
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: FilledButton(
                        onPressed: _applyFilters,
                        child: const Text('Apply'),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 16),
              ],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildFilterSection(String title, Widget child) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(title, style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        child,
        const SizedBox(height: 24),
      ],
    );
  }

  Widget _buildConversationSelector() {
    return FutureBuilder<List<(String, String?)>>(
      future: ref.read(rustServiceProvider).getConversationsWithState(),
      builder: (context, snapshot) {
        if (!snapshot.hasData) {
          return const Center(child: CircularProgressIndicator());
        }
        final conversations = snapshot.data!;
        return DropdownButtonFormField<String>(
          initialValue: _selectedConversationId,
          decoration: const InputDecoration(
            hintText: 'Select conversation',
            border: OutlineInputBorder(),
          ),
          items: [
            const DropdownMenuItem(
              value: null,
              child: Text('Any conversation'),
            ),
            ...conversations.map(
              (c) => DropdownMenuItem(value: c.$1, child: Text(c.$2 ?? c.$1)),
            ),
          ],
          onChanged: (value) => setState(() => _selectedConversationId = value),
        );
      },
    );
  }

  Widget _buildSenderSelector() {
    return FutureBuilder<List<(String, String, String)>>(
      future: ref.read(rustServiceProvider).getContacts(),
      builder: (context, snapshot) {
        if (!snapshot.hasData) {
          return const Center(child: CircularProgressIndicator());
        }
        final contacts = snapshot.data!;
        return DropdownButtonFormField<String>(
          initialValue: _selectedSenderId,
          decoration: const InputDecoration(
            hintText: 'Select sender',
            border: OutlineInputBorder(),
          ),
          items: [
            const DropdownMenuItem(value: null, child: Text('Any sender')),
            ...contacts.map(
              (c) => DropdownMenuItem(value: c.$1, child: Text(c.$2)),
            ),
          ],
          onChanged: (value) => setState(() => _selectedSenderId = value),
        );
      },
    );
  }

  Widget _buildMediaTypeSelector() {
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: _mediaTypeOptions
          .map(
            (type) => FilterChip(
              label: Text(type.capitalize()),
              selected: _selectedMediaTypes.contains(type),
              onSelected: (selected) {
                setState(() {
                  if (selected) {
                    _selectedMediaTypes.add(type);
                  } else {
                    _selectedMediaTypes.remove(type);
                  }
                });
              },
            ),
          )
          .toList(),
    );
  }

  Widget _buildDateRangeSelector() {
    return Row(
      children: [
        Expanded(
          child: OutlinedButton.icon(
            icon: const Icon(Icons.calendar_today),
            label: Text(
              _dateFrom != null ? _formatDate(_dateFrom!) : 'From date',
            ),
            onPressed: () async {
              final date = await showDatePicker(
                context: context,
                initialDate: _dateFrom ?? DateTime.now(),
                firstDate: DateTime(2020),
                lastDate: DateTime.now(),
              );
              if (date != null) setState(() => _dateFrom = date);
            },
          ),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: OutlinedButton.icon(
            icon: const Icon(Icons.calendar_today),
            label: Text(_dateTo != null ? _formatDate(_dateTo!) : 'To date'),
            onPressed: () async {
              final date = await showDatePicker(
                context: context,
                initialDate: _dateTo ?? DateTime.now(),
                firstDate: DateTime(2020),
                lastDate: DateTime.now(),
              );
              if (date != null) setState(() => _dateTo = date);
            },
          ),
        ),
      ],
    );
  }

  Widget _buildContentFilters() {
    return Wrap(
      spacing: 12,
      runSpacing: 8,
      children: [
        FilterChip(
          label: const Text('Has media'),
          selected: _hasMedia,
          onSelected: (v) => setState(() => _hasMedia = v),
        ),
        FilterChip(
          label: const Text('Has links'),
          selected: _hasLinks,
          onSelected: (v) => setState(() => _hasLinks = v),
        ),
        FilterChip(
          label: const Text('Has polls'),
          selected: _hasPolls,
          onSelected: (v) => setState(() => _hasPolls = v),
        ),
        FilterChip(
          label: const Text('Pinned'),
          selected: _isPinned,
          onSelected: (v) => setState(() => _isPinned = v),
        ),
        FilterChip(
          label: Text(AppLocalizations.of(context)!.saved),
          selected: _isSaved,
          onSelected: (v) => setState(() => _isSaved = v),
        ),
      ],
    );
  }

  Widget _buildSearchResult(AdvancedSearchResult result) {
    return Card(
      margin: const EdgeInsets.only(bottom: 8),
      child: ListTile(
        leading: CircleAvatar(
          child: Text(result.senderId.isNotEmpty ? result.senderId[0] : '?'),
        ),
        title: Text(result.content),
        subtitle: Text('${result.senderId} • ${_formatDate(result.timestamp)}'),
        onTap: () => _openSearchResultContext(result),
        trailing: _buildResultActions(result),
      ),
    );
  }

  Widget _buildResultActions(AdvancedSearchResult result) {
    return PopupMenuButton<String>(
      icon: const Icon(Icons.more_vert),
      onSelected: (value) => _handleResultAction(value, result),
      itemBuilder: (context) => [
        const PopupMenuItem(value: 'open', child: Text('Open in chat')),
        const PopupMenuItem(value: 'save', child: Text('Save message')),
      ],
    );
  }

  void _handleResultAction(String action, AdvancedSearchResult result) {
    switch (action) {
      case 'open':
        _openSearchResultContext(result);
        break;
      case 'save':
        ref.read(rustServiceProvider).saveMessage(result.messageId);
        break;
    }
  }

  void _performSearch() {
    setState(() => _isSearching = true);
    ref
        .read(advancedSearchNotifierProvider.notifier)
        .search(
          query: _queryController.text,
          conversationId: _selectedConversationId,
          senderId: _selectedSenderId,
          mediaTypes: _selectedMediaTypes.isEmpty ? null : _selectedMediaTypes,
          dateFrom: _dateFrom,
          dateTo: _dateTo,
          hasMedia: _hasMedia ? true : null,
          hasLinks: _hasLinks ? true : null,
          hasPolls: _hasPolls ? true : null,
          isPinned: _isPinned ? true : null,
          isSaved: _isSaved ? true : null,
        )
        .then((_) {
          if (mounted) setState(() => _isSearching = false);
        });
  }

  void _applyFilters() {
    Navigator.pop(context);
    _performSearch();
  }

  void _clearAllFilters() {
    setState(() {
      _selectedConversationId = null;
      _selectedSenderId = null;
      _selectedMediaTypes.clear();
      _dateFrom = null;
      _dateTo = null;
      _hasMedia = false;
      _hasLinks = false;
      _hasPolls = false;
      _isPinned = false;
      _isSaved = false;
    });
    _performSearch();
  }

  void _handleFilterAction(String action) {
    switch (action) {
      case 'save_filter':
        _showSaveFilterDialog();
        break;
      case 'manage_filters':
        _showManageFiltersDialog();
        break;
    }
  }

  void _showSaveFilterDialog() {
    final nameController = TextEditingController();
    showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Save filter'),
        content: TextField(
          controller: nameController,
          decoration: const InputDecoration(labelText: 'Filter name'),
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
                    .read(advancedSearchNotifierProvider.notifier)
                    .createFilter(
                      name: nameController.text.trim(),
                      query: _queryController.text.isEmpty
                          ? null
                          : _queryController.text,
                      conversationId: _selectedConversationId,
                      senderId: _selectedSenderId,
                      mediaTypes: _selectedMediaTypes.isEmpty
                          ? null
                          : _selectedMediaTypes,
                      dateFrom: _dateFrom,
                      dateTo: _dateTo,
                      hasMedia: _hasMedia ? true : null,
                      hasLinks: _hasLinks ? true : null,
                      hasPolls: _hasPolls ? true : null,
                      isPinned: _isPinned ? true : null,
                      isSaved: _isSaved ? true : null,
                    );
                if (!context.mounted) return;
                Navigator.pop(context);
                ScaffoldMessenger.of(
                  context,
                ).showSnackBar(const SnackBar(content: Text('Filter saved')));
              }
            },
            child: Text(AppLocalizations.of(context)!.save),
          ),
        ],
      ),
    );
  }

  void _showManageFiltersDialog() {
    showDialog(
      context: context,
      builder: (context) => FutureBuilder<List<SearchFilter>>(
        future: ref.read(advancedSearchServiceProvider).getSearchFilters(),
        builder: (context, snapshot) {
          if (!snapshot.hasData) {
            return const Center(child: CircularProgressIndicator());
          }
          return AlertDialog(
            title: const Text('Saved Filters'),
            content: SizedBox(
              width: double.maxFinite,
              child: snapshot.data!.isEmpty
                  ? const Text('No saved filters')
                  : ListView.builder(
                      shrinkWrap: true,
                      itemCount: snapshot.data!.length,
                      itemBuilder: (context, index) {
                        final filter = snapshot.data![index];
                        return ListTile(
                          title: Text(filter.name),
                          subtitle: Text(filter.query ?? 'No query'),
                          trailing: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              IconButton(
                                icon: const Icon(Icons.play_arrow),
                                onPressed: () {
                                  ref
                                      .read(
                                        advancedSearchNotifierProvider.notifier,
                                      )
                                      .applyFilter(filter);
                                  Navigator.pop(context);
                                },
                              ),
                              IconButton(
                                icon: const Icon(
                                  Icons.delete,
                                  color: Colors.red,
                                ),
                                onPressed: () async {
                                  await ref
                                      .read(
                                        advancedSearchNotifierProvider.notifier,
                                      )
                                      .deleteFilter(filter.filterId);
                                  if (!context.mounted) return;
                                  Navigator.pop(context);
                                },
                              ),
                            ],
                          ),
                        );
                      },
                    ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(context),
                child: const Text('Close'),
              ),
            ],
          );
        },
      ),
    );
  }

  void _openSearchResultContext(AdvancedSearchResult result) {
    Navigator.pushNamed(
      context,
      '/chat',
      arguments: {
        'peerId': result.conversationId,
        'highlightMessageId': result.messageId,
      },
    );
  }

  String _formatDate(DateTime date) {
    return '${date.day}/${date.month}/${date.year}';
  }

  Widget _buildEmptyState() {
    return Center(
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Icon(Icons.search_off, size: 80, color: Colors.grey[400]),
          const SizedBox(height: 16),
          Text(
            _queryController.text.isEmpty
                ? 'Enter a search query'
                : 'No results found',
            style: Theme.of(
              context,
            ).textTheme.headlineSmall?.copyWith(color: Colors.grey),
          ),
          const SizedBox(height: 8),
          if (_hasActiveFilters)
            TextButton(
              onPressed: _clearAllFilters,
              child: const Text('Clear filters'),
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
            'Search failed',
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
          ElevatedButton(onPressed: _performSearch, child: const Text('Retry')),
        ],
      ),
    );
  }
}

extension StringExtension on String {
  String capitalize() => '${this[0].toUpperCase()}${substring(1)}';
}
