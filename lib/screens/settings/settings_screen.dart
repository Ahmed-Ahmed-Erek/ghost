import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../../services/rust_service.dart';
import '../../services/turn_config_service.dart';
import '../../providers/theme_provider.dart';
import '../../l10n/app_strings.dart';
import '../invite/invite_screen.dart';
import 'backup_screen.dart';
import 'security_screen.dart';
import 'devices_screen.dart';
import 'storage_screen.dart';
import 'blocked_users_screen.dart';
import 'profile_screen.dart';
import 'privacy_controls_screen.dart';
import 'third_party_notices_screen.dart';
import '../bots/bots_screen.dart';
import '../payments/payments_screen.dart';
import '../../services/ai_assistant_service.dart';
import '../../services/translation_service.dart';

class SettingsScreen extends ConsumerStatefulWidget {
  const SettingsScreen({super.key});

  @override
  ConsumerState<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends ConsumerState<SettingsScreen> {
  String _peerId = '';
  bool _turnEnabled = TurnConfigService.isTurnEnabled;
  bool _mdnsEnabled =
      false; // disabled by default for pure P2P; enable only for LAN
  bool _publishingHybridPrekeys = false;

  @override
  void initState() {
    super.initState();
    _loadPeerId();
  }

  Future<void> _loadPeerId() async {
    final id = await ref.read(rustServiceProvider).getMyPeerId();
    setState(() => _peerId = id);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Settings')),
      body: ListView(
        children: [
          const SizedBox(height: 20),
          Center(
            child: Column(
              children: [
                const Icon(
                  Icons.visibility,
                  size: 80,
                  color: Color(0xFF00E5FF),
                ),
                const SizedBox(height: 10),
                const Text(
                  'Ghost Sovereign',
                  style: TextStyle(fontSize: 24, fontWeight: FontWeight.bold),
                ),
                const SizedBox(height: 20),
                Container(
                  margin: const EdgeInsets.symmetric(horizontal: 40),
                  padding: const EdgeInsets.all(16),
                  decoration: BoxDecoration(
                    color: Theme.of(
                      context,
                    ).colorScheme.surfaceContainerHighest,
                    borderRadius: BorderRadius.circular(16),
                  ),
                  child: Column(
                    children: [
                      const Text(
                        'Your Peer ID',
                        style: TextStyle(fontSize: 16, color: Colors.grey),
                      ),
                      const SizedBox(height: 8),
                      SelectableText(
                        _peerId.isEmpty ? 'Loading...' : _peerId,
                        style: const TextStyle(
                          fontFamily: 'monospace',
                          fontSize: 14,
                        ),
                        textAlign: TextAlign.center,
                      ),
                      const SizedBox(height: 12),
                      ElevatedButton.icon(
                        icon: const Icon(Icons.copy, size: 18),
                        label: const Text('Copy ID'),
                        onPressed: () {
                          Clipboard.setData(ClipboardData(text: _peerId));
                          ScaffoldMessenger.of(context).showSnackBar(
                            const SnackBar(content: Text('Peer ID copied!')),
                          );
                        },
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
          const Divider(height: 40),
          ListTile(
            leading: const Icon(Icons.account_circle_outlined),
            title: const Text('Profile'),
            subtitle: const Text('Sovereign identity • Peer ID • display name'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const ProfileScreen()),
            ),
          ),
          ListTile(
            leading: const Icon(Icons.block_outlined),
            title: const Text('Blocked users'),
            subtitle: const Text('Manage blocked peers • unblock'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const BlockedUsersScreen()),
            ),
          ),
          ListTile(
            leading: const Icon(Icons.share),
            title: const Text('Invite Friends'),
            subtitle: const Text('QR code or ghost:// link'),
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => InviteScreen()),
            ),
          ),
          const Divider(),
          ListTile(
            leading: const Icon(Icons.shield_outlined),
            title: const Text('Security & Privacy'),
            subtitle: const Text(
              'Backup, recovery, device trust and lock settings',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(
              context,
            ).push(MaterialPageRoute(builder: (_) => const SecurityScreen())),
          ),
          ListTile(
            leading: const Icon(Icons.privacy_tip_outlined),
            title: const Text('Privacy controls'),
            subtitle: const Text(
              'Registration lock, sender privacy, receipts, keyboard and username',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(context).push(
              MaterialPageRoute(builder: (_) => const PrivacyControlsScreen()),
            ),
          ),
          ListTile(
            leading: const Icon(Icons.vpn_key_outlined),
            title: const Text('Publish hybrid session keys'),
            subtitle: const Text(
              'Refresh signed X25519 and ML-KEM-768 prekeys',
            ),
            trailing: _publishingHybridPrekeys
                ? const SizedBox.square(
                    dimension: 20,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : const Icon(Icons.chevron_right),
            onTap: _publishingHybridPrekeys ? null : _publishHybridPrekeys,
          ),
          ListTile(
            leading: const Icon(Icons.devices),
            title: const Text('Linked Devices'),
            subtitle: const Text('QR pairing • Sesame double-ratchet sync'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(
              context,
            ).push(MaterialPageRoute(builder: (_) => const DevicesScreen())),
          ),
          ListTile(
            leading: const Icon(Icons.backup_rounded),
            title: const Text('Backup & Restore'),
            subtitle: const Text(
              'Export encrypted backup and restore from file',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(
              context,
            ).push(MaterialPageRoute(builder: (_) => const BackupScreen())),
          ),
          const Divider(),
          ListTile(
            leading: const Icon(Icons.smart_toy),
            title: const Text('Bots • Telegram-like'),
            subtitle: const Text(
              'Bot platform, webhook over libp2p, E2EE signed',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(
              context,
            ).push(MaterialPageRoute(builder: (_) => const BotsScreen())),
          ),
          ListTile(
            leading: const Icon(Icons.payments),
            title: const Text('Payments • WA Pay'),
            subtitle: const Text('Invoices, QR, Stripe/Solana stubs, ledger'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(
              context,
            ).push(MaterialPageRoute(builder: (_) => const PaymentsScreen())),
          ),
          ListTile(
            leading: const Icon(Icons.auto_awesome),
            title: const Text('AI Assistant'),
            subtitle: const Text(
              'Summarize, translate, reply suggestions (on-device • private)',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => showDialog(
              context: context,
              builder: (ctx) => const _AiDemoDialog(),
            ),
          ),
          const Divider(),
          ListTile(
            leading: const Icon(Icons.palette_outlined),
            title: Text(
              AppStrings(ref.watch(localeProvider)).get('appearance'),
            ),
            subtitle: Text(
              ref.watch(themeModeProvider) == ThemeMode.dark ? 'Dark' : 'Light',
            ),
            trailing: SegmentedButton<ThemeMode>(
              segments: const [
                ButtonSegment(
                  value: ThemeMode.light,
                  icon: Icon(Icons.light_mode, size: 18),
                ),
                ButtonSegment(
                  value: ThemeMode.dark,
                  icon: Icon(Icons.dark_mode, size: 18),
                ),
              ],
              selected: {
                ref.watch(themeModeProvider) == ThemeMode.system
                    ? ThemeMode.dark
                    : ref.watch(themeModeProvider),
              },
              onSelectionChanged: (s) =>
                  ref.read(themeModeProvider.notifier).setMode(s.first),
            ),
          ),
          ListTile(
            leading: const Icon(Icons.language),
            title: Text(AppStrings(ref.watch(localeProvider)).get('language')),
            subtitle: Text(AppLocale.values.map((l) => l.label).join(' • ')),
            trailing: DropdownButton<AppLocale>(
              value: ref.watch(localeProvider),
              items: [
                for (final l in AppLocale.values)
                  DropdownMenuItem(value: l, child: Text(l.label)),
              ],
              onChanged: (v) {
                if (v != null) ref.read(localeProvider.notifier).state = v;
              },
            ),
          ),
          ListTile(
            leading: const Icon(Icons.policy_outlined),
            title: const Text('Third-party licenses'),
            subtitle: const Text('License texts and attribution notices'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const ThirdPartyNoticesScreen()),
            ),
          ),
          ListTile(
            leading: const Icon(Icons.storage_outlined),
            title: const Text('Storage'),
            subtitle: const Text('Database, media, cache usage'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const StorageScreen()),
            ),
          ),
          SwitchListTile(
            secondary: const Icon(Icons.swap_calls),
            title: const Text('Enable TURN for calls'),
            subtitle: Text(
              _turnEnabled
                  ? 'Uses your configured TURN server when available'
                  : TurnConfigService.turnDisabledWarning,
            ),
            value: _turnEnabled,
            onChanged: (v) {
              setState(() => _turnEnabled = v);
              TurnConfigService.setTurnEnabled(v);
              ScaffoldMessenger.of(context).showSnackBar(
                SnackBar(
                  content: Text(
                    v
                        ? 'TURN enabled — calls will work behind NAT'
                        : TurnConfigService.turnDisabledWarning,
                  ),
                ),
              );
            },
          ),
          SwitchListTile(
            secondary: const Icon(Icons.wifi),
            title: const Text('Enable mDNS LAN discovery'),
            subtitle: Text(
              _mdnsEnabled
                  ? 'mDNS enabled — discovers peers on local network'
                  : 'mDNS disabled by default (pure P2P via QR only)',
            ),
            value: _mdnsEnabled,
            onChanged: (v) {
              setState(() => _mdnsEnabled = v);
              ScaffoldMessenger.of(context).showSnackBar(
                SnackBar(
                  content: Text(
                    v
                        ? 'mDNS enabled — restart for effect'
                        : 'mDNS disabled — QR only',
                  ),
                ),
              );
            },
          ),
          const Padding(
            padding: EdgeInsets.symmetric(horizontal: 16, vertical: 8),
            child: Text(
              'Push: FCM is used only as wake-up signal ("bell" not "postman") — message content stays P2P.',
              style: TextStyle(fontSize: 11, color: Colors.grey),
            ),
          ),
        ],
      ),
    );
  }

  Future<void> _publishHybridPrekeys() async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: const Text('Publish hybrid session keys?'),
        content: const Text(
          'This publishes a signed X25519 and ML-KEM-768 prekey bundle for new sessions. '
          'Existing sessions are unchanged. Peers may need to fetch the refreshed bundle. '
          'The Ed25519 identity signature is still classical, not post-quantum.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogContext).pop(false),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          FilledButton.icon(
            onPressed: () => Navigator.of(dialogContext).pop(true),
            icon: const Icon(Icons.publish),
            label: const Text('Publish'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;

    setState(() => _publishingHybridPrekeys = true);
    try {
      await ref.read(rustServiceProvider).publishCurrentHybridPrekeyBundle();
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Hybrid session keys published')),
      );
    } catch (error) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text('Could not publish hybrid session keys: $error'),
          backgroundColor: Colors.red,
        ),
      );
    } finally {
      if (mounted) setState(() => _publishingHybridPrekeys = false);
    }
  }
}

class _AiDemoDialog extends StatefulWidget {
  const _AiDemoDialog();
  @override
  State<_AiDemoDialog> createState() => _AiDemoDialogState();
}

class _AiDemoDialogState extends State<_AiDemoDialog> {
  final _ctrl = TextEditingController(
    text:
        'Hello world! This is a test message for Ghost AI. It should summarize nicely.',
  );
  String _out = '';
  String _lang = 'es';
  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('AI Assistant • Local'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: _ctrl,
              maxLines: 3,
              decoration: const InputDecoration(
                border: OutlineInputBorder(),
                hintText: 'Enter text',
              ),
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                DropdownButton<String>(
                  value: _lang,
                  items: const [
                    DropdownMenuItem(value: 'es', child: Text('es')),
                    DropdownMenuItem(value: 'fr', child: Text('fr')),
                    DropdownMenuItem(value: 'ar', child: Text('ar')),
                    DropdownMenuItem(value: 'de', child: Text('de')),
                  ],
                  onChanged: (v) => setState(() => _lang = v ?? 'es'),
                ),
                const SizedBox(width: 8),
                ElevatedButton(
                  child: const Text('Summarize'),
                  onPressed: () async {
                    final s = await AiAssistantService.summarize(_ctrl.text);
                    setState(() => _out = 'Summary: $s');
                  },
                ),
              ],
            ),
            const SizedBox(height: 4),
            Row(
              children: [
                ElevatedButton(
                  child: const Text('Translate'),
                  onPressed: () async {
                    final t = await TranslationService.translate(
                      _ctrl.text,
                      targetLang: _lang,
                    );
                    setState(() => _out = 'Translated ($_lang): $t');
                  },
                ),
                const SizedBox(width: 8),
                ElevatedButton(
                  child: const Text('Suggest'),
                  onPressed: () async {
                    final r = await AiAssistantService.suggestReplies(
                      _ctrl.text,
                    );
                    setState(() => _out = 'Replies: ${r.join(" | ")}');
                  },
                ),
              ],
            ),
            const SizedBox(height: 8),
            SelectableText(_out),
          ],
        ),
      ),
      actions: [
        TextButton(
          child: const Text('Close'),
          onPressed: () => Navigator.pop(context),
        ),
      ],
    );
  }

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }
}
