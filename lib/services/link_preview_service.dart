import 'dart:convert';
import 'dart:io';

/// Extracts first URL, fetches HTML, parses OpenGraph/title/description.
/// No new deps: uses `http` (already in pubspec). Cached in-memory, 10min TTL.
class LinkPreviewData {
  final String url;
  final String domain;
  final String title;
  final String description;
  final String? imageUrl;
  const LinkPreviewData({
    required this.url,
    required this.domain,
    required this.title,
    required this.description,
    this.imageUrl,
  });
}

class LinkPreviewService {
  static final Map<String, (LinkPreviewData, DateTime)> _cache = {};
  static const _ttl = Duration(minutes: 10);
  static final _urlRegex = RegExp(
    r'(https?:\/\/[^\s<>"{}|\\^`\[\]]+)',
    caseSensitive: false,
  );

  /// Returns first URL in [text], or null.
  static String? extractFirstUrl(String text) {
    final m = _urlRegex.firstMatch(text);
    if (m == null) return null;
    var url = m.group(1)!;
    // Trim trailing punctuation WhatsApp-style.
    while (url.endsWith('.') || url.endsWith(',') || url.endsWith('!') ||
        url.endsWith('?') || url.endsWith(';') || url.endsWith(':') ||
        url.endsWith(')')) {
      url = url.substring(0, url.length - 1);
    }
    return url.isEmpty ? null : url;
  }

  static List<String> extractAllUrls(String text) {
    return _urlRegex
        .allMatches(text)
        .map((m) => m.group(1)!)
        .where((u) => u.isNotEmpty)
        .toList();
  }

  static Future<LinkPreviewData?> fetchPreview(String url) async {
    final now = DateTime.now();
    final cached = _cache[url];
    if (cached != null && now.difference(cached.$2) < _ttl) return cached.$1;
    try {
      final uri = Uri.tryParse(url);
      if (uri == null || uri.scheme.toLowerCase() != 'https' || uri.host.isEmpty) {
        return null;
      }
      final domain = uri.host.isEmpty ? url : uri.host;
      if (_isPrivateOrLocalHost(uri.host)) return null;
      final resolved = await InternetAddress.lookup(uri.host);
      if (resolved.any((address) => _isPrivateOrLocalHost(address.address))) {
        return null;
      }
      // Redirects disabled (SSRF hardening): only a direct 2xx HTML response
      // is parsed. Anything else falls back to a domain-only card.
      // NOTE: `HttpClient` has no `maxRedirects` setter — redirect policy is
      // per-request (`followRedirects`/`maxRedirects` on HttpClientRequest).
      final httpClient = HttpClient()
        ..connectionTimeout = const Duration(seconds: 6)
        ..idleTimeout = const Duration(seconds: 6)
        ..autoUncompress = true;
      try {
        final request = await httpClient
            .getUrl(uri)
            .timeout(const Duration(seconds: 6));
        request.headers.set(
            'User-Agent', 'GhostSovereign/1.0 (link-preview)');
        request.followRedirects = false;
        request.maxRedirects = 0;
        final response =
            await request.close().timeout(const Duration(seconds: 6));
        if (response.statusCode < 200 || response.statusCode >= 300) {
          final fallback = LinkPreviewData(
            url: url,
            domain: domain,
            title: domain,
            description: '',
          );
          _cache[url] = (fallback, now);
          return fallback;
        }
        // Cap preview bodies at 512 KiB (never buffer unbounded responses).
        const maxBody = 512 * 1024;
        final body = <int>[];
        await for (final chunk in response.timeout(
            const Duration(seconds: 6))) {
          final room = maxBody - body.length;
          if (room <= 0) break;
          body.addAll(
              chunk.length > room ? chunk.sublist(0, room) : chunk);
        }
        final html = utf8.decode(body, allowMalformed: true);
        final title = _meta(html, 'og:title') ?? _tag(html, 'title') ?? domain;
        final desc = _meta(html, 'og:description') ??
            _meta(html, 'description') ??
            '';
        final img = _meta(html, 'og:image');
        final data = LinkPreviewData(
          url: url,
          domain: domain,
          title: title.trim().isEmpty ? domain : title.trim(),
          description: desc.trim(),
          imageUrl: img,
        );
        _cache[url] = (data, now);
        return data;
      } finally {
        httpClient.close(force: true);
      }
    } catch (e) {
      return null;
    }
  }

  static String? _meta(String html, String key) {
    // Matches <meta property="og:title" content="..."> or name="description".
    final re = RegExp(
      '<meta[^>]+(?:property|name)=["\']${RegExp.escape(key)}["\'][^>]*content=["\']([^"\']+)["\']',
      caseSensitive: false,
    );
    final m = re.firstMatch(html);
    if (m != null) return m.group(1);
    final re2 = RegExp(
      '<meta[^>]+content=["\']([^"\']+)["\'][^>]*(?:property|name)=["\']${RegExp.escape(key)}["\']',
      caseSensitive: false,
    );
    return re2.firstMatch(html)?.group(1);
  }

  static String? _tag(String html, String tag) {
    final m = RegExp('<$tag[^>]*>(.*?)</$tag>',
            caseSensitive: false, dotAll: true)
        .firstMatch(html);
    if (m == null) return null;
    return m.group(1)?.replaceAll(RegExp(r'<[^>]*>'), '').trim();
  }

  static void clearCache() => _cache.clear();

  static bool _isPrivateOrLocalHost(String host) {
    final normalized = host.toLowerCase().replaceFirst(RegExp(r'\.$'), '');
    if (normalized == 'localhost' ||
        normalized.endsWith('.localhost') ||
        normalized.endsWith('.local') ||
        normalized == '::1') {
      return true;
    }
    final parts = normalized.split('.');
    if (parts.length != 4 || parts.any((part) => int.tryParse(part) == null)) {
      return false;
    }
    final octets = parts.map(int.parse).toList();
    if (octets.any((octet) => octet < 0 || octet > 255)) return true;
    final first = octets[0];
    final second = octets[1];
    return first == 10 ||
        first == 127 ||
        (first == 172 && second >= 16 && second <= 31) ||
        (first == 192 && second == 168) ||
        (first == 169 && second == 254);
  }
}
