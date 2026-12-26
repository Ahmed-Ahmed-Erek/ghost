import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import '../../services/bot_service.dart';

class BotsScreen extends StatefulWidget {
  const BotsScreen({super.key});
  @override
  State<BotsScreen> createState() => _BotsScreenState();
}

class _BotsScreenState extends State<BotsScreen> {
  List<BotModel> _bots = [];
  bool _loading = true;
  final _nameCtrl = TextEditingController();
  final _cmdCtrl = TextEditingController();

  @override
  void initState() {
    super.initState();
    _refresh();
  }

  Future<void> _refresh() async {
    setState(() => _loading = true);
    final bots = await BotService.listBots();
    if (mounted) {
      setState(() {
        _bots = bots;
        _loading = false;
      });
    }
  }

  Future<void> _create() async {
    final name = _nameCtrl.text.trim();
    if (name.isEmpty) return;
    try {
      await BotService.registerBot(name);
      _nameCtrl.clear();
      await _refresh();
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Bot creation failed: $e')));
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: const Text('Bots • Telegram-like'),
        actions: [
          IconButton(icon: const Icon(Icons.refresh), onPressed: _refresh),
        ],
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : Column(
              children: [
                Padding(
                  padding: const EdgeInsets.all(12),
                  child: Row(
                    children: [
                      Expanded(
                        child: TextField(
                          controller: _nameCtrl,
                          decoration: const InputDecoration(
                            hintText: 'Bot name',
                            border: OutlineInputBorder(),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8),
                      ElevatedButton.icon(
                        icon: const Icon(Icons.smart_toy),
                        label: Text(AppLocalizations.of(context)!.create),
                        onPressed: _create,
                      ),
                    ],
                  ),
                ),
                const Divider(),
                Expanded(
                  child: _bots.isEmpty
                      ? const Center(child: Text('No bots yet. Create one!'))
                      : ListView.builder(
                          itemCount: _bots.length,
                          itemBuilder: (context, i) {
                            final b = _bots[i];
                            return Card(
                              margin: const EdgeInsets.symmetric(
                                horizontal: 12,
                                vertical: 6,
                              ),
                              child: ListTile(
                                leading: const Icon(
                                  Icons.smart_toy,
                                  color: Color(0xFF00E5FF),
                                ),
                                title: Text(
                                  b.name,
                                  style: const TextStyle(
                                    fontWeight: FontWeight.bold,
                                  ),
                                ),
                                subtitle: Text(
                                  'ID: ${b.botId}\nToken: ${b.token}\nCommands: ${b.commands.map((c) => "/${c.name}").join(", ")}',
                                ),
                                isThreeLine: true,
                                trailing: IconButton(
                                  icon: const Icon(
                                    Icons.delete,
                                    color: Colors.red,
                                  ),
                                  onPressed: () async {
                                    await BotService.deleteBot(b.botId);
                                    await _refresh();
                                  },
                                ),
                                onTap: () => _showBotActions(b),
                              ),
                            );
                          },
                        ),
                ),
              ],
            ),
    );
  }

  void _showBotActions(BotModel bot) {
    showModalBottomSheet(
      context: context,
      builder: (ctx) {
        return Padding(
          padding: const EdgeInsets.all(16),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                bot.name,
                style: const TextStyle(
                  fontSize: 18,
                  fontWeight: FontWeight.bold,
                ),
              ),
              const SizedBox(height: 8),
              Text(
                'Token: ${bot.token}',
                style: const TextStyle(fontFamily: 'monospace', fontSize: 12),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _cmdCtrl,
                decoration: const InputDecoration(
                  hintText: 'Type message or /command',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 8),
              Row(
                children: [
                  ElevatedButton.icon(
                    icon: const Icon(Icons.send),
                    label: const Text('Send'),
                    onPressed: () async {
                      final txt = _cmdCtrl.text.trim();
                      if (txt.isEmpty) return;
                      try {
                        final id = await BotService.sendCommand(bot.botId, txt);
                        if (!ctx.mounted) return;
                        ScaffoldMessenger.of(ctx).showSnackBar(
                          SnackBar(content: Text('Sent to bot: $id')),
                        );
                        _cmdCtrl.clear();
                        Navigator.pop(ctx);
                      } catch (e) {
                        if (ctx.mounted) {
                          ScaffoldMessenger.of(
                            ctx,
                          ).showSnackBar(SnackBar(content: Text('Failed: $e')));
                        }
                      }
                    },
                  ),
                  const SizedBox(width: 8),
                  TextButton(
                    child: const Text('Add /help cmd'),
                    onPressed: () async {
                      await BotService.setCommands(bot.botId, [
                        ...bot.commands,
                        const BotCommandModel(
                          name: 'help',
                          description: 'Show help',
                          permission: 'any',
                        ),
                      ]);
                      await _refresh();
                      if (ctx.mounted) Navigator.pop(ctx);
                    },
                  ),
                ],
              ),
              const SizedBox(height: 8),
              const Text(
                'Webhook: ghost-bot-{botId} via libp2p gossipsub (E2EE signed via Ed25519).',
                style: TextStyle(fontSize: 11, color: Colors.grey),
              ),
            ],
          ),
        );
      },
    );
  }

  @override
  void dispose() {
    _nameCtrl.dispose();
    _cmdCtrl.dispose();
    super.dispose();
  }
}
