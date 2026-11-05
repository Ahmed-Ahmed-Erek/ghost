import 'dart:async';
import 'dart:convert';
import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

final pushNotificationServiceProvider = Provider<PushNotificationService>((
  ref,
) {
  final service = PushNotificationService(ref.read(rustServiceProvider));
  ref.onDispose(service.dispose);
  return service;
});

class PushNotificationService {
  final RustService _rustService;
  final FlutterLocalNotificationsPlugin _localNotifications =
      FlutterLocalNotificationsPlugin();
  FirebaseMessaging? _firebaseMessaging;
  String? _fcmToken;
  StreamController<RemoteMessage>? _messageController;
  StreamSubscription<String>? _tokenRefreshSubscription;
  StreamSubscription<RemoteMessage>? _foregroundMessageSubscription;
  StreamSubscription<RemoteMessage>? _notificationTapSubscription;
  bool _initialized = false;

  PushNotificationService(this._rustService);

  Stream<RemoteMessage> get messageStream =>
      _messageController?.stream ?? const Stream.empty();

  String? get fcmToken => _fcmToken;

  Future<void> initialize() async {
    if (_initialized) return;
    _initialized = true;
    _messageController = StreamController<RemoteMessage>.broadcast();

    await _initializeLocalNotifications();
    await _initializeFirebaseMessaging();
    if (_firebaseMessaging != null) {
      await _setupMessageHandlers();
    } else {
    }
  }

  Future<void> _initializeLocalNotifications() async {
    const androidSettings = AndroidInitializationSettings(
      '@mipmap/ic_launcher',
    );
    const iosSettings = DarwinInitializationSettings(
      requestAlertPermission: true,
      requestBadgePermission: true,
      requestSoundPermission: true,
    );

    const initSettings = InitializationSettings(
      android: androidSettings,
      iOS: iosSettings,
    );

    await _localNotifications.initialize(
      initSettings,
      onDidReceiveNotificationResponse: _onNotificationTap,
    );

    await _createNotificationChannels();
  }

  Future<void> _createNotificationChannels() async {
    const channel = AndroidNotificationChannel(
      'ghost_calls',
      'Ghost Calls',
      description: 'Incoming voice and video calls',
      importance: Importance.max,
      playSound: true,
    );
    await _localNotifications
        .resolvePlatformSpecificImplementation<
          AndroidFlutterLocalNotificationsPlugin
        >()
        ?.createNotificationChannel(channel);

    const msgChannel = AndroidNotificationChannel(
      'ghost_messages',
      'Ghost Messages',
      description: 'New encrypted messages',
      importance: Importance.high,
      playSound: true,
    );
    await _localNotifications
        .resolvePlatformSpecificImplementation<
          AndroidFlutterLocalNotificationsPlugin
        >()
        ?.createNotificationChannel(msgChannel);
  }

  Future<void> _initializeFirebaseMessaging() async {
    try {
      _firebaseMessaging = FirebaseMessaging.instance;
      _tokenRefreshSubscription = _firebaseMessaging!.onTokenRefresh.listen((
        token,
      ) {
        _fcmToken = token;
        unawaited(_registerPushToken(token));
      });

      await _firebaseMessaging!.setForegroundNotificationPresentationOptions(
        alert: true,
        badge: true,
        sound: true,
      );

      final settings = await _firebaseMessaging!.requestPermission(
        alert: true,
        badge: true,
        sound: true,
        provisional: false,
      );

      if (settings.authorizationStatus == AuthorizationStatus.authorized) {
        _fcmToken = await _firebaseMessaging!.getToken();
        // Tokens are credentials; never include them in application logs.
        if (_fcmToken != null && _fcmToken!.isNotEmpty) {
          await _registerPushToken(_fcmToken!);
        }
      } else {
      }
    } catch (e) {
      // FCM wake-up requires google-services.json from FIREBASE_JSON_B64 (user-provided, see README).
      // No NTFY fallback — P2P inbox polling handles offline delivery.
    }
  }

  Future<void> _registerPushToken(String token) async {
    try {
      await _rustService.registerPushToken(token);
    } catch (error) {
      final _ = error;
    }
  }

  Future<void> _setupMessageHandlers() async {
    _foregroundMessageSubscription = FirebaseMessaging.onMessage.listen(
      _handleForegroundMessage,
    );
    _notificationTapSubscription = FirebaseMessaging.onMessageOpenedApp.listen(
      _handleNotificationTap,
    );
    FirebaseMessaging.onBackgroundMessage(_firebaseMessagingBackgroundHandler);
  }

  void _handleForegroundMessage(RemoteMessage message) {
    _messageController?.add(message);
    _showLocalNotification(message);
  }

  void _handleNotificationTap(RemoteMessage message) {
    _messageController?.add(message);
    _handleNotificationAction(message);
  }

  void _onNotificationTap(NotificationResponse response) {
    // P0: handle inline reply / mark_read actions
    if (response.actionId == 'reply' &&
        response.input != null &&
        response.input!.isNotEmpty) {
      final replyText = response.input!;
      try {
        final decoded = response.payload == null
            ? <String, dynamic>{}
            : jsonDecode(response.payload!);
        if (decoded is! Map<String, dynamic>) {
          throw const FormatException('Notification payload must be an object');
        }
        final data = decoded;
        final peerId =
            (data['peerId'] ?? data['senderId'] ?? data['conversationId'])
                as String? ??
            '';
        if (peerId.isNotEmpty) {
          _rustService.sendTextAction(peerId, replyText);
        }
      } catch (e) {
        final _ = e;
      }
      return;
    }
    if (response.actionId == 'mark_read') {
      try {
        final data = response.payload != null
            ? jsonDecode(response.payload!) as Map<String, dynamic>
            : <String, dynamic>{};
        final peerId =
            (data['peerId'] ?? data['conversationId']) as String? ?? '';
        if (peerId.isNotEmpty) {
          unawaited(_rustService.markConversationRead(peerId));
        }
      } catch (_) {
        final _ = null;
      }
      return;
    }
    if (response.payload != null) {
      try {
        final decoded = jsonDecode(response.payload!);
        if (decoded is! Map<String, dynamic>) {
          throw const FormatException('Notification payload must be an object');
        }
        _handleNotificationAction(_remoteMessageFromMap(decoded));
      } catch (e) {
        final _ = e;
      }
    }
  }

  void _handleNotificationAction(RemoteMessage message) {
    final data = message.data;
    final type = data['type'] as String?;

    switch (type) {
      case 'incoming_call':
        _handleIncomingCall(data);
        break;
      case 'message':
        _handleNewMessage(data);
        break;
      default:
        break;
    }
  }

  void _handleIncomingCall(Map<String, dynamic> data) {
    final callId = data['callId'] as String?;
    final peerName = data['peerName'] as String?;
    final isVideo = data['isVideo'] as bool? ?? false;

    if (callId != null && peerName != null) {
      _showCallNotification(callId, peerName, isVideo);
    }
  }

  void _handleNewMessage(Map<String, dynamic> data) {
    _showMessageNotification(data);
  }

  void _showLocalNotification(RemoteMessage message) {
    final notification = message.notification;
    if (notification != null) {
      _localNotifications.show(
        notification.hashCode,
        notification.title,
        notification.body,
        const NotificationDetails(
          android: AndroidNotificationDetails(
            'ghost_messages',
            'Ghost Messages',
            channelDescription: 'New encrypted messages',
            importance: Importance.high,
            priority: Priority.high,
          ),
          iOS: DarwinNotificationDetails(
            presentAlert: true,
            presentBadge: true,
            presentSound: true,
          ),
        ),
        payload: jsonEncode(message.data),
      );
    }
  }

  void _showCallNotification(String callId, String peerName, bool isVideo) {
    _localNotifications.show(
      callId.hashCode,
      'Incoming ${isVideo ? 'Video' : 'Voice'} Call',
      '$peerName is calling...',
      NotificationDetails(
        android: AndroidNotificationDetails(
          'ghost_calls',
          'Ghost Calls',
          channelDescription: 'Incoming voice and video calls',
          importance: Importance.max,
          priority: Priority.max,
          fullScreenIntent: true,
          category: AndroidNotificationCategory.call,
          actions: [
            const AndroidNotificationAction(
              'accept',
              'Accept',
              showsUserInterface: true,
            ),
            const AndroidNotificationAction(
              'decline',
              'Decline',
              showsUserInterface: false,
            ),
          ],
        ),
        iOS: DarwinNotificationDetails(
          presentAlert: true,
          presentBadge: true,
          presentSound: true,
          categoryIdentifier: 'call',
        ),
      ),
      payload: jsonEncode({
        'type': 'incoming_call',
        'callId': callId,
        'peerName': peerName,
        'isVideo': isVideo,
      }),
    );
  }

  void _showMessageNotification(Map<String, dynamic> data) {
    final senderName = data['senderName'] as String? ?? 'Unknown';
    final preview = data['preview'] as String? ?? 'New message';

    _localNotifications.show(
      DateTime.now().millisecondsSinceEpoch % 100000,
      senderName,
      preview,
      NotificationDetails(
        android: const AndroidNotificationDetails(
          'ghost_messages',
          'Ghost Messages',
          channelDescription: 'New encrypted messages',
          importance: Importance.high,
          priority: Priority.high,
          actions: [
            AndroidNotificationAction(
              'reply',
              'Reply',
              inputs: [AndroidNotificationActionInput(label: 'Reply')],
            ),
            AndroidNotificationAction('mark_read', 'Mark as read'),
          ],
        ),
        iOS: const DarwinNotificationDetails(
          presentAlert: true,
          presentBadge: true,
          presentSound: true,
          categoryIdentifier: 'message',
        ),
      ),
      payload: jsonEncode(data),
    );
  }

  /// Send FCM wake-up signal — WAKE-UP ONLY, never message content.
  /// P2P carries the ciphertext; FCM only tells the other device to poll its inbox/DHT.
  Future<void> sendEncryptedPushNotification({
    required String targetToken,
    required String encryptedPayload,
    required String notificationType,
    Map<String, dynamic>? additionalData,
  }) async {
    // encryptedPayload is IGNORED for FCM — see rust/src/api.rs send_push_notification.
    // Kept for API compat but never transmitted via FCM.
    if (encryptedPayload.isNotEmpty) {
    }
    try {
      await _rustService.sendPushNotification(
        targetToken: targetToken,
        encryptedPayload: '', // wake-up only — never send ciphertext via FCM
        notificationType: notificationType == 'message'
            ? 'wakeup'
            : notificationType,
        additionalData: additionalData ?? {},
      );
    } catch (_) {
      throw Exception('Failed to send wake-up');
    }
  }

  /// Convenience: send pure wake-up (no payload).
  Future<void> sendWakeUp({required String targetToken}) async {
    await sendEncryptedPushNotification(
      targetToken: targetToken,
      encryptedPayload: '',
      notificationType: 'wakeup',
    );
  }

  Future<void> dispose() async {
    await _tokenRefreshSubscription?.cancel();
    await _foregroundMessageSubscription?.cancel();
    await _notificationTapSubscription?.cancel();
    await _messageController?.close();
    _messageController = null;
  }

  RemoteMessage _remoteMessageFromMap(Map<String, dynamic> map) {
    final data = map['data'];
    if (data != null && data is! Map) {
      throw const FormatException('Notification data must be an object');
    }
    final notification = map['notification'];
    if (notification != null && notification is! Map) {
      throw const FormatException('Notification details must be an object');
    }
    final dataMap = data is Map
        ? Map<String, dynamic>.from(data)
        : const <String, dynamic>{};
    final notificationMap = notification is Map
        ? Map<String, dynamic>.from(notification)
        : const <String, dynamic>{};
    return RemoteMessage(
      messageId: map['messageId'] as String?,
      data: Map<String, String>.from(
        dataMap.map((key, value) => MapEntry(key.toString(), value.toString())),
      ),
      notification: notification != null
          ? _remoteNotificationFromMap(notificationMap)
          : null,
    );
  }

  RemoteNotification _remoteNotificationFromMap(Map<String, dynamic> map) {
    return RemoteNotification(
      title: map['title'] as String?,
      body: map['body'] as String?,
    );
  }
}

@pragma('vm:entry-point')
Future<void> _firebaseMessagingBackgroundHandler(RemoteMessage message) async {
  // Background isolate — FCM wake-up only. Do NOT expect ciphertext here.
  // Payload contains only {type: "wakeup", timestamp} — actual message is fetched via P2P.
  // P0: best-effort trigger P2P poll via Rust mailbox if isolate has initialized Rust.
  // In practice the Dart inbox poll (750ms) resumes on foreground; this handler
  // also shows a heads-up so user knows a message is waiting even before poll.
  try {
    // Show placeholder notification to wake user; content remains P2P (no ciphertext)
    final plugin = FlutterLocalNotificationsPlugin();
    const android = AndroidInitializationSettings('@mipmap/ic_launcher');
    const ios = DarwinInitializationSettings();
    await plugin.initialize(
      const InitializationSettings(android: android, iOS: ios),
    );
    await plugin.show(
      DateTime.now().millisecondsSinceEpoch % 100000,
      'Ghost Sovereign',
      'New message waiting — open app to fetch via P2P',
      const NotificationDetails(
        android: AndroidNotificationDetails(
          'ghost_messages',
          'Ghost Messages',
          importance: Importance.high,
          priority: Priority.high,
        ),
        iOS: DarwinNotificationDetails(
          presentAlert: true,
          presentBadge: true,
          presentSound: true,
        ),
      ),
    );
  } catch (_) {
    final _ = null;
  }
}
