import 'dart:convert';
import 'dart:io';
import 'package:flutter/services.dart' show rootBundle;
import 'package:crypto/crypto.dart';

/// Secure TURN configuration loader.
///
/// Priority order:
///  1. Compile-time --dart-define (TURN_URLS, TURN_USERNAME, TURN_CREDENTIAL, TURN_SECRET)
///  2. Secure JSON asset `assets/config/turn.json` (git-ignored) — loaded via rootBundle
///  3. Remote config endpoint `TURN_CONFIG_URL` (fetches temp credentials over TLS)
///  4. No public fallback. Calls use direct/STUN transport unless a user-owned
///     TURN server is configured.
///
/// Never hardcode secrets in Dart. For coturn REST API (time-limited HMAC):
///   username = "${expiry}:${userId}"
///   password = base64( HMAC-SHA1(sharedSecret, username) )
/// Expiry is unix timestamp (e.g. now + 24h). The Dart side generates this
/// locally only if TURN_SECRET is supplied via --dart-define from CI secrets.
/// Prefer fetching from your authenticated backend (option 3) so the secret
/// never ships in the binary.
class TurnConfig {
  final List<String> urls;
  final String username;
  final String credential;

  const TurnConfig({
    required this.urls,
    required this.username,
    required this.credential,
  });

  Map<String, dynamic> toIceServer() => {
    'urls': urls.length == 1 ? urls.first : urls,
    'username': username,
    'credential': credential,
  };

  bool get isConfigured =>
      urls.isNotEmpty && username.isNotEmpty && credential.isNotEmpty;
}

class TurnConfigService {
  static const _envUrls = String.fromEnvironment('TURN_URLS', defaultValue: '');
  static const _envUsername = String.fromEnvironment(
    'TURN_USERNAME',
    defaultValue: '',
  );
  static const _envCredential = String.fromEnvironment(
    'TURN_CREDENTIAL',
    defaultValue: '',
  );
  static const _envSecret = String.fromEnvironment(
    'TURN_SECRET',
    defaultValue: '',
  );
  static const _envConfigUrl = String.fromEnvironment(
    'TURN_CONFIG_URL',
    defaultValue: '',
  );

  static TurnConfig? _cached;
  static DateTime? _cachedAt;
  static const _cacheTtl = Duration(hours: 12);

  /// If false, TURN is disabled — P2P direct only (works on LAN, fails behind strict NAT).
  /// Default true: permits a configured TURN server. No public relay is used
  /// when configuration is absent.
  static bool _turnEnabled = true;
  static bool get isTurnEnabled => _turnEnabled;
  static void setTurnEnabled(bool v) {
    _turnEnabled = v;
    clearCache();
  }

  /// Warning string when TURN is disabled.
  static const String turnDisabledWarning =
      'Calls will not work behind strict NAT without TURN. P2P direct only (LAN).';

  /// Load TURN config, respecting cache TTL. Call before creating peer connection.
  static Future<TurnConfig?> load({
    String? userId,
    bool forceRefresh = false,
  }) async {
    if (!forceRefresh && _cached != null && _cachedAt != null) {
      if (DateTime.now().difference(_cachedAt!) < _cacheTtl &&
          _cached!.isConfigured) {
        return _cached;
      }
    }

    // 1. --dart-define
    final envConfig = _fromDartDefine(userId: userId);
    if (envConfig != null && envConfig.isConfigured) {
      _cached = envConfig;
      _cachedAt = DateTime.now();
      return envConfig;
    }

    // 2. Secure JSON asset (git-ignored)
    final assetConfig = await _fromAsset(userId: userId);
    if (assetConfig != null && assetConfig.isConfigured) {
      _cached = assetConfig;
      _cachedAt = DateTime.now();
      return assetConfig;
    }

    // 3. Remote endpoint (preferred for time-limited credentials)
    if (_envConfigUrl.isNotEmpty) {
      final remote = await _fromRemote(userId: userId);
      if (remote != null && remote.isConfigured) {
        return remote;
      }
    }

    // Fallback: generate time-limited from TURN_SECRET if provided (CI-only)
    if (_envSecret.isNotEmpty && userId != null) {
      final generated = _fromSecret(_envSecret, userId);
      if (generated.isConfigured) {
        _cached = generated;
        _cachedAt = DateTime.now();
        return generated;
      }
    }

    return null;
  }

  static TurnConfig? _fromDartDefine({String? userId}) {
    if (_envUrls.isEmpty) return null;

    final urls = _envUrls
        .split(',')
        .map((s) => s.trim())
        .where((s) => s.isNotEmpty)
        .toList();

    // If TURN_SECRET supplied, generate time-limited credential instead of static
    if (_envSecret.isNotEmpty && userId != null && userId.isNotEmpty) {
      final gen = _fromSecret(_envSecret, userId);
      if (gen.urls.isEmpty) {
        return TurnConfig(
          urls: urls,
          username: gen.username,
          credential: gen.credential,
        );
      }
    }

    if (_envUsername.isEmpty || _envCredential.isEmpty) return null;
    return TurnConfig(
      urls: urls,
      username: _envUsername,
      credential: _envCredential,
    );
  }

  static Future<TurnConfig?> _fromAsset({String? userId}) async {
    try {
      final jsonStr = await rootBundle.loadString('assets/config/turn.json');
      final decoded = jsonDecode(jsonStr);
      if (decoded is! Map<String, dynamic>) return null;
      final json = decoded;
      final urlsRaw = json['urls'];
      List<String> urls = [];
      if (urlsRaw is String) {
        urls = urlsRaw
            .split(',')
            .map((s) => s.trim())
            .where((s) => s.isNotEmpty)
            .toList();
      } else if (urlsRaw is List) {
        urls = urlsRaw
            .map((e) => e.toString())
            .where((s) => s.isNotEmpty)
            .toList();
      }
      final username = json['username']?.toString() ?? '';
      final credential = json['credential']?.toString() ?? '';
      final secret = json['secret']?.toString() ?? '';

      if (secret.isNotEmpty && userId != null) {
        final gen = _fromSecret(secret, userId);
        return TurnConfig(
          urls: urls.isNotEmpty ? urls : gen.urls,
          username: gen.username,
          credential: gen.credential,
        );
      }

      if (urls.isEmpty || username.isEmpty || credential.isEmpty) return null;
      return TurnConfig(urls: urls, username: username, credential: credential);
    } catch (e) {
      return null; // asset not present or malformed — expected in dev without config
    }
  }

  static Future<TurnConfig?> _fromRemote({String? userId}) async {
    final endpoint = Uri.tryParse(_envConfigUrl);
    if (endpoint == null ||
        endpoint.scheme != 'https' ||
        endpoint.host.isEmpty) {
      return null;
    }

    final client = HttpClient()..connectionTimeout = const Duration(seconds: 5);
    try {
      final request = await client.getUrl(endpoint);
      request.followRedirects = false;
      if (userId != null) request.headers.add('X-Ghost-Peer-Id', userId);
      final response = await request.close().timeout(
        const Duration(seconds: 5),
      );
      if (response.statusCode != HttpStatus.ok) {
        return null;
      }
      final body = await response
          .transform(utf8.decoder)
          .join()
          .timeout(const Duration(seconds: 5));
      final decoded = jsonDecode(body);
      if (decoded is! Map<String, dynamic>) return null;
      final json = decoded;
      final urlsRaw = json['urls'] ?? json['uris'];
      List<String> urls = [];
      if (urlsRaw is String) {
        urls = urlsRaw
            .split(',')
            .map((s) => s.trim())
            .where((s) => s.isNotEmpty)
            .toList();
      } else if (urlsRaw is List) {
        urls = urlsRaw
            .map((e) => e.toString().trim())
            .where((s) => s.isNotEmpty)
            .toList();
      }
      final username = json['username']?.toString() ?? '';
      final credential =
          json['credential']?.toString() ?? json['password']?.toString() ?? '';
      final hasInvalidUrl = urls.any((value) {
        final uri = Uri.tryParse(value);
        return uri == null ||
            uri.host.isEmpty ||
            (uri.scheme != 'turn' && uri.scheme != 'turns');
      });
      if (urls.isEmpty ||
          hasInvalidUrl ||
          username.isEmpty ||
          credential.isEmpty) {
        return null;
      }
      return TurnConfig(urls: urls, username: username, credential: credential);
    } catch (error) {
      return null;
    } finally {
      client.close(force: true);
    }
  }

  /// Generate coturn REST API time-limited credentials.
  /// See https://github.com/coturn/coturn/wiki/Turn-Rest-API
  static TurnConfig _fromSecret(String secret, String userId) {
    final expiry = (DateTime.now().millisecondsSinceEpoch ~/ 1000) + 24 * 3600;
    final username = '$expiry:$userId';
    final hmac = Hmac(sha1, utf8.encode(secret));
    final digest = hmac.convert(utf8.encode(username));
    final credential = base64Encode(digest.bytes);

    // Use --dart-define TURN_URLS for URLs, fallback to empty (STUN only)
    final urls = _envUrls.isNotEmpty
        ? _envUrls
              .split(',')
              .map((s) => s.trim())
              .where((s) => s.isNotEmpty)
              .toList()
        : <String>[];

    return TurnConfig(urls: urls, username: username, credential: credential);
  }

  /// Build full iceServers list: always STUN, plus configured TURN if enabled.
  /// When TURN is disabled, only STUN + direct host candidates are used — works on LAN,
  /// but will fail behind strict NAT. Warning is shown in settings.
  static Future<List<Map<String, dynamic>>> buildIceServers({
    String? userId,
  }) async {
    final iceServers = <Map<String, dynamic>>[
      {'urls': 'stun:stun.l.google.com:19302'},
      {'urls': 'stun:stun1.l.google.com:19302'},
    ];
    if (!_turnEnabled) {
      return iceServers;
    }
    final turn = await load(userId: userId);
    if (turn != null && turn.isConfigured) {
      // coturn recommends separate entries per transport; keep as array for flutter_webrtc
      iceServers.add({
        'urls': turn.urls,
        'username': turn.username,
        'credential': turn.credential,
      });
    }
    return iceServers;
  }

  static void clearCache() {
    _cached = null;
    _cachedAt = null;
  }
}
