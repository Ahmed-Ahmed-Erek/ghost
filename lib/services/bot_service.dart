import 'package:ghost_sovereign/src/rust/api.dart' as rust;
import 'package:ghost_sovereign/src/rust/api/bots.dart' as rust_bots;

/// Dart wrapper for Rust Bot Platform.
/// Provides register bot, send command, list bots. Falls back to local cache if Rust not init.

class BotCommandModel {
  final String name;
  final String description;
  final String permission;
  const BotCommandModel({
    required this.name,
    required this.description,
    this.permission = 'any',
  });
}

class BotModel {
  final String botId;
  final String name;
  final String token;
  final String ownerId;
  final List<BotCommandModel> commands;
  final bool isActive;
  const BotModel({
    required this.botId,
    required this.name,
    required this.token,
    required this.ownerId,
    this.commands = const [],
    this.isActive = true,
  });
}

class BotService {
  static final Map<String, BotModel> _cache = {};

  /// Register a new bot. Optionally provide a custom token.
  static Future<BotModel> registerBot(String name, {String? token}) async {
    if (name.trim().isEmpty) throw ArgumentError('Bot name cannot be empty');
    final bot = await rust_bots.createBot(name: name.trim(), token: token);
    final model = BotModel(
      botId: bot.botId,
      name: bot.name,
      token: bot.token,
      ownerId: bot.ownerId,
      commands: bot.commands
          .map(
            (command) => BotCommandModel(
              name: command.name,
              description: command.description,
              permission: command.permission,
            ),
          )
          .toList(),
      isActive: bot.isActive,
    );
    _cache[model.botId] = model;
    return model;
  }

  static Future<List<BotModel>> listBots() async {
    try {
      final bots = await rust_bots.listBots();
      final mapped = bots
          .map(
            (bot) => BotModel(
              botId: bot.botId,
              name: bot.name,
              token: bot.token,
              ownerId: bot.ownerId,
              commands: bot.commands
                  .map(
                    (command) => BotCommandModel(
                      name: command.name,
                      description: command.description,
                      permission: command.permission,
                    ),
                  )
                  .toList(),
              isActive: bot.isActive,
            ),
          )
          .toList();
      for (final bot in mapped) {
        _cache[bot.botId] = bot;
      }
      return mapped;
    } catch (_) {
      if (_cache.isEmpty) rethrow;
      return _cache.values.toList();
    }
  }

  static Future<void> deleteBot(String botId) async {
    if (botId.trim().isEmpty) throw ArgumentError('botId cannot be empty');
    await rust_bots.deleteBot(botId: botId);
    _cache.remove(botId);
  }

  /// Send a command/text to a bot. Signs with local Ed25519 via Rust.
  static Future<String> sendCommand(String botId, String text) async {
    if (botId.trim().isEmpty) throw ArgumentError('botId cannot be empty');
    if (text.trim().isEmpty) throw ArgumentError('text cannot be empty');
    final profile = await rust.loadLocalProfile();
    if (profile == null || profile.userId.trim().isEmpty) {
      throw StateError('A local identity is required to sign bot messages');
    }
    final senderId = profile.userId;
    final signature = await rust.signMessageData(
      messageData: text.trim(),
      userId: senderId,
    );
    return rust_bots.handleBotMessage(
      botId: botId,
      senderId: senderId,
      text: text.trim(),
      signatureB64: signature,
    );
  }

  static Future<List<BotCommandModel>> getCommands(String botId) async {
    try {
      final commands = await rust_bots.getBotCommands(botId: botId);
      return commands
          .map(
            (command) => BotCommandModel(
              name: command.name,
              description: command.description,
              permission: command.permission,
            ),
          )
          .toList();
    } catch (_) {
      if (!_cache.containsKey(botId)) rethrow;
      return _cache[botId]!.commands;
    }
  }

  static Future<void> setCommands(
    String botId,
    List<BotCommandModel> commands,
  ) async {
    await rust_bots.setBotCommands(
      botId: botId,
      commands: commands
          .map(
            (command) => rust_bots.BotCommand(
              name: command.name,
              description: command.description,
              permission: command.permission,
            ),
          )
          .toList(),
    );
    final existing = _cache[botId];
    if (existing != null) {
      _cache[botId] = BotModel(
        botId: existing.botId,
        name: existing.name,
        token: existing.token,
        ownerId: existing.ownerId,
        commands: commands,
        isActive: existing.isActive,
      );
    }
  }

  static Future<void> grantPermission(
    String botId,
    String userId,
    String permission,
  ) async {
    await rust_bots.grantBotPermission(
      botId: botId,
      userId: userId,
      permission: permission,
    );
  }
}
