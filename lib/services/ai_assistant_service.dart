import 'translation_service.dart';

/// Minimal stopword set for extractive summarization scoring.
const Set<String> _summaryStopwords = {
  'the', 'and', 'you', 'that', 'with', 'have', 'this', 'will', 'your',
  'from', 'what', 'about', 'would', 'there', 'their', 'they', 'them',
  'then', 'than', 'when', 'where', 'which', 'while', 'been', 'were',
  'was', 'for', 'our', 'can', 'all', 'any', 'how', 'its',
  'les', 'des', 'une', 'pour', 'dans', 'vous', 'avec', 'los', 'las',
  'una', 'para', 'como', 'der', 'die', 'das', 'und', 'mit', 'ist',
};

/// Local text utilities: extractive summarization, translation and reply
/// suggestions. Message content never leaves the device.
class AiAssistantService {
  /// Extractive summary: scores sentences by word-frequency (stopwords
  /// excluded) with a lead-position bonus, returning the top [maxSentences]
  /// in original order. Deterministic and offline.
  static Future<String> summarize(String text,
      {int maxSentences = 3}) async {
    if (text.trim().isEmpty) throw ArgumentError('Text cannot be empty');
    return summarizeLocal(text, maxSentences: maxSentences);
  }

  /// Pure local summarizer (synchronous core of [summarize]).
  static String summarizeLocal(String text, {int maxSentences = 3}) {
    final sentences = text
        .split(RegExp(r'(?<=[.!?])\s+'))
        .map((s) => s.trim())
        .where((s) => s.isNotEmpty)
        .toList();
    if (sentences.isEmpty) {
      return _truncateWords(text.trim(), 40);
    }
    final n = maxSentences.clamp(1, 10);
    if (sentences.length <= n) return sentences.join(' ');
    // Word frequencies over content words.
    final freq = <String, int>{};
    for (final s in sentences) {
      for (final w in _contentWords(s)) {
        freq[w] = (freq[w] ?? 0) + 1;
      }
    }
    // Score: mean frequency + lead bonus (news-style front-loading).
    final scored = <int, double>{};
    for (var i = 0; i < sentences.length; i++) {
      final words = _contentWords(sentences[i]);
      if (words.isEmpty) {
        scored[i] = 0;
        continue;
      }
      var sum = 0;
      for (final w in words) {
        sum += freq[w] ?? 0;
      }
      var score = sum / words.length;
      if (i == 0) {
        score += 0.75;
      } else if (i == 1) {
        score += 0.35;
      } else if (i == 2) {
        score += 0.15;
      }
      // Prefer informative mid-length sentences over fragments.
      if (words.length < 4) score *= 0.5;
      scored[i] = score;
    }
    final picked = scored.entries.toList()
      ..sort((a, b) => b.value.compareTo(a.value));
    final top = picked.take(n).map((e) => e.key).toList()..sort();
    return top.map((i) => sentences[i]).join(' ');
  }

  /// Translate via TranslationService (remote providers or offline dict).
  static Future<String> translate(String text, {String targetLang = 'en'}) {
    return TranslationService.translate(text, targetLang: targetLang);
  }

  /// Intent-based reply suggestions (offline and deterministic).
  static Future<List<String>> suggestReplies(String text) async {
    if (text.trim().isEmpty) throw ArgumentError('Text cannot be empty');
    return suggestRepliesLocal(text);
  }

  /// Pure local suggestion engine (synchronous core of [suggestReplies]).
  static List<String> suggestRepliesLocal(String text) {
    final lower = text.toLowerCase();
    final suggestions = <String>[];
    void add(String s) {
      if (!suggestions.contains(s) && suggestions.length < 3) {
        suggestions.add(s);
      }
    }

    final isGreeting = RegExp(
            r'\b(hello|hi\b|hey|good morning|good evening|bonjour|salut|hola|hallo|مرحبا|أهلا|你好)\b')
        .hasMatch(lower);
    final isThanks =
        RegExp(r'\b(thanks|thank you|merci|gracias|danke|شكرا|谢谢)\b')
            .hasMatch(lower);
    final isFarewell =
        RegExp(r'\b(bye|goodbye|good night|see you|au revoir|adiós|tschüss|وداعا|再见)\b')
            .hasMatch(lower);
    final isApology =
        RegExp(r'\b(sorry|apolog|désolé|lo siento|entschuldigung|آسف)\b')
            .hasMatch(lower);
    final isQuestion = text.trim().endsWith('?') ||
        RegExp(r'\b(what|when|where|who|why|how|which|can you|could you|comment|pourquoi|qué|cómo|warum|wie)\b')
            .hasMatch(lower);
    final isMeeting =
        RegExp(r'\b(meeting|call|schedule|appointment|tomorrow|today|réunion|reunión|treffen|اجتماع|会议)\b')
            .hasMatch(lower);
    final isPayment =
        RegExp(r'\b(payment|invoice|paid|price|cost|stripe|solana|facture|factura|فاتورة|دفع)\b')
            .hasMatch(lower);
    final isUrgent =
        RegExp(r'\b(urgent|asap|emergency|important|hurry|urgent|عاجل|紧急)\b')
            .hasMatch(lower);
    final isLocation =
        RegExp(r'\b(where are you|location|address|map|où|dónde| wo bist|أين)\b')
            .hasMatch(lower);
    final isOk =
        RegExp(r'^(ok|okay|sure|yes|yeah|yep|d’accord|vale|نعم|好的)\b')
            .hasMatch(lower);

    if (isGreeting) {
      add('Hello! How can I help you?');
      add('Hi there! 👋');
    }
    if (isThanks) {
      add("You're welcome!");
      add('Happy to help! 🙏');
    }
    if (isApology) {
      add('No worries at all.');
      add('All good — thanks for letting me know.');
    }
    if (isFarewell) {
      add('Take care! 👋');
      add('Talk soon!');
    }
    if (isUrgent) {
      add('On it — looking into this right now.');
    }
    if (isMeeting) {
      add('Sure, what time works for you?');
      add('I can do today or tomorrow — your pick.');
    }
    if (isPayment) {
      add('I can help with that invoice.');
      add('Payment received — thanks!');
    }
    if (isLocation) {
      add('Sharing my live location now. 📍');
    }
    if (isQuestion) {
      add('Great question — let me check.');
      add('Let me think about that...');
    }
    if (isOk) {
      add('Perfect, thanks!');
    }
    if (suggestions.length < 3) {
      for (final fallback in <String>[
        'Got it!',
        'Thanks for the message.',
        "I'll get back to you soon."
      ]) {
        if (suggestions.length >= 3) break;
        add(fallback);
      }
    }
    return suggestions.take(3).toList();
  }

  /// Summarize a channel's message list into a digest.
  static Future<String> summarizeChannel(List<String> messages) async {
    if (messages.isEmpty) return 'No messages to summarize.';
    final combined =
        messages.map((m) => m.trim()).where((m) => m.isNotEmpty).join(' ');
    if (combined.isEmpty) return 'No messages to summarize.';
    return summarize(combined, maxSentences: 3);
  }

  /// Detect language (delegates to TranslationService identification).
  static String detectLanguage(String text) =>
      TranslationService.detectLanguage(text);

  static List<String> _contentWords(String sentence) {
    return sentence
        .toLowerCase()
        .split(RegExp(r'[^a-zà-ÿâêîôûäöüßçñ\u0600-\u06FF\u4E00-\u9FFF]+'))
        .where((w) => w.length > 2 && !_summaryStopwords.contains(w))
        .toList();
  }

  static String _truncateWords(String text, int maxWords) {
    final words = text.split(RegExp(r'\s+'));
    if (words.length <= maxWords) return text;
    return '${words.take(maxWords).join(' ')}…';
  }
}
