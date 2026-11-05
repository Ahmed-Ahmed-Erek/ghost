import 'package:flutter_local_notifications/flutter_local_notifications.dart';

/// Used by [main.dart] for early init and by [PushNotificationService] for
/// local notifications when FCM wake-up is unavailable (P2P polling only).
class NotificationService {
  static final FlutterLocalNotificationsPlugin _plugin = FlutterLocalNotificationsPlugin();
  static bool _initialized = false;

  static FlutterLocalNotificationsPlugin get plugin => _plugin;

  static Future<void> initialize() async {
    if (_initialized) return;
    const androidSettings = AndroidInitializationSettings('@mipmap/ic_launcher');
    const iosSettings = DarwinInitializationSettings(
      requestAlertPermission: true,
      requestBadgePermission: true,
      requestSoundPermission: true,
    );
    const initSettings = InitializationSettings(android: androidSettings, iOS: iosSettings);
    try {
      await _plugin.initialize(
        initSettings,
        onDidReceiveNotificationResponse: _onTap,
      );
      await _createChannels();
      _initialized = true;
    } catch (e) {
      rethrow;
    }
  }

  static Future<void> _createChannels() async {
    const msgChannel = AndroidNotificationChannel(
      'ghost_messages',
      'Ghost Messages',
      description: 'New encrypted messages',
      importance: Importance.high,
      playSound: true,
    );
    const callChannel = AndroidNotificationChannel(
      'ghost_calls',
      'Ghost Calls',
      description: 'Incoming voice and video calls',
      importance: Importance.max,
      playSound: true,
    );
    const ghostChannel = AndroidNotificationChannel(
      'ghost_channel',
      'Ghost Notifications',
      description: 'General Ghost Sovereign notifications',
      importance: Importance.high,
    );
    final android = _plugin.resolvePlatformSpecificImplementation<AndroidFlutterLocalNotificationsPlugin>();
    await android?.createNotificationChannel(msgChannel);
    await android?.createNotificationChannel(callChannel);
    await android?.createNotificationChannel(ghostChannel);
  }

  static void _onTap(NotificationResponse response) {
    final action = response.actionId;
    if (action == 'reply' && response.input != null && response.input!.isNotEmpty) {
      // Inline reply is handled by PushNotificationService which has RustService; keep log here
    } else if (action == 'mark_read') {
    }
    // Router can handle payload via navigator; keep service agnostic.
  }

  static Future<void> showNotification(String title, String body, {String? payload, int id = 0}) async {
    if (!_initialized) await initialize();
    const androidDetails = AndroidNotificationDetails(
      'ghost_channel',
      'Ghost Notifications',
      importance: Importance.high,
      priority: Priority.high,
    );
    const iosDetails = DarwinNotificationDetails(presentAlert: true, presentBadge: true, presentSound: true);
    await _plugin.show(id, title, body, const NotificationDetails(android: androidDetails, iOS: iosDetails), payload: payload);
  }

  static Future<void> showMessageNotification({required String senderName, required String preview, String? payload, String? conversationId}) async {    if (!_initialized) await initialize();
    await _plugin.show(
      DateTime.now().millisecondsSinceEpoch % 100000,
      senderName,
      preview,
      NotificationDetails(
        android: AndroidNotificationDetails(
          'ghost_messages',
          'Ghost Messages',
          importance: Importance.high,
          priority: Priority.high,
          actions: [
            const AndroidNotificationAction('reply', 'Reply', inputs: [AndroidNotificationActionInput(label: 'Reply')]),
            const AndroidNotificationAction('mark_read', 'Mark as read'),
          ],
        ),
        iOS: const DarwinNotificationDetails(presentAlert: true, presentBadge: true, presentSound: true, categoryIdentifier: 'message'),
      ),
      payload: payload,
    );
  }

  static Future<void> cancelAll() async => _plugin.cancelAll();

  /// Tapping opens the app; Accept/Reject are handled in CallIncomingScreen.
  static Future<void> showIncomingCall({
    required String callerName,
    required String callId,
    required bool isVideo,
    String? payload,
  }) async {
    if (!_initialized) await initialize();
    final title = isVideo ? 'Incoming video call' : 'Incoming voice call';
    await _plugin.show(
      callId.hashCode % 100000,
      title,
      'From $callerName — tap to answer',
      NotificationDetails(
        android: AndroidNotificationDetails(
          'ghost_calls',
          'Ghost Calls',
          importance: Importance.max,
          priority: Priority.max,
          fullScreenIntent: true,
          category: AndroidNotificationCategory.call,
          actions: const [
            AndroidNotificationAction('answer', 'Answer'),
            AndroidNotificationAction('reject', 'Reject'),
          ],
        ),
        iOS: const DarwinNotificationDetails(
          presentAlert: true,
          presentBadge: true,
          presentSound: true,
          categoryIdentifier: 'call',
        ),
      ),
      payload: payload ?? callId,
    );
  }

  static Future<void> cancelCall(String callId) async {
    try {
      await _plugin.cancel(callId.hashCode % 100000);
    } catch (_) {
      final _ = null;
    }
  }
}
