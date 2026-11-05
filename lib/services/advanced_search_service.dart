import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    as frb;
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

class SearchFilter {
  final String filterId;
  final String name;
  final String? query;
  final String? conversationId;
  final String? senderId;
  final String? mediaTypes;
  final DateTime? dateFrom;
  final DateTime? dateTo;
  final bool? hasMedia;
  final bool? hasLinks;
  final bool? hasPolls;
  final bool? isPinned;
  final bool? isSaved;
  final DateTime createdAt;

  SearchFilter({
    required this.filterId,
    required this.name,
    this.query,
    this.conversationId,
    this.senderId,
    this.mediaTypes,
    this.dateFrom,
    this.dateTo,
    this.hasMedia,
    this.hasLinks,
    this.hasPolls,
    this.isPinned,
    this.isSaved,
    required this.createdAt,
  });

  factory SearchFilter.fromRust(
    String filterId,
    String name,
    String? query,
    String? conversationId,
    String? senderId,
    String? mediaTypes,
    frb.PlatformInt64? dateFrom,
    frb.PlatformInt64? dateTo,
    frb.PlatformInt64? hasMedia,
    frb.PlatformInt64? hasLinks,
    frb.PlatformInt64? hasPolls,
    frb.PlatformInt64? isPinned,
    frb.PlatformInt64? isSaved,
    frb.PlatformInt64 createdAt,
  ) {
    return SearchFilter(
      filterId: filterId,
      name: name,
      query: query,
      conversationId: conversationId,
      senderId: senderId,
      mediaTypes: mediaTypes,
      dateFrom: dateFrom != null
          ? DateTime.fromMillisecondsSinceEpoch(dateFrom.toInt(), isUtc: true)
          : null,
      dateTo: dateTo != null
          ? DateTime.fromMillisecondsSinceEpoch(dateTo.toInt(), isUtc: true)
          : null,
      hasMedia: hasMedia?.toInt() == 1,
      hasLinks: hasLinks?.toInt() == 1,
      hasPolls: hasPolls?.toInt() == 1,
      isPinned: isPinned?.toInt() == 1,
      isSaved: isSaved?.toInt() == 1,
      createdAt: DateTime.fromMillisecondsSinceEpoch(
        createdAt.toInt(),
        isUtc: true,
      ),
    );
  }

  Map<String, dynamic> toJson() {
    return {
      'filterId': filterId,
      'name': name,
      'query': query,
      'conversationId': conversationId,
      'senderId': senderId,
      'mediaTypes': mediaTypes,
      'dateFrom': dateFrom?.millisecondsSinceEpoch,
      'dateTo': dateTo?.millisecondsSinceEpoch,
      'hasMedia': hasMedia,
      'hasLinks': hasLinks,
      'hasPolls': hasPolls,
      'isPinned': isPinned,
      'isSaved': isSaved,
      'createdAt': createdAt.millisecondsSinceEpoch,
    };
  }

  static SearchFilter fromJson(Map<String, dynamic> json) {
    String requiredString(String key) {
      final value = json[key];
      if (value is String) return value;
      throw FormatException('Expected "$key" to be a string');
    }

    String? optionalString(String key) {
      final value = json[key];
      if (value == null) return null;
      if (value is String) return value;
      throw FormatException('Expected "$key" to be a string or null');
    }

    int? optionalMilliseconds(String key) {
      final value = json[key];
      if (value == null) return null;
      if (value is int) return value;
      throw FormatException('Expected "$key" to be an integer or null');
    }

    bool? optionalBool(String key) {
      final value = json[key];
      if (value == null) return null;
      if (value is bool) return value;
      throw FormatException('Expected "$key" to be a boolean or null');
    }

    final mediaTypes = json['mediaTypes'];
    if (mediaTypes != null && mediaTypes is! String) {
      throw const FormatException(
        'Expected "mediaTypes" to be a string or null',
      );
    }

    final dateFrom = optionalMilliseconds('dateFrom');
    final dateTo = optionalMilliseconds('dateTo');
    final createdAt = optionalMilliseconds('createdAt');
    return SearchFilter(
      filterId: requiredString('filterId'),
      name: requiredString('name'),
      query: optionalString('query'),
      conversationId: optionalString('conversationId'),
      senderId: optionalString('senderId'),
      mediaTypes: mediaTypes as String?,
      dateFrom: dateFrom == null
          ? null
          : DateTime.fromMillisecondsSinceEpoch(dateFrom, isUtc: true),
      dateTo: dateTo == null
          ? null
          : DateTime.fromMillisecondsSinceEpoch(dateTo, isUtc: true),
      hasMedia: optionalBool('hasMedia'),
      hasLinks: optionalBool('hasLinks'),
      hasPolls: optionalBool('hasPolls'),
      isPinned: optionalBool('isPinned'),
      isSaved: optionalBool('isSaved'),
      createdAt: createdAt == null
          ? DateTime.now()
          : DateTime.fromMillisecondsSinceEpoch(createdAt, isUtc: true),
    );
  }
}

class AdvancedSearchResult {
  final String messageId;
  final String senderId;
  final String conversationId;
  final DateTime timestamp;
  final String content;

  AdvancedSearchResult({
    required this.messageId,
    required this.senderId,
    required this.conversationId,
    required this.timestamp,
    required this.content,
  });

  factory AdvancedSearchResult.fromRust(
    String messageId,
    String senderId,
    String conversationId,
    frb.PlatformInt64 timestamp,
    String content,
  ) {
    return AdvancedSearchResult(
      messageId: messageId,
      senderId: senderId,
      conversationId: conversationId,
      timestamp: DateTime.fromMillisecondsSinceEpoch(timestamp.toInt()),
      content: content,
    );
  }
}

class AdvancedSearchService {
  AdvancedSearchService(this._rustService);

  final RustService _rustService;

  Future<String> createSearchFilter({
    required String name,
    String? query,
    String? conversationId,
    String? senderId,
    List<String>? mediaTypes,
    DateTime? dateFrom,
    DateTime? dateTo,
    bool? hasMedia,
    bool? hasLinks,
    bool? hasPolls,
    bool? isPinned,
    bool? isSaved,
  }) async {
    return await _rustService.createSearchFilter(
      name,
      query,
      conversationId,
      senderId,
      mediaTypes?.join(','),
      dateFrom,
      dateTo,
      hasMedia,
      hasLinks,
      hasPolls,
      isPinned,
      isSaved,
      null,
    );
  }

  Future<List<SearchFilter>> getSearchFilters() async {
    final results = await rust_api.getSearchFilters();
    return results
        .map(
          (r) => SearchFilter.fromRust(
            r.$1,
            r.$2,
            r.$3,
            r.$4,
            r.$5,
            r.$6,
            r.$7,
            r.$8,
            r.$9,
            r.$10,
            r.$11,
            r.$12,
            r.$13,
            r.$14,
          ),
        )
        .toList();
  }

  Future<void> deleteSearchFilter(String filterId) async {
    await rust_api.deleteSearchFilter(filterId: filterId);
  }

  Future<List<AdvancedSearchResult>> search({
    required String query,
    String? conversationId,
    String? senderId,
    List<String>? mediaTypes,
    DateTime? dateFrom,
    DateTime? dateTo,
    bool? hasMedia,
    bool? hasLinks,
    bool? hasPolls,
    bool? isPinned,
    bool? isSaved,
    int limit = 50,
    int offset = 0,
  }) async {
    final results = await _rustService.searchMessagesAdvanced(
      query,
      conversationId,
      senderId,
      mediaTypes?.join(','),
      dateFrom,
      dateTo,
      hasMedia,
      hasLinks,
      hasPolls,
      isPinned,
      isSaved,
      limit,
      offset,
    );
    return results
        .map(
          (r) => AdvancedSearchResult.fromRust(
            r.$1 as String,
            r.$2 as String,
            r.$3 as String,
            r.$4 as frb.PlatformInt64,
            r.$5 as String,
          ),
        )
        .toList();
  }
}

final advancedSearchServiceProvider = Provider<AdvancedSearchService>((ref) {
  return AdvancedSearchService(ref.read(rustServiceProvider));
});

final searchFiltersProvider = FutureProvider<List<SearchFilter>>((ref) async {
  return await ref.read(advancedSearchServiceProvider).getSearchFilters();
});

class AdvancedSearchNotifier
    extends StateNotifier<AsyncValue<List<AdvancedSearchResult>>> {
  final AdvancedSearchService _service;
  SearchFilter? _activeFilter;

  AdvancedSearchNotifier(this._service) : super(const AsyncValue.data([]));

  SearchFilter? get activeFilter => _activeFilter;

  void setFilter(SearchFilter? filter) {
    _activeFilter = filter;
  }

  Future<void> search({
    required String query,
    String? conversationId,
    String? senderId,
    List<String>? mediaTypes,
    DateTime? dateFrom,
    DateTime? dateTo,
    bool? hasMedia,
    bool? hasLinks,
    bool? hasPolls,
    bool? isPinned,
    bool? isSaved,
    int limit = 50,
    int offset = 0,
  }) async {
    state = const AsyncValue.loading();
    try {
      final results = await _service.search(
        query: query,
        conversationId: conversationId,
        senderId: senderId,
        mediaTypes: mediaTypes,
        dateFrom: dateFrom,
        dateTo: dateTo,
        hasMedia: hasMedia,
        hasLinks: hasLinks,
        hasPolls: hasPolls,
        isPinned: isPinned,
        isSaved: isSaved,
        limit: limit,
        offset: offset,
      );
      state = AsyncValue.data(results);
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> applyFilter(SearchFilter filter) async {
    _activeFilter = filter;
    if (filter.query != null && filter.query!.isNotEmpty) {
      await search(
        query: filter.query!,
        conversationId: filter.conversationId,
        senderId: filter.senderId,
        mediaTypes: filter.mediaTypes
            ?.split(',')
            .where((s) => s.isNotEmpty)
            .toList(),
        dateFrom: filter.dateFrom,
        dateTo: filter.dateTo,
        hasMedia: filter.hasMedia,
        hasLinks: filter.hasLinks,
        hasPolls: filter.hasPolls,
        isPinned: filter.isPinned,
        isSaved: filter.isSaved,
      );
    }
  }

  Future<void> clearFilter() async {
    _activeFilter = null;
    state = const AsyncValue.data([]);
  }

  Future<String> createFilter({
    required String name,
    String? query,
    String? conversationId,
    String? senderId,
    List<String>? mediaTypes,
    DateTime? dateFrom,
    DateTime? dateTo,
    bool? hasMedia,
    bool? hasLinks,
    bool? hasPolls,
    bool? isPinned,
    bool? isSaved,
  }) async {
    return await _service.createSearchFilter(
      name: name,
      query: query,
      conversationId: conversationId,
      senderId: senderId,
      mediaTypes: mediaTypes,
      dateFrom: dateFrom,
      dateTo: dateTo,
      hasMedia: hasMedia,
      hasLinks: hasLinks,
      hasPolls: hasPolls,
      isPinned: isPinned,
      isSaved: isSaved,
    );
  }

  Future<void> deleteFilter(String filterId) async {
    await _service.deleteSearchFilter(filterId);
  }
}

final advancedSearchNotifierProvider =
    StateNotifierProvider<
      AdvancedSearchNotifier,
      AsyncValue<List<AdvancedSearchResult>>
    >((ref) {
      return AdvancedSearchNotifier(ref.read(advancedSearchServiceProvider));
    });
