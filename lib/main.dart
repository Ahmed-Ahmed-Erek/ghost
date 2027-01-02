import 'dart:async';

import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:app_links/app_links.dart';
import 'package:firebase_core/firebase_core.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show MethodChannel, SystemNavigator;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:window_manager/window_manager.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart';
import 'package:ghost_sovereign/src/rust/frb_generated.dart';
import 'package:ghost_sovereign/services/notification_service.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/widgets/license_acceptance_gate.dart';
import 'app.dart';

final GlobalKey<NavigatorState> ghostNavigatorKey = GlobalKey<NavigatorState>();

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  if (!await _verifyAndroidIntegrity()) {
    runApp(const _IntegrityBlockedApp());
    return;
  }

  final isDesktop = !kIsWeb &&
      (defaultTargetPlatform == TargetPlatform.linux ||
          defaultTargetPlatform == TargetPlatform.windows ||
          defaultTargetPlatform == TargetPlatform.macOS);
  const desktopEnabled = bool.fromEnvironment(
    'GHOST_DESKTOP_ENABLED',
    defaultValue: false,
  );
  if (isDesktop && !desktopEnabled) {
    runApp(
      const MaterialApp(
        home: Scaffold(
          body: Center(
            child: Padding(
              padding: EdgeInsets.all(24),
              child: Text(
                'Desktop builds are experimental and disabled until signed.',
                textAlign: TextAlign.center,
              ),
            ),
          ),
        ),
      ),
    );
    return;
  }

  // The license gate is the first application UI. Platform services,
  // notifications, Firebase, Rust, auth, and deep links start only after
  // the current bundled license has been accepted and securely recorded.
  runApp(
    const ProviderScope(
      child: LicenseAcceptanceGate(child: _ApplicationBootstrap()),
    ),
  );
}

class _ApplicationBootstrap extends StatefulWidget {
  const _ApplicationBootstrap();

  @override
  State<_ApplicationBootstrap> createState() => _ApplicationBootstrapState();
}

class _ApplicationBootstrapState extends State<_ApplicationBootstrap> {
  bool _ready = false;
  Object? _error;

  @override
  void initState() {
    super.initState();
    unawaited(_initialize());
  }

  Future<void> _initialize() async {
    try {
      final isDesktop = !kIsWeb &&
          (defaultTargetPlatform == TargetPlatform.linux ||
              defaultTargetPlatform == TargetPlatform.windows ||
              defaultTargetPlatform == TargetPlatform.macOS);
      if (isDesktop) {
        await windowManager.ensureInitialized();
        await windowManager.setMinimumSize(const Size(720, 560));
        await windowManager.setSize(const Size(1200, 800));
        await windowManager.center();
        await windowManager.setTitle('Ghost Sovereign');
      }

      await WebRTC.initialize();
      await NotificationService.initialize();
      // Firebase is used for FCM wake-up only. P2P remains available when
      // Firebase configuration is absent.
      try {
        await Firebase.initializeApp();
      } catch (_) {
        // Optional Firebase initialization must not block local/P2P use.
      }
      await RustLib.init();

      if (!mounted) return;
      setState(() => _ready = true);
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _handleIncomingLinks();
      });
    } catch (error) {
      if (!mounted) return;
      setState(() => _error = error);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_ready) {
      return const PushNotificationBootstrap(child: SovereignApp());
    }
    if (_error != null) {
      return MaterialApp(
        home: Scaffold(
          body: Center(
            child: Padding(
              padding: const EdgeInsets.all(24),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const Text(
                    'Initialization failed. The application cannot continue.',
                    textAlign: TextAlign.center,
                  ),
                  const SizedBox(height: 8),
                  Text(
                    _error.toString(),
                    textAlign: TextAlign.center,
                  ),
                  const SizedBox(height: 16),
                  FilledButton(
                    onPressed: () {
                      setState(() => _error = null);
                      unawaited(_initialize());
                    },
                    child: const Text('Retry'),
                  ),
                ],
              ),
            ),
          ),
        ),
      );
    }
    return const MaterialApp(
      home: Scaffold(body: Center(child: CircularProgressIndicator())),
    );
  }
}

/// Handle incoming deep links: `ghost://add?peer=<base64_peer_id>`.
/// Automatically opens a contact-add dialog (QR-fallback share link).
void _handleIncomingLinks() {
  final appLinks = AppLinks();

  unawaited(
    appLinks.getInitialLink().then(
      (Uri? link) {
        if (link != null) _processInviteLink(link.toString());
      },
      onError: (Object error, StackTrace stackTrace) {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: StateError(
              'Initial invite-link lookup failed (${error.runtimeType})',
            ),
            stack: stackTrace,
            library: 'invite link handling',
          ),
        );
      },
    ),
  );

  appLinks.uriLinkStream.listen((Uri uri) {
    _processInviteLink(uri.toString());
  }, onError: (Object error, StackTrace stackTrace) {
    FlutterError.reportError(
      FlutterErrorDetails(
        exception: StateError(
          'Invite-link stream failed (${error.runtimeType})',
        ),
        stack: stackTrace,
        library: 'invite link handling',
      ),
    );
  });
}

void _processInviteLink(String link) {
  try {
    final uri = Uri.parse(link);
    if (uri.scheme != 'ghost') return;
    if (uri.host != 'add' && uri.path != '/add') return;
    final peerId = uri.queryParameters['peer']?.trim();
    final transportPeerId = uri.queryParameters['transportPeer']?.trim();
    final addr =
        uri.queryParameters['addr'] ?? uri.queryParameters['multiaddr'];
    if (peerId == null || peerId.isEmpty) return;
    final ctx = ghostNavigatorKey.currentContext;
    if (ctx == null) {
      Future.delayed(
        const Duration(seconds: 1),
        () => _processInviteLink(link),
      );
      return;
    }
    showDialog(
      context: ctx,
      builder: (dialogCtx) => AlertDialog(
        title: const Text('Add Contact via Link'),
        content: SelectableText(
          'Peer ID: $peerId\n${addr != null ? "Addr: $addr\n\n" : ""}Add this peer to your contacts?',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialogCtx),
            child: Text(AppLocalizations.of(ctx)!.cancel),
          ),
          ElevatedButton(
            onPressed: () async {
              Navigator.pop(dialogCtx);
              try {
                final container = ProviderScope.containerOf(ctx, listen: false);
                final svc = container.read(rustServiceProvider);
                await svc.addContactFromQr(link);
                if (addr != null && addr.isNotEmpty) {
                  try {
                    await svc.connectToPeer(transportPeerId ?? peerId, addr);
                  } catch (_) {
                    // Contact import remains successful when transport setup
                    // is unavailable; the user can connect later.
                  }
                }
                if (ctx.mounted) {
                  ScaffoldMessenger.of(ctx).showSnackBar(
                    SnackBar(content: Text('Contact $peerId added!')),
                  );
                }
              } catch (error) {
                if (ctx.mounted) {
                  ScaffoldMessenger.of(ctx).showSnackBar(
                    SnackBar(content: Text('Add failed: $error')),
                  );
                }
              }
            },
            child: const Text('Add'),
          ),
        ],
      ),
    );
  } catch (_) {
    // Ignore malformed external links.
  }
}

Future<bool> _verifyAndroidIntegrity() async {
  if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return true;
  const channel = MethodChannel('ghost_sovereign/integrity');
  try {
    return await channel.invokeMethod<bool>('verifyIntegrity') ?? false;
  } catch (_) {
    return false;
  }
}

class _IntegrityBlockedApp extends StatelessWidget {
  const _IntegrityBlockedApp();

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      home: Scaffold(
        body: Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Text(
                  'Device integrity could not be verified. '
                  'This build cannot start until a trusted verifier is configured.',
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: 16),
                FilledButton(
                  onPressed: SystemNavigator.pop,
                  child: const Text('Exit'),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
