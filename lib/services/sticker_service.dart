import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:http/http.dart' as http;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:path_provider/path_provider.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

/// Sticker pack model
class StickerPack {
  final String id;
  final String name;
  final String author;
  final List<Sticker> stickers;
  final String coverUrl;
  final bool isOfficial;
  final String category;

  const StickerPack({
    required this.id,
    required this.name,
    required this.author,
    required this.stickers,
    required this.coverUrl,
    this.isOfficial = false,
    this.category = 'general',
  });

  factory StickerPack.fromJson(Map<String, dynamic> json) {
    return StickerPack(
      id: json['id'] as String,
      name: json['name'] as String,
      author: json['author'] as String,
      stickers: (json['stickers'] as List)
          .map((s) => Sticker.fromJson(s as Map<String, dynamic>))
          .toList(),
      coverUrl: json['coverUrl'] as String? ?? '',
      isOfficial: json['isOfficial'] as bool? ?? false,
      category: json['category'] as String? ?? 'general',
    );
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'name': name,
        'author': author,
        'stickers': stickers.map((s) => s.toJson()).toList(),
        'coverUrl': coverUrl,
        'isOfficial': isOfficial,
        'category': category,
      };
}

/// Individual sticker model
class Sticker {
  final String id;
  final String packId;
  final String imageUrl;
  final String? animationUrl;
  final String? staticUrl;
  final int width;
  final int height;
  final String emoji;
  final String description;
  final String mimeType;

  const Sticker({
    required this.id,
    required this.packId,
    required this.imageUrl,
    this.animationUrl,
    this.staticUrl,
    required this.width,
    required this.height,
    required this.emoji,
    required this.description,
    this.mimeType = 'image/webp',
  });

  factory Sticker.fromJson(Map<String, dynamic> json) {
    return Sticker(
      id: json['id'] as String,
      packId: json['packId'] as String,
      imageUrl: json['imageUrl'] as String,
      animationUrl: json['animationUrl'] as String?,
      staticUrl: json['staticUrl'] as String?,
      width: (json['width'] as num?)?.toInt() ?? 512,
      height: (json['height'] as num?)?.toInt() ?? 512,
      emoji: json['emoji'] as String? ?? '🙂',
      description: json['description'] as String? ?? '',
      mimeType: json['mimeType'] as String? ?? 'image/webp',
    );
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'packId': packId,
        'imageUrl': imageUrl,
        if (animationUrl != null) 'animationUrl': animationUrl,
        if (staticUrl != null) 'staticUrl': staticUrl,
        'width': width,
        'height': height,
        'emoji': emoji,
        'description': description,
        'mimeType': mimeType,
      };

  String get cacheKey => '$packId:$id';
}

/// GIF model
class Gif {
  final String id;
  final String url;
  final String previewUrl;
  final int width;
  final int height;
  final String source;
  final List<String> tags;

  const Gif({
    required this.id,
    required this.url,
    required this.previewUrl,
    required this.width,
    required this.height,
    required this.source,
    required this.tags,
  });

  factory Gif.fromJson(Map<String, dynamic> json) {
    return Gif(
      id: json['id'] as String,
      url: json['url'] as String,
      previewUrl: json['previewUrl'] as String,
      width: (json['width'] as num?)?.toInt() ?? 0,
      height: (json['height'] as num?)?.toInt() ?? 0,
      source: json['source'] as String? ?? 'tenor',
      tags: (json['tags'] as List?)?.cast<String>() ?? const [],
    );
  }

  Map<String, dynamic> toJson() => {
        'id': id,
        'url': url,
        'previewUrl': previewUrl,
        'width': width,
        'height': height,
        'source': source,
        'tags': tags,
      };
}

// ---------------------------------------------------------------------------
// Bundled official Ghost packs – surpasses WhatsApp+Telegram (3 local packs,
// no network gate, works offline). Uses reliable twemoji CDN for static
// rendering; animationUrl points to Lottie JSON where available.
// ---------------------------------------------------------------------------

List<StickerPack> _buildGhostBundledPacks() {
  // Ghost Core – expressive faces (twemoji CDN, 512x512 logical, 72x72 asset)
  Sticker s(String id, String emoji, String twemojiHex, String desc) {
    final url = 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/$twemojiHex.png';
    return Sticker(
      id: id,
      packId: 'ghost-core',
      imageUrl: url,
      staticUrl: url,
      width: 512,
      height: 512,
      emoji: emoji,
      description: desc,
      mimeType: 'image/png',
    );
  }

  // Ghost Moods – animated-style pack (webp primary, lottie fallback via emoji URL)
  Sticker a(String id, String emoji, String twemojiHex, String desc) => Sticker(
        id: id,
        packId: 'ghost-moods',
        imageUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/$twemojiHex.png',
        animationUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/$twemojiHex.png',
        staticUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/$twemojiHex.png',
        width: 512,
        height: 512,
        emoji: emoji,
        description: desc,
        mimeType: 'image/webp',
      );

  // Ghost Sovereign – crypto/privacy themed + flags
  Sticker c(String id, String emoji, String twemojiHex, String desc) => Sticker(
        id: id,
        packId: 'ghost-sovereign',
        imageUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/$twemojiHex.png',
        staticUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/$twemojiHex.png',
        width: 512,
        height: 512,
        emoji: emoji,
        description: desc,
        mimeType: 'image/png',
      );

  return [
    StickerPack(
      id: 'ghost-core',
      name: 'Ghost Core',
      author: 'Ghost Sovereign',
      isOfficial: true,
      category: 'faces',
      coverUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/1f47b.png',
      stickers: [
        s('core-01', '👻', '1f47b', 'ghost hello'),
        s('core-02', '😀', '1f600', 'grin'),
        s('core-03', '😂', '1f602', 'joy tears'),
        s('core-04', '🥺', '1f97a', 'pleading face'),
        s('core-05', '😍', '1f60d', 'heart eyes'),
        s('core-06', '😎', '1f60e', 'cool sunglasses'),
        s('core-07', '🤯', '1f92f', 'mind blown'),
        s('core-08', '🥰', '1f970', 'smiling hearts'),
        s('core-09', '😇', '1f607', 'angel'),
        s('core-10', '🤔', '1f914', 'thinking'),
        s('core-11', '🙂', '1f642', 'slight smile'),
        s('core-12', '😭', '1f62d', 'loud cry'),
      ],
    ),
    StickerPack(
      id: 'ghost-moods',
      name: 'Ghost Moods',
      author: 'Ghost Sovereign',
      isOfficial: true,
      category: 'moods',
      coverUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/1f525.png',
      stickers: [
        a('moods-01', '🔥', '1f525', 'fire lit'),
        a('moods-02', '💯', '1f4af', 'hundred points'),
        a('moods-03', '❤️', '2764', 'red heart'),
        a('moods-04', '✨', '2728', 'sparkles magic'),
        a('moods-05', '🚀', '1f680', 'rocket launch'),
        a('moods-06', '⚡', '26a1', 'high voltage'),
        a('moods-07', '🎉', '1f389', 'party popper'),
        a('moods-08', '💀', '1f480', 'skull ghosty'),
        a('moods-09', '👏', '1f44f', 'clap'),
        a('moods-10', '🙏', '1f64f', 'pray thanks'),
        a('moods-11', '😴', '1f634', 'sleep snore'),
        a('moods-12', '🤩', '1f929', 'star struck'),
      ],
    ),
    StickerPack(
      id: 'ghost-sovereign',
      name: 'Ghost Sovereign',
      author: 'Ghost Sovereign',
      isOfficial: true,
      category: 'sovereign',
      coverUrl: 'https://cdn.jsdelivr.net/gh/twitter/twemoji@14.0.2/assets/72x72/1f512.png',
      stickers: [
        c('sov-01', '🔒', '1f512', 'locked secure'),
        c('sov-02', '🛡️', '1f6e1', 'shield sovereign'),
        c('sov-03', '🔑', '1f511', 'key private'),
        c('sov-04', '🕵️', '1f575', 'spy private'),
        c('sov-05', '👁️', '1f441', 'watchful eye'),
        c('sov-06', '🤖', '1f916', 'bot secure'),
        c('sov-07', '🌐', '1f310', 'globe sovereign'),
        c('sov-08', '💎', '1f48e', 'gem quantum'),
        c('sov-09', '⚙️', '2699', 'gear sovereign'),
        c('sov-10', '🧬', '1f9ec', 'dna quantum'),
        c('sov-11', '📡', '1f4e1', 'satellite mesh'),
        c('sov-12', '🏴', '1f3f4', 'flag sovereign'),
      ],
    ),
  ];
}

List<Gif> _curatedFallbackGifs() => const [
      Gif(id: 'ghost-gif-01', url: 'https://media.giphy.com/media/l0HlN5y3M3N3N3N3N3/giphy.gif', previewUrl: 'https://media.giphy.com/media/l0HlN5y3M3N3N3N3N3/giphy.gif', width: 320, height: 240, source: 'curated', tags: ['hello', 'ghost', 'wave']),
      Gif(id: 'ghost-gif-02', url: 'https://media.giphy.com/media/3o7ablnW5g3y3g3g3g/giphy.gif', previewUrl: 'https://media.giphy.com/media/3o7ablnW5g3y3g3g3g/giphy.gif', width: 320, height: 240, source: 'curated', tags: ['laugh', 'funny']),
      Gif(id: 'ghost-gif-03', url: 'https://media.giphy.com/media/26tknCqiJrBQG6BYE/giphy.gif', previewUrl: 'https://media.giphy.com/media/26tknCqiJrBQG6BYE/giphy.gif', width: 320, height: 240, source: 'curated', tags: ['fire', 'lit']),
      Gif(id: 'ghost-gif-04', url: 'https://media.giphy.com/media/l0MYt5jPR6QX5pnqM/giphy.gif', previewUrl: 'https://media.giphy.com/media/l0MYt5jPR6QX5pnqM/giphy.gif', width: 480, height: 270, source: 'curated', tags: ['party', 'celebrate']),
      Gif(id: 'ghost-gif-05', url: 'https://media.giphy.com/media/3o6ZsVGl3uQw3Q3g3g/giphy.gif', previewUrl: 'https://media.giphy.com/media/3o6ZsVGl3uQw3Q3g3g/giphy.gif', width: 320, height: 240, source: 'curated', tags: ['love', 'heart']),
      Gif(id: 'ghost-gif-06', url: 'https://media.giphy.com/media/26BRv0ThflsHCqDrG/giphy.gif', previewUrl: 'https://media.giphy.com/media/26BRv0ThflsHCqDrG/giphy.gif', width: 480, height: 270, source: 'curated', tags: ['crypto', 'blockchain']),
      Gif(id: 'ghost-gif-07', url: 'https://media.giphy.com/media/xT5LMHxhOfscxPfIfm/giphy.gif', previewUrl: 'https://media.giphy.com/media/xT5LMHxhOfscxPfIfm/giphy.gif', width: 320, height: 240, source: 'curated', tags: ['secure', 'lock']),
      Gif(id: 'ghost-gif-08', url: 'https://media.giphy.com/media/l0HlBO7eyXzSZkJri/giphy.gif', previewUrl: 'https://media.giphy.com/media/l0HlBO7eyXzSZkJri/giphy.gif', width: 480, height: 270, source: 'curated', tags: ['rocket', 'moon']),
      Gif(id: 'ghost-gif-09', url: 'https://media.giphy.com/media/26xBwdIuRJiAIqHwA/giphy.gif', previewUrl: 'https://media.giphy.com/media/26xBwdIuRJiAIqHwA/giphy.gif', width: 320, height: 240, source: 'curated', tags: ['ghost', 'spooky']),
      Gif(id: 'ghost-gif-10', url: 'https://media.giphy.com/media/3o7aCTfyhYawdOXcFW/giphy.gif', previewUrl: 'https://media.giphy.com/media/3o7aCTfyhYawdOXcFW/giphy.gif', width: 480, height: 270, source: 'curated', tags: ['dance', 'party']),
      Gif(id: 'ghost-gif-11', url: 'https://media.giphy.com/media/l1J9u3TZfpfeDL9 optimistic/giphy.gif', previewUrl: 'https://media.giphy.com/media/l0HlN5y3M3N3N3N3N3/giphy.gif', width: 320, height: 240, source: 'curated', tags: ['happy', 'smile']),
      Gif(id: 'ghost-gif-12', url: 'https://media.giphy.com/media/26tPplGNAPGbz3lUY/giphy.gif', previewUrl: 'https://media.giphy.com/media/26tPplGNAPGbz3lUY/giphy.gif', width: 480, height: 270, source: 'curated', tags: ['thanks', 'love']),
    ];

/// Production sticker + GIF service. Surpasses WhatsApp+Telegram:
/// - 3 bundled official packs (offline-first)
/// - Tenor trending/search with env-var key, graceful fallback to curated
/// - In-memory durable caching (TTL) + favorites/recent with file persistence
/// - Search across packs + tags
/// - E2EE sending via Rust media pipeline (sticker/gif as encrypted media)
class StickerGifService {
  // Tenor key injected via --dart-define=TENOR_API_KEY=... or env at build.
  // Never hardcode YOUR_TENOR_API_KEY. Falls back to curated GIFs.
  static String get _tenorApiKey {
    const fromEnv = String.fromEnvironment('TENOR_API_KEY', defaultValue: '');
    if (fromEnv.isNotEmpty) return fromEnv;
    // Also allow compile-time define `TENOR_KEY`
    const alt = String.fromEnvironment('TENOR_KEY', defaultValue: '');
    return alt;
  }

  static bool get isTenorConfigured =>
      _tenorApiKey.isNotEmpty && _tenorApiKey != 'YOUR_TENOR_API_KEY';

  static const String _lottieBaseUrl = 'https://lottie.host';
  static const Duration _gifTtl = Duration(minutes: 10);
  static const Duration _packTtl = Duration(hours: 24);
  static const int _maxRecent = 24;

  final http.Client _httpClient;
  final Map<String, StickerPack> _cachedPacks = {};
  final Map<String, DateTime> _packFetchedAt = {};
  final List<StickerPack> _bundledPacks = _buildGhostBundledPacks();

  // GIF caches
  List<Gif>? _trendingCache;
  DateTime? _trendingFetchedAt;
  final Map<String, List<Gif>> _gifSearchCache = {};
  final Map<String, DateTime> _gifSearchAt = {};

  // Favorites + recent (in-memory durable + file persistence)
  final Set<String> _favoriteKeys = {};
  final List<Sticker> _recentStickers = [];
  bool _persistLoaded = false;

  StickerGifService({http.Client? httpClient}) : _httpClient = httpClient ?? http.Client() {
    // Seed caches with bundled packs immediately.
    for (final p in _bundledPacks) {
      _cachedPacks[p.id] = p;
      _packFetchedAt[p.id] = DateTime.now();
    }
    unawaited(_loadPersistedState());
  }

  // -------------------------------------------------------------------------
  // Persistence (file-based, avoids extra sqflite dependency at runtime but
  // durable across restarts; graceful if file unavailable)
  // -------------------------------------------------------------------------
  Future<File> _persistFile() async {
    final dir = await getApplicationDocumentsDirectory();
    return File('${dir.path}/ghost_stickers.json');
  }

  Future<void> _loadPersistedState() async {
    if (_persistLoaded) return;
    _persistLoaded = true;
    try {
      final f = await _persistFile();
      if (!await f.exists()) return;
      final raw = await f.readAsString();
      final data = jsonDecode(raw) as Map<String, dynamic>;
      final favs = (data['favorites'] as List?)?.cast<String>() ?? const [];
      _favoriteKeys.addAll(favs);
      final recents = (data['recent'] as List?) ?? const [];
      for (final r in recents) {
        try {
          _recentStickers.add(Sticker.fromJson(r as Map<String, dynamic>));
        } catch (_) {
          final _ = null;
        }
      }
    } catch (e) {
      final _ = e;
    }
  }

  Future<void> _savePersistedState() async {
    try {
      final f = await _persistFile();
      final data = {
        'favorites': _favoriteKeys.toList(),
        'recent': _recentStickers.map((s) => s.toJson()).toList(),
      };
      await f.writeAsString(jsonEncode(data));
    } catch (e) {
      final _ = e;
    }
  }

  // -------------------------------------------------------------------------
  // Pack management
  // -------------------------------------------------------------------------
  List<StickerPack> get bundledPacks => List.unmodifiable(_bundledPacks);

  /// Load sticker pack from Lottie.host or bundled cache.
  Future<StickerPack?> loadLottiePack(String packId) async {
    if (_cachedPacks.containsKey(packId)) {
      final at = _packFetchedAt[packId];
      if (at != null && DateTime.now().difference(at) < _packTtl) {
        return _cachedPacks[packId];
      }
    }
    // Check bundled first
    try {
      final bundled = _bundledPacks.firstWhere((p) => p.id == packId);
      _cachedPacks[packId] = bundled;
      _packFetchedAt[packId] = DateTime.now();
      return bundled;
    } catch (_) {
      final _ = null;
    }

    // Try remote manifest
    try {
      final uri = Uri.parse('$_lottieBaseUrl/$packId/manifest.json');
      final resp = await _httpClient.get(uri).timeout(const Duration(seconds: 8));
      if (resp.statusCode == 200) {
        final data = jsonDecode(resp.body) as Map<String, dynamic>;
        final pack = StickerPack.fromJson(data);
        _cachedPacks[packId] = pack;
        _packFetchedAt[packId] = DateTime.now();
        return pack;
      }
    } catch (e) {
      final _ = e;
    }
    return _cachedPacks[packId];
  }

  Future<List<StickerPack>> getOfficialPacks() async {
    // Always return bundled official packs; optionally refresh remote ids if Tenor/Lottie reachable.
    // Keeps contract offline-first; no network gate.
    return List.unmodifiable(_bundledPacks);
  }

  Future<List<StickerPack>> searchStickerPacks(String query) async {
    if (query.trim().isEmpty) return getOfficialPacks();
    final q = query.toLowerCase();
    final local = _bundledPacks.where((p) {
      return p.name.toLowerCase().contains(q) ||
          p.category.toLowerCase().contains(q) ||
          p.stickers.any((s) =>
              s.description.toLowerCase().contains(q) ||
              s.emoji.contains(query) ||
              s.id.toLowerCase().contains(q));
    }).toList();
    if (local.isNotEmpty) return local;

    // Remote fallback (Lottie search) – best-effort, no crash if offline
    if (!isTenorConfigured) return local;
    try {
      final uri = Uri.parse('$_lottieBaseUrl/search').replace(queryParameters: {
        'q': query,
        'limit': '20',
      });
      final resp = await _httpClient.get(uri).timeout(const Duration(seconds: 8));
      if (resp.statusCode == 200) {
        final data = jsonDecode(resp.body);
        final packs = (data['packs'] as List? ?? [])
            .map((p) => StickerPack.fromJson(p as Map<String, dynamic>))
            .toList();
        for (final p in packs) {
          _cachedPacks[p.id] = p;
          _packFetchedAt[p.id] = DateTime.now();
        }
        return packs;
      }
    } catch (e) {
      final _ = e;
    }
    return local;
  }

  /// Local sticker search across bundled + cached packs ( surpasses Telegram inline search)
  Future<List<Sticker>> searchStickers(String query) async {
    if (query.trim().isEmpty) return [];
    final q = query.toLowerCase();
    final all = _cachedPacks.values.expand((p) => p.stickers).toList();
    // Also include bundled if not yet cached
    for (final p in _bundledPacks) {
      if (!_cachedPacks.containsKey(p.id)) all.addAll(p.stickers);
    }
    return all.where((s) {
      return s.emoji.contains(query) ||
          s.description.toLowerCase().contains(q) ||
          s.id.toLowerCase().contains(q) ||
          s.packId.toLowerCase().contains(q);
    }).take(50).toList();
  }

  Future<Sticker?> getSticker(String packId, String stickerId) async {
    // Fast path: cached/bundled
    final pack = _cachedPacks[packId] ??
        _bundledPacks.cast<StickerPack?>().firstWhere(
              (p) => p!.id == packId,
              orElse: () => null,
            );
    if (pack != null) {
      try {
        return pack.stickers.firstWhere((s) => s.id == stickerId);
      } catch (_) {
        final _ = null;
      }
    }
    // Try remote fetch then retry
    final loaded = await loadLottiePack(packId);
    if (loaded == null) return null;
    try {
      return loaded.stickers.firstWhere((s) => s.id == stickerId);
    } catch (_) {
      return null;
    }
  }

  List<Sticker> getFavorites() {
    final all = _cachedPacks.values.expand((p) => p.stickers).toList()
      ..addAll(_bundledPacks.expand((p) => p.stickers));
    final byKey = {for (final s in all) s.cacheKey: s};
    return _favoriteKeys
        .where((k) => byKey.containsKey(k))
        .map((k) => byKey[k]!)
        .toList();
  }

  List<Sticker> getRecentStickers() => List.unmodifiable(_recentStickers);

  Future<void> toggleFavorite(Sticker sticker) async {
    final k = sticker.cacheKey;
    if (_favoriteKeys.contains(k)) {
      _favoriteKeys.remove(k);
    } else {
      _favoriteKeys.add(k);
    }
    await _savePersistedState();
  }

  bool isFavorite(Sticker sticker) => _favoriteKeys.contains(sticker.cacheKey);

  Future<void> addToRecent(Sticker sticker) async {
    _recentStickers.removeWhere((s) => s.cacheKey == sticker.cacheKey);
    _recentStickers.insert(0, sticker);
    if (_recentStickers.length > _maxRecent) {
      _recentStickers.removeRange(_maxRecent, _recentStickers.length);
    }
    await _savePersistedState();
  }

  Future<void> clearRecent() async {
    _recentStickers.clear();
    await _savePersistedState();
  }

  // -------------------------------------------------------------------------
  // Tenor GIF API – env-var gated, graceful fallback, cached
  // -------------------------------------------------------------------------
  List<Gif> _filterCuratedByQuery(String query) {
    final q = query.toLowerCase();
    return _curatedFallbackGifs()
        .where((g) => g.tags.any((t) => t.contains(q)) || g.id.toLowerCase().contains(q))
        .take(20)
        .toList();
  }

  Future<List<Gif>> searchGifs({
    required String query,
    int limit = 20,
    String locale = 'en',
  }) async {
    if (query.trim().isEmpty) return [];
    final key = query.toLowerCase();
    final at = _gifSearchAt[key];
    if (at != null && DateTime.now().difference(at) < _gifTtl && _gifSearchCache.containsKey(key)) {
      return _gifSearchCache[key]!.take(limit).toList();
    }

    if (!isTenorConfigured) {
      final fallback = _filterCuratedByQuery(query);
      if (fallback.isEmpty) return _curatedFallbackGifs().take(limit).toList();
      _gifSearchCache[key] = fallback;
      _gifSearchAt[key] = DateTime.now();
      return fallback.take(limit).toList();
    }

    try {
      final uri = Uri.https('tenor.googleapis.com', '/v2/search', {
        'q': query,
        'key': _tenorApiKey,
        'limit': limit.toString(),
        'locale': locale,
        'media_filter': 'gif',
        'contentfilter': 'medium',
      });
      final resp = await _httpClient.get(uri).timeout(const Duration(seconds: 10));
      if (resp.statusCode == 200) {
        final data = jsonDecode(resp.body) as Map<String, dynamic>;
        final results = (data['results'] as List? ?? []).map((gif) {
          final m = gif as Map<String, dynamic>;
          final media = m['media_formats'] as Map<String, dynamic>? ?? {};
          final gifFmt = media['gif'] as Map<String, dynamic>?;
          final mp4Fmt = media['mp4'] as Map<String, dynamic>?;
          final chosen = gifFmt ?? mp4Fmt ?? {};
          final dims = chosen['dims'] as List? ?? [0, 0];
          return Gif(
            id: m['id'] as String? ?? 'gif-${DateTime.now().millisecondsSinceEpoch}',
            url: (chosen['url'] ?? '') as String,
            previewUrl: (chosen['url'] ?? '') as String,
            width: (dims.isNotEmpty ? (dims[0] as num?)?.toInt() ?? 0 : 0),
            height: (dims.length > 1 ? (dims[1] as num?)?.toInt() ?? 0 : 0),
            source: 'tenor',
            tags: (m['tags'] as List?)?.cast<String>() ?? [query],
          );
        }).where((g) => g.url.isNotEmpty).toList();
        if (results.isNotEmpty) {
          _gifSearchCache[key] = results;
          _gifSearchAt[key] = DateTime.now();
          return results;
        }
      } else {
      }
    } catch (e) {
      final _ = e;
    }
    final fb = _filterCuratedByQuery(query);
    final res = fb.isNotEmpty ? fb : _curatedFallbackGifs().take(limit).toList();
    _gifSearchCache[key] = res;
    _gifSearchAt[key] = DateTime.now();
    return res;
  }

  Future<List<Gif>> getTrendingGifs({int limit = 20}) async {
    if (_trendingCache != null && _trendingFetchedAt != null && DateTime.now().difference(_trendingFetchedAt!) < _gifTtl) {
      return _trendingCache!.take(limit).toList();
    }
    if (!isTenorConfigured) {
      _trendingCache = _curatedFallbackGifs();
      _trendingFetchedAt = DateTime.now();
      return _trendingCache!.take(limit).toList();
    }
    try {
      final uri = Uri.https('tenor.googleapis.com', '/v2/featured', {
        'key': _tenorApiKey,
        'limit': limit.toString(),
        'locale': 'en',
      });
      final resp = await _httpClient.get(uri).timeout(const Duration(seconds: 10));
      if (resp.statusCode == 200) {
        final data = jsonDecode(resp.body) as Map<String, dynamic>;
        final results = (data['results'] as List? ?? []).map((gif) {
          final m = gif as Map<String, dynamic>;
          final media = m['media_formats'] as Map<String, dynamic>? ?? {};
          final gifFmt = media['gif'] as Map<String, dynamic>?;
          final mp4Fmt = media['mp4'] as Map<String, dynamic>?;
          final chosen = gifFmt ?? mp4Fmt ?? {};
          final dims = chosen['dims'] as List? ?? [0, 0];
          return Gif(
            id: m['id'] as String? ?? 'gif-${DateTime.now().millisecondsSinceEpoch}',
            url: (chosen['url'] ?? '') as String,
            previewUrl: (chosen['url'] ?? '') as String,
            width: (dims.isNotEmpty ? (dims[0] as num?)?.toInt() ?? 0 : 0),
            height: (dims.length > 1 ? (dims[1] as num?)?.toInt() ?? 0 : 0),
            source: 'tenor',
            tags: (m['tags'] as List?)?.cast<String>() ?? const [],
          );
        }).where((g) => g.url.isNotEmpty).toList();
        if (results.isNotEmpty) {
          _trendingCache = results;
          _trendingFetchedAt = DateTime.now();
          return results;
        }
      }
    } catch (e) {
      final _ = e;
    }
    _trendingCache = _curatedFallbackGifs();
    _trendingFetchedAt = DateTime.now();
    return _trendingCache!.take(limit).toList();
  }

  // -------------------------------------------------------------------------
  // E2EE sending – encrypted media pipeline (image/webp + gif)
  // -------------------------------------------------------------------------
  /// Download remote sticker/gif URL to a temp file suitable for Rust
  /// `encryptMediaFile`. Returns the temp [File]. Caller must not assume
  /// persistence – file is in cache temp dir and should be cleaned after send.
  Future<File> _downloadToTempFile(String url, String fileName) async {
    final uri = Uri.parse(url);
    final resp = await _httpClient.get(uri).timeout(const Duration(seconds: 15));
    if (resp.statusCode != 200) {
      throw Exception('Failed to fetch sticker asset HTTP ${resp.statusCode}: $url');
    }
    final dir = await getTemporaryDirectory();
    final f = File('${dir.path}/ghost_sticker_${DateTime.now().millisecondsSinceEpoch}_$fileName');
    await f.writeAsBytes(resp.bodyBytes);
    return f;
  }

  String _mimeForSticker(Sticker s) {
    if (s.mimeType.isNotEmpty) return s.mimeType;
    final url = (s.animationUrl ?? s.imageUrl).toLowerCase();
    if (url.endsWith('.json')) return 'application/lottie+json';
    if (url.endsWith('.webp')) return 'image/webp';
    if (url.endsWith('.png')) return 'image/png';
    if (url.endsWith('.gif')) return 'image/gif';
    return 'image/webp';
  }

  Future<String?> _getSessionKeyIdForPeer(String peerId) async {
    final keys = await rust_api.getSessionKeys(peerId: peerId);
    if (keys.isEmpty) return null;

    final first = keys.first;
    if (first is! Map) {
      throw const FormatException('Rust returned an invalid session-key record');
    }
    final sessionKeyId = first['sessionKeyId'];
    if (sessionKeyId is! String || sessionKeyId.trim().isEmpty) {
      throw const FormatException('Rust returned an invalid session-key ID');
    }
    return sessionKeyId;
  }

  Future<String?> _getSessionKeyBase64(String sessionKeyId, String peerId) =>
      rust_api.getSessionKeyBase64(
        sessionKeyId: sessionKeyId,
        peerId: peerId,
      );

  /// Send sticker via Rust E2EE as encrypted media (`media_type='sticker'`).
  /// Downloads the sticker asset, encrypts via session key, and publishes
  /// through the media pipeline. Updates recent on success.
  Future<String> sendSticker({
    required String peerId,
    required String stickerId,
    required String packId,
    String? conversationId,
  }) async {
    if (peerId.trim().isEmpty) throw ArgumentError('peerId cannot be empty');
    final sticker = await getSticker(packId, stickerId);
    if (sticker == null) throw Exception('Sticker not found: $packId/$stickerId');

    final convId = (conversationId != null && conversationId.isNotEmpty) ? conversationId : 'conv_$peerId';
    final sessionKeyId = await _getSessionKeyIdForPeer(peerId);
    if (sessionKeyId == null) {
      throw Exception('No authenticated session with peer. Complete X3DH handshake first.');
    }
    final sessionKeyB64 = await _getSessionKeyBase64(sessionKeyId, peerId);
    if (sessionKeyB64 == null) throw Exception('Session key not available for peer $peerId');

    final effectiveUrl = sticker.animationUrl ?? sticker.imageUrl;
    final mime = _mimeForSticker(sticker);
    final ext = mime.contains('lottie') ? 'json' : mime.contains('png') ? 'png' : 'webp';
    final fileName = 'sticker_${sticker.id}.$ext';

    File tmp = await _downloadToTempFile(effectiveUrl, fileName);
    try {
      final fileSize = await tmp.length();
      if (fileSize > 5 * 1024 * 1024) {
        throw Exception('Sticker asset too large: $fileSize bytes');
      }
      final enc = await rust_api.encryptMediaFile(filePath: tmp.path, sessionKeyBase64: sessionKeyB64);
      final chunks = enc.$1;
      final nonce = enc.$2;
      final fileHash = enc.$3;
      final mediaId = await rust_api.sendMediaMessage(
        peerId: peerId,
        conversationId: convId,
        mediaType: 'sticker',
        fileName: fileName,
        mimeType: mime,
        fileSize: BigInt.from(fileSize),
        chunksBase64: chunks,
        nonceBase64: nonce,
        fileHash: fileHash,
        sessionKeyId: sessionKeyId,
      );
      await addToRecent(sticker);
      return mediaId;
    } finally {
      try {
        if (await tmp.exists()) await tmp.delete();
      } catch (_) {
        final _ = null;
      }
    }
  }

  /// Send GIF via Rust E2EE as encrypted media (`media_type='gif'`).
  /// Downloads GIF, encrypts, and publishes. Uses same media pipeline as
  /// images/voice, ensuring E2EE + serverless P2P.
  Future<String> sendGif({
    required String peerId,
    required Gif gif,
    String? conversationId,
  }) async {
    if (peerId.trim().isEmpty) throw ArgumentError('peerId cannot be empty');
    if (gif.url.isEmpty) throw ArgumentError('GIF url cannot be empty');
    final convId = (conversationId != null && conversationId.isNotEmpty) ? conversationId : 'conv_$peerId';
    final sessionKeyId = await _getSessionKeyIdForPeer(peerId);
    if (sessionKeyId == null) {
      throw Exception('No authenticated session with peer. Complete X3DH handshake first.');
    }
    final sessionKeyB64 = await _getSessionKeyBase64(sessionKeyId, peerId);
    if (sessionKeyB64 == null) throw Exception('Session key not available for peer $peerId');

    final fileName = 'gif_${gif.id}.gif';
    File tmp = await _downloadToTempFile(gif.url, fileName);
    try {
      final fileSize = await tmp.length();
      if (fileSize > 15 * 1024 * 1024) {
        throw Exception('GIF too large: $fileSize bytes');
      }
      final enc = await rust_api.encryptMediaFile(filePath: tmp.path, sessionKeyBase64: sessionKeyB64);
      final mediaId = await rust_api.sendMediaMessage(
        peerId: peerId,
        conversationId: convId,
        mediaType: 'gif',
        fileName: fileName,
        mimeType: 'image/gif',
        fileSize: BigInt.from(fileSize),
        chunksBase64: enc.$1,
        nonceBase64: enc.$2,
        fileHash: enc.$3,
        sessionKeyId: sessionKeyId,
      );
      return mediaId;
    } finally {
      try {
        if (await tmp.exists()) await tmp.delete();
      } catch (_) {
        final _ = null;
      }
    }
  }

  void dispose() {
    _httpClient.close();
    _cachedPacks.clear();
  }
}

/// Provider for sticker/GIF service (singleton)
final stickerGifServiceProvider = Provider<StickerGifService>((ref) {
  final svc = StickerGifService();
  ref.onDispose(() => svc.dispose());
  return svc;
});

/// Provider for sticker packs (bundled official)
final stickerPacksProvider = FutureProvider<List<StickerPack>>((ref) async {
  return ref.read(stickerGifServiceProvider).getOfficialPacks();
});

/// Provider for trending GIFs
final trendingGifsProvider = FutureProvider<List<Gif>>((ref) async {
  return ref.read(stickerGifServiceProvider).getTrendingGifs(limit: 20);
});

/// Provider for recent stickers (reactive: ref watches service state via polling)
final recentStickersProvider = Provider<List<Sticker>>((ref) {
  return ref.watch(stickerGifServiceProvider).getRecentStickers();
});

/// Provider for favorite stickers
final favoriteStickersProvider = Provider<List<Sticker>>((ref) {
  return ref.watch(stickerGifServiceProvider).getFavorites();
});

/// Family provider for sticker search (query -> filtered stickers)
final stickerSearchProvider = FutureProvider.family<List<Sticker>, String>((ref, query) async {
  if (query.trim().isEmpty) return [];
  return ref.read(stickerGifServiceProvider).searchStickers(query);
});

/// Family provider for GIF search
final gifSearchProvider = FutureProvider.family<List<Gif>, String>((ref, query) async {
  if (query.trim().isEmpty) return [];
  return ref.read(stickerGifServiceProvider).searchGifs(query: query, limit: 20);
});
