import 'dart:convert';
import 'package:http/http.dart' as http;

/// Offline phrase/word dictionary for fully on-device translation.
/// Expanded beyond greetings so everyday chat works without network.
/// Word-by-word fallback in [TranslationService.translate] covers the rest.
const Map<String, Map<String, String>> _offlineDict = {
  'es': {
    'hello': 'hola',
    'hi': 'hola',
    'hey': 'hola',
    'world': 'mundo',
    'thanks': 'gracias',
    'thank you': 'gracias',
    'goodbye': 'adiós',
    'bye': 'adiós',
    'good morning': 'buenos días',
    'good evening': 'buenas noches',
    'good night': 'buenas noches',
    'how are you': 'cómo estás',
    'please': 'por favor',
    'sorry': 'lo siento',
    'yes': 'sí',
    'no': 'no',
    'ok': 'vale',
    'okay': 'vale',
    'ghost': 'fantasma',
    'payment': 'pago',
    'invoice': 'factura',
    'money': 'dinero',
    'bot': 'bot',
    'message': 'mensaje',
    'call': 'llamada',
    'meeting': 'reunión',
    'today': 'hoy',
    'tomorrow': 'mañana',
    'now': 'ahora',
    'later': 'más tarde',
    'friend': 'amigo',
    'group': 'grupo',
    'channel': 'canal',
    'photo': 'foto',
    'video': 'vídeo',
    'voice': 'voz',
    'location': 'ubicación',
    'hello world': 'hola mundo',
    'good': 'bueno',
    'great': 'genial',
    'love': 'amor',
    'help': 'ayuda',
  },
  'fr': {
    'hello': 'bonjour',
    'hi': 'salut',
    'hey': 'salut',
    'world': 'monde',
    'thanks': 'merci',
    'thank you': 'merci',
    'goodbye': 'au revoir',
    'bye': 'salut',
    'good morning': 'bonjour',
    'good evening': 'bonsoir',
    'good night': 'bonne nuit',
    'how are you': 'comment ça va',
    'please': "s'il vous plaît",
    'sorry': 'désolé',
    'yes': 'oui',
    'no': 'non',
    'ok': "d'accord",
    'okay': "d'accord",
    'ghost': 'fantôme',
    'payment': 'paiement',
    'invoice': 'facture',
    'money': 'argent',
    'bot': 'bot',
    'message': 'message',
    'call': 'appel',
    'meeting': 'réunion',
    'today': "aujourd'hui",
    'tomorrow': 'demain',
    'now': 'maintenant',
    'later': 'plus tard',
    'friend': 'ami',
    'group': 'groupe',
    'channel': 'canal',
    'photo': 'photo',
    'video': 'vidéo',
    'voice': 'voix',
    'location': 'emplacement',
    'good': 'bon',
    'great': 'super',
    'love': 'amour',
    'help': 'aide',
  },
  'de': {
    'hello': 'hallo',
    'hi': 'hi',
    'world': 'welt',
    'thanks': 'danke',
    'thank you': 'danke',
    'goodbye': 'tschüss',
    'bye': 'tschüss',
    'good morning': 'guten Morgen',
    'good evening': 'guten Abend',
    'good night': 'gute Nacht',
    'how are you': 'wie geht es dir',
    'please': 'bitte',
    'sorry': 'entschuldigung',
    'yes': 'ja',
    'no': 'nein',
    'ok': 'ok',
    'okay': 'ok',
    'ghost': 'geist',
    'payment': 'zahlung',
    'invoice': 'rechnung',
    'money': 'geld',
    'message': 'nachricht',
    'call': 'anruf',
    'meeting': 'treffen',
    'today': 'heute',
    'tomorrow': 'morgen',
    'now': 'jetzt',
    'later': 'später',
    'friend': 'freund',
    'group': 'gruppe',
    'photo': 'foto',
    'video': 'video',
    'good': 'gut',
    'great': 'super',
    'love': 'liebe',
    'help': 'hilfe',
  },
  'ar': {
    'hello': 'مرحبا',
    'hi': 'أهلا',
    'hey': 'أهلا',
    'world': 'العالم',
    'thanks': 'شكرا',
    'thank you': 'شكرا لك',
    'goodbye': 'وداعا',
    'bye': 'باي',
    'good morning': 'صباح الخير',
    'good evening': 'مساء الخير',
    'good night': 'تصبح على خير',
    'how are you': 'كيف حالك',
    'please': 'من فضلك',
    'sorry': 'آسف',
    'yes': 'نعم',
    'no': 'لا',
    'ok': 'حسنا',
    'okay': 'حسنا',
    'ghost': 'شبح',
    'payment': 'دفعة',
    'invoice': 'فاتورة',
    'money': 'مال',
    'message': 'رسالة',
    'call': 'مكالمة',
    'meeting': 'اجتماع',
    'today': 'اليوم',
    'tomorrow': 'غدا',
    'now': 'الآن',
    'later': 'لاحقا',
    'friend': 'صديق',
    'group': 'مجموعة',
    'photo': 'صورة',
    'video': 'فيديو',
    'good': 'جيد',
    'great': 'رائع',
    'love': 'حب',
    'help': 'مساعدة',
  },
  'zh': {
    'hello': '你好',
    'hi': '嗨',
    'world': '世界',
    'thanks': '谢谢',
    'thank you': '谢谢你',
    'goodbye': '再见',
    'bye': '拜拜',
    'good morning': '早上好',
    'good evening': '晚上好',
    'good night': '晚安',
    'how are you': '你好吗',
    'please': '请',
    'sorry': '对不起',
    'yes': '是的',
    'no': '不是',
    'ok': '好的',
    'okay': '好的',
    'payment': '付款',
    'invoice': '发票',
    'money': '钱',
    'message': '消息',
    'call': '电话',
    'meeting': '会议',
    'today': '今天',
    'tomorrow': '明天',
    'now': '现在',
    'friend': '朋友',
    'group': '群组',
    'good': '好',
    'great': '太好了',
    'love': '爱',
    'help': '帮助',
  },
  'pt': {
    'hello': 'olá',
    'hi': 'oi',
    'world': 'mundo',
    'thanks': 'obrigado',
    'thank you': 'obrigado',
    'goodbye': 'adeus',
    'bye': 'tchau',
    'good morning': 'bom dia',
    'good evening': 'boa noite',
    'good night': 'boa noite',
    'how are you': 'como vai',
    'please': 'por favor',
    'sorry': 'desculpe',
    'yes': 'sim',
    'no': 'não',
    'ok': 'ok',
    'payment': 'pagamento',
    'invoice': 'fatura',
    'message': 'mensagem',
    'call': 'chamada',
    'meeting': 'reunião',
    'today': 'hoje',
    'tomorrow': 'amanhã',
    'now': 'agora',
    'friend': 'amigo',
    'group': 'grupo',
    'good': 'bom',
    'help': 'ajuda',
  },
  'ru': {
    'hello': 'привет',
    'hi': 'привет',
    'world': 'мир',
    'thanks': 'спасибо',
    'thank you': 'спасибо',
    'goodbye': 'до свидания',
    'bye': 'пока',
    'good morning': 'доброе утро',
    'good evening': 'добрый вечер',
    'good night': 'спокойной ночи',
    'how are you': 'как дела',
    'please': 'пожалуйста',
    'sorry': 'извините',
    'yes': 'да',
    'no': 'нет',
    'payment': 'платёж',
    'message': 'сообщение',
    'call': 'звонок',
    'today': 'сегодня',
    'tomorrow': 'завтра',
    'now': 'сейчас',
    'friend': 'друг',
    'group': 'группа',
    'good': 'хорошо',
    'help': 'помощь',
  },
};

/// Stopwords per language for detection scoring.
const Map<String, List<String>> _stopwords = {
  'en': [
    'the', 'and', 'you', 'that', 'with', 'have', 'this', 'will',
    'your', 'from', 'what', 'about', 'would', 'there', 'their',
  ],
  'fr': [
    'les', 'des', 'une', 'pour', 'dans', 'vous', 'avec', 'tout',
    'plus', 'nous', 'elle', 'ils', 'sont', 'cette', 'merci', 'bonjour',
  ],
  'es': [
    'los', 'las', 'una', 'para', 'como', 'pero', 'todo', 'esta',
    'gracias', 'hola', 'estás', 'porque', 'cuando', 'donde',
  ],
  'de': [
    'der', 'die', 'das', 'und', 'mit', 'für', 'nicht', 'eine',
    'sich', 'auch', 'danke', 'hallo', 'oder', 'wenn', 'dann',
  ],
  'pt': [
    'que', 'com', 'para', 'uma', 'como', 'mais', 'você', 'obrigado',
    'está', 'isso', 'pelo', 'quando',
  ],
};

class TranslationService {
  /// LibreTranslate endpoint when self-hosted (preferred, private).
  static const String _libreUrl =
      String.fromEnvironment('LIBRETRANSLATE_URL', defaultValue: '');

  /// Translate [text] to [targetLang] (BCP-47: 'en', 'es-ES', 'zh-Hans'...).
  ///
  /// Priority: user-configured LibreTranslate → on-device dictionary.
  /// Never throws for unsupported
  /// languages — returns the original text tagged with the language.
  static Future<String> translate(String text,
      {String targetLang = 'en'}) async {
    if (text.trim().isEmpty) throw ArgumentError('Text cannot be empty');
    if (targetLang.trim().isEmpty) {
      throw ArgumentError('Target language cannot be empty');
    }
    final lang = normalizeLang(targetLang);
    if (lang == 'en') return text;

    // 1) Self-hosted LibreTranslate (private, preferred).
    if (_libreUrl.isNotEmpty) {
      final remote = await _libreTranslate(text, lang);
      if (remote != null) return remote;
    }

    // 2) On-device dictionary fallback. Message text never goes to a shared
    // translation provider; configure a user-owned LibreTranslate endpoint
    // explicitly when remote translation is acceptable.
    return _dictionary(text, lang);
  }

  /// Normalize BCP-47 variants to the dictionary/primary key:
  /// 'es-ES' → 'es', 'zh_Hans' → 'zh', 'PT-br' → 'pt'.
  static String normalizeLang(String tag) {
    return tag.trim().split(RegExp(r'[-_]')).first.toLowerCase();
  }

  static Future<String?> _libreTranslate(String text, String lang) async {
    try {
      final resp = await http
          .post(Uri.parse('$_libreUrl/translate'),
              headers: {'Content-Type': 'application/json'},
              body: jsonEncode({
                'q': text,
                'source': 'auto',
                'target': lang,
                'format': 'text',
              }))
          .timeout(const Duration(seconds: 5));
      if (resp.statusCode == 200) {
        final data = jsonDecode(resp.body) as Map<String, dynamic>;
        final translated = data['translatedText'] as String?;
        if (translated != null && translated.isNotEmpty) return translated;
      }
    } catch (e) {
      final _ = e;
    }
    return null;
  }

  /// Pure offline translation used when both remote providers are
  /// unreachable. Exposed for tests and for airplane-mode UI badges.
  static String translateOffline(String text, {String targetLang = 'en'}) {
    if (text.trim().isEmpty) throw ArgumentError('Text cannot be empty');
    final lang = normalizeLang(targetLang);
    if (lang == 'en') return text;
    return _dictionary(text, lang);
  }

  static String _dictionary(String text, String lang) {
    final dict = _offlineDict[lang];
    if (dict != null) {
      final lower = text.toLowerCase().trim();
      if (dict.containsKey(lower)) return _preserveCase(text, dict[lower]!);
      // word-by-word fallback; unknown words are tagged, never dropped.
      final words = text.split(RegExp(r'\s+'));
      final translatedWords = words.map((w) {
        final match = RegExp(r'^([^A-Za-zÀ-ÿ\u0600-\u06FF\u4E00-\u9FFF]*)(.*?)([^A-Za-zÀ-ÿ\u0600-\u06FF\u4E00-\u9FFF]*)$')
            .firstMatch(w);
        final core = (match?.group(2) ?? w).toLowerCase();
        if (core.isNotEmpty && dict.containsKey(core)) {
          return w.replaceFirst(
              RegExp(RegExp.escape(match?.group(2) ?? w), caseSensitive: false),
              _preserveCase(match?.group(2) ?? w, dict[core]!));
        }
        if (core.isEmpty) return w;
        return '$w[$lang]';
      }).join(' ');
      return translatedWords;
    }

    return '$text [$lang]';
  }

  static String _preserveCase(String original, String translated) {
    if (original.isEmpty) return translated;
    if (original == original.toUpperCase() && original.length > 1) {
      return translated.toUpperCase();
    }
    if (original[0] == original[0].toUpperCase()) {
      return translated[0].toUpperCase() + translated.substring(1);
    }
    return translated;
  }

  static bool get isSupported => true;

  /// Supported offline target languages (dictionary-backed).
  static List<String> get offlineLanguages =>
      _offlineDict.keys.toList()..sort();

  /// Heuristic language identification: Unicode script ranges first
  /// (Arabic, CJK, Cyrillic, Devanagari), then stopword scoring for Latin
  /// scripts. Defaults to 'en'. Fast, dependency-free, deterministic.
  static String detectLanguage(String text) {
    if (text.trim().isEmpty) return 'en';
    if (RegExp(r'[\u0600-\u06FF]').hasMatch(text)) return 'ar';
    if (RegExp(r'[\u4E00-\u9FFF\u3040-\u30FF]').hasMatch(text)) return 'zh';
    if (RegExp(r'[\u0400-\u04FF]').hasMatch(text)) return 'ru';
    if (RegExp(r'[\u0900-\u097F]').hasMatch(text)) return 'hi';
    final words = text
        .toLowerCase()
        .split(RegExp(r'[^a-zà-ÿâêîôûäöüßçñ]+'))
        .where((w) => w.length > 1)
        .toList();
    if (words.isEmpty) return 'en';
    String best = 'en';
    int bestScore = 0;
    for (final entry in _stopwords.entries) {
      var score = 0;
      for (final w in words) {
        if (entry.value.contains(w)) score += w.length > 3 ? 2 : 1;
      }
      // French/Spanish accents are strong signals even with few stopwords.
      if (entry.key == 'fr' &&
          RegExp(r'[çèêëîïôûù]').hasMatch(text.toLowerCase())) {
        score += 2;
      }
      if (entry.key == 'es' &&
          RegExp(r'[ñ¿¡]').hasMatch(text.toLowerCase())) {
        score += 2;
      }
      if (entry.key == 'de' &&
          RegExp(r'[äöüß]').hasMatch(text.toLowerCase())) {
        score += 2;
      }
      if (score > bestScore) {
        bestScore = score;
        best = entry.key;
      }
    }
    return best;
  }
}
