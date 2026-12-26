// lib/app.dart
import 'dart:async';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'providers/auth_provider.dart';
import 'providers/theme_provider.dart';
import 'services/push_notification_service.dart';
import 'screens/onboarding/welcome_screen.dart';
import 'screens/home_shell.dart';
import 'screens/lock/lock_screen.dart';
import 'screens/messages/saved_messages_screen.dart';
import 'screens/search/advanced_search_screen.dart';
import 'screens/calls/group_calls_screen.dart';
import 'screens/messages/message_threads_screen.dart';
import 'screens/messages/pinned_messages_screen.dart';
import 'main.dart';

class PushNotificationBootstrap extends ConsumerStatefulWidget {
  final Widget child;

  const PushNotificationBootstrap({super.key, required this.child});

  @override
  ConsumerState<PushNotificationBootstrap> createState() =>
      _PushNotificationBootstrapState();
}

class _PushNotificationBootstrapState
    extends ConsumerState<PushNotificationBootstrap> {
  bool _started = false;

  @override
  Widget build(BuildContext context) {
    if (!_started && ref.watch(authProvider) == AuthState.authenticated) {
      _started = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        unawaited(
          ref.read(pushNotificationServiceProvider).initialize().catchError(
            (_, _) {},
          ),
        );
      });
    }
    return widget.child;
  }
}

class SovereignApp extends ConsumerWidget {
  const SovereignApp({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = ref.watch(themeProvider);
    final authState = ref.watch(authProvider);
    return MaterialApp(
      title: 'Ghost Sovereign',
      builder: (context, child) => MaterialUiCompatibilityBridge(child: child!),
      theme: theme,
      debugShowCheckedModeBanner: false,
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      navigatorKey: ghostNavigatorKey,
      home: switch (authState) {
        AuthState.authenticated => const LockScreen(child: HomeShell()),
        AuthState.onboarding => const WelcomeScreen(),
        AuthState.uninitialized => const Scaffold(
          body: Center(child: CircularProgressIndicator()),
        ),
        AuthState.error => const _ProfileLoadErrorScreen(),
      },
      routes: {
        '/saved-messages': (context) => const SavedMessagesScreen(),
        '/advanced-search': (context) => const AdvancedSearchScreen(),
        '/group-calls': (context) => const GroupCallsScreen(),
        '/message-threads': (context) {
          final args =
              ModalRoute.of(context)?.settings.arguments
                  as Map<String, dynamic>?;
          final conversationId = args?['conversationId'];
          return MessageThreadsScreen(
            conversationId: conversationId is String ? conversationId : '',
          );
        },
        '/pinned-messages': (context) {
          final args =
              ModalRoute.of(context)?.settings.arguments
                  as Map<String, dynamic>?;
          final conversationId = args?['conversationId'];
          final peerName = args?['peerName'];
          return PinnedMessagesScreen(
            conversationId: conversationId is String ? conversationId : '',
            peerName: peerName is String ? peerName : 'Chat',
          );
        },
      },
    );
  }
}

class _ProfileLoadErrorScreen extends ConsumerWidget {
  const _ProfileLoadErrorScreen();

  @override
  Widget build(BuildContext context, WidgetRef ref) => Scaffold(
    body: Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Text(
              'Unable to load the stored identity. Creating a new identity is '
              'disabled until this problem is resolved.',
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 16),
            FilledButton(
              onPressed: () => ref.read(authProvider.notifier).retryInit(),
              child: const Text('Retry'),
            ),
          ],
        ),
      ),
    ),
  );
}
