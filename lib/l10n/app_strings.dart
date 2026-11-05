import 'package:flutter_riverpod/flutter_riverpod.dart';

/// Full ARB + flutter_localizations is roadmap; this removes the
/// hardcoded-English-only blocker with a typed string table for 6 locales.
/// Usage: ref.watch(localeProvider) + AppStrings.of(locale).get('key').
enum AppLocale { en, es, fr, ar, de, zh }

final localeProvider = StateProvider<AppLocale>((ref) => AppLocale.en);

class AppStrings {
  final AppLocale locale;
  const AppStrings(this.locale);

  static AppStrings of(AppLocale locale) => AppStrings(locale);

  static const Map<String, Map<AppLocale, String>> _t = {
    'appTitle': {
      AppLocale.en: 'Ghost Sovereign',
      AppLocale.es: 'Ghost Soberano',
      AppLocale.fr: 'Ghost Souverain',
      AppLocale.ar: 'غوست سيفرين',
      AppLocale.de: 'Ghost Souverän',
      AppLocale.zh: 'Ghost 主权',
    },
    'chats': {
      AppLocale.en: 'Chats',
      AppLocale.es: 'Chats',
      AppLocale.fr: 'Discussions',
      AppLocale.ar: 'الدردشات',
      AppLocale.de: 'Chats',
      AppLocale.zh: '聊天',
    },
    'messageHint': {
      AppLocale.en: 'Message',
      AppLocale.es: 'Mensaje',
      AppLocale.fr: 'Message',
      AppLocale.ar: 'رسالة',
      AppLocale.de: 'Nachricht',
      AppLocale.zh: '消息',
    },
    'online': {
      AppLocale.en: 'Online',
      AppLocale.es: 'En línea',
      AppLocale.fr: 'En ligne',
      AppLocale.ar: 'متصل',
      AppLocale.de: 'Online',
      AppLocale.zh: '在线',
    },
    'offline': {
      AppLocale.en: 'Offline',
      AppLocale.es: 'Desconectado',
      AppLocale.fr: 'Hors ligne',
      AppLocale.ar: 'غير متصل',
      AppLocale.de: 'Offline',
      AppLocale.zh: '离线',
    },
    'settings': {
      AppLocale.en: 'Settings',
      AppLocale.es: 'Ajustes',
      AppLocale.fr: 'Paramètres',
      AppLocale.ar: 'الإعدادات',
      AppLocale.de: 'Einstellungen',
      AppLocale.zh: '设置',
    },
    'appearance': {
      AppLocale.en: 'Appearance',
      AppLocale.es: 'Apariencia',
      AppLocale.fr: 'Apparence',
      AppLocale.ar: 'المظهر',
      AppLocale.de: 'Darstellung',
      AppLocale.zh: '外观',
    },
    'language': {
      AppLocale.en: 'Language',
      AppLocale.es: 'Idioma',
      AppLocale.fr: 'Langue',
      AppLocale.ar: 'اللغة',
      AppLocale.de: 'Sprache',
      AppLocale.zh: '语言',
    },
  };

  String get(String key) => _t[key]?[locale] ?? _t[key]?[AppLocale.en] ?? key;

  String get appTitle => get('appTitle');
  String get chats => get('chats');
  String get messageHint => get('messageHint');
  String get online => get('online');
  String get offline => get('offline');
  String get settings => get('settings');
}

extension AppLocaleExt on AppLocale {
  String get label {
    switch (this) {
      case AppLocale.en:
        return 'English';
      case AppLocale.es:
        return 'Español';
      case AppLocale.fr:
        return 'Français';
      case AppLocale.ar:
        return 'العربية';
      case AppLocale.de:
        return 'Deutsch';
      case AppLocale.zh:
        return '中文';
    }
  }

  bool get isRtl => this == AppLocale.ar;
}
