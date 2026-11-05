// lib/providers/settings_provider.dart
import 'package:flutter_riverpod/flutter_riverpod.dart';

final settingsProvider = NotifierProvider<SettingsNotifier, Map<String, dynamic>>(SettingsNotifier.new);

class SettingsNotifier extends Notifier<Map<String, dynamic>> {
  @override
  Map<String, dynamic> build() => {
    'notificationsEnabled': true,
    'autoDownloadMedia': false,
    'lockTimerMinutes': 5,
    'useBiometric': true,
    'defaultSelfDestructSeconds': 0,
    'hideSenderInNotifications': false,
    'themeMode': 'dark',
    'chatWallpaper': '',
    'customNotificationSounds': <String, String>{},
  };

  void toggleNotification(bool v) => state = {...state, 'notificationsEnabled': v};
  void setAutoDownload(bool v) => state = {...state, 'autoDownloadMedia': v};
  void setLockTimer(int m) => state = {...state, 'lockTimerMinutes': m};
  void setBiometric(bool v) => state = {...state, 'useBiometric': v};
  void setDefaultSelfDestruct(int s) => state = {...state, 'defaultSelfDestructSeconds': s};
  void setHideSender(bool v) => state = {...state, 'hideSenderInNotifications': v};
  void setChatWallpaper(String path) => state = {...state, 'chatWallpaper': path};
  void setCustomSound(String peerId, String sound) {
    final storedSounds = state['customNotificationSounds'];
    if (storedSounds is! Map) {
      throw StateError('Custom notification sounds setting is invalid');
    }
    final sounds = Map<String, String>.from(storedSounds);
    sounds[peerId] = sound;
    state = {...state, 'customNotificationSounds': sounds};
  }
}
