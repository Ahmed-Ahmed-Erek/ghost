// lib/screens/settings/security_screen.dart
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/providers/auth_provider.dart';
import 'package:ghost_sovereign/providers/contacts_provider.dart';
import 'package:ghost_sovereign/providers/settings_provider.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import '../../l10n/ux_copy.dart';
import 'package:local_auth/local_auth.dart';
import 'backup_screen.dart';
import 'chat_lock_screen.dart';
import 'privacy_controls_screen.dart';

class SecurityScreen extends ConsumerStatefulWidget {
  const SecurityScreen({super.key});

  @override
  ConsumerState<SecurityScreen> createState() => _SecurityScreenState();
}

class _SecurityScreenState extends ConsumerState<SecurityScreen> {
  bool _checkingBiometric = false;
  bool _biometricAvailable = false;

  @override
  void initState() {
    super.initState();
    _checkBiometric();
  }

  Future<void> _checkBiometric() async {
    setState(() => _checkingBiometric = true);
    try {
      final auth = LocalAuthentication();
      final available = await auth.canCheckBiometrics;
      setState(() {
        _biometricAvailable = available;
        _checkingBiometric = false;
      });
    } catch (_) {
      setState(() => _checkingBiometric = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = ref.watch(settingsProvider);
    final trusted = ref.watch(trustedDevicesProvider);

    return Scaffold(
      appBar: AppBar(title: const Text('Security & Privacy')),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          // App Lock Section
          _buildSectionHeader('App Lock'),
          ListTile(
            leading: const Icon(Icons.lock_outline),
            title: const Text('Lock Timer'),
            subtitle: const Text('How long before the app locks automatically'),
            trailing: DropdownButton<int>(
              value: s['lockTimerMinutes'] as int? ?? 5,
              items: [1, 5, 15, 30, 60]
                  .map((i) => DropdownMenuItem(value: i, child: Text('$i min')))
                  .toList(),
              onChanged: (v) =>
                  ref.read(settingsProvider.notifier).setLockTimer(v!),
            ),
          ),
          SwitchListTile(
            secondary: const Icon(Icons.fingerprint),
            title: const Text('Biometric Lock'),
            subtitle: Text(
              _checkingBiometric
                  ? 'Checking biometric availability...'
                  : _biometricAvailable
                  ? 'Use local device biometrics for quick unlock'
                  : 'Biometric not available on this device',
            ),
            value: (s['useBiometric'] as bool? ?? false) && _biometricAvailable,
            onChanged: _biometricAvailable
                ? (v) => ref.read(settingsProvider.notifier).setBiometric(v)
                : null,
          ),
          const Divider(height: 24),

          // Per-Chat Privacy Section
          _buildSectionHeader('Per-Chat Privacy'),
          _buildNavigationTile(
            icon: Icons.privacy_tip_outlined,
            title: 'Privacy controls',
            subtitle: 'Manage account and messaging privacy in one place',
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const PrivacyControlsScreen()),
            ),
          ),
          _buildNavigationTile(
            icon: Icons.receipt_long,
            title: 'Read Receipts',
            subtitle: 'Control per-chat or globally',
            onTap: () => _showReadReceiptsDialog(),
          ),
          _buildNavigationTile(
            icon: Icons.keyboard_rounded,
            title: 'Typing Indicators',
            subtitle: 'Control per-chat or globally',
            onTap: () => _showTypingIndicatorsDialog(),
          ),
          _buildNavigationTile(
            icon: Icons.lock_rounded,
            title: 'Chat Lock',
            subtitle: 'Lock individual chats with biometric',
            onTap: () => Navigator.push(
              context,
              MaterialPageRoute(builder: (_) => const ChatLockScreen()),
            ),
          ),
          _buildNavigationTile(
            icon: Icons.timer_outlined,
            title: 'Disappearing Messages',
            subtitle: 'Set default timer for new chats',
            onTap: () => _showDisappearingTimerDialog(),
          ),
          const Divider(height: 24),

          // Advanced Privacy Section
          _buildSectionHeader('Advanced Privacy'),
          _buildNavigationTile(
            icon: Icons.email_outlined,
            title: 'Sealed Sender',
            subtitle: 'Hide sender identity from servers (experimental)',
            trailing: Switch(
              value: true,
              onChanged: (v) => _showSealedSenderDialog(),
            ),
            onTap: () => _showSealedSenderDialog(),
          ),
          _buildNavigationTile(
            icon: Icons.keyboard_hide_rounded,
            title: 'Incognito Keyboard',
            subtitle: 'Disable learning, suggestions, autocorrect',
            onTap: () => _showIncognitoKeyboardDialog(),
          ),
          _buildNavigationTile(
            icon: Icons.person_pin_circle,
            title: 'Username / Handle',
            subtitle: 'Set a unique @handle for QR-free discovery',
            onTap: () => _showUsernameDialog(),
          ),
          _buildNavigationTile(
            icon: Icons.security_rounded,
            title: 'Registration Lock',
            subtitle:
                'Require PIN when registering this account on a new device',
            onTap: () => _showRegistrationLockDialog(),
          ),
          const Divider(height: 24),

          // Account Security Section
          _buildSectionHeader('Account Security'),
          ListTile(
            leading: const Icon(Icons.backup_rounded),
            title: const Text('Backup & Restore'),
            subtitle: const Text('Export or restore encrypted backup'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () => Navigator.of(
              context,
            ).push(MaterialPageRoute(builder: (_) => const BackupScreen())),
          ),
          ListTile(
            leading: const Icon(Icons.key_rounded),
            title: const Text('Recovery baseline'),
            subtitle: const Text(
              'Recovery phrase and encrypted backup are the secure reset path',
            ),
            trailing: const Icon(Icons.info_outline),
            onTap: () {
              ScaffoldMessenger.of(context).showSnackBar(
                const SnackBar(
                  content: Text(
                    'Recovery is based on the user-owned mnemonic and encrypted backup flow.',
                  ),
                ),
              );
            },
          ),
          _buildNavigationTile(
            icon: Icons.verified_user_rounded,
            title: 'Registration Lock',
            subtitle:
                'Require PIN when registering this account on a new device',
            onTap: () => _showRegistrationLockDialog(),
          ),
          const Divider(height: 24),

          // Trusted Devices Section
          _buildSectionHeader('Trusted Devices'),
          trusted.when(
            data: (devices) {
              if (devices.isEmpty) {
                return const Padding(
                  padding: EdgeInsets.symmetric(vertical: 12),
                  child: Text(
                    'No trusted devices yet. Add a device from a secure verified session.',
                  ),
                );
              }

              return Column(
                children: devices.map((device) {
                  return ListTile(
                    leading: const Icon(Icons.devices_other_rounded),
                    title: Text(device.deviceName),
                    subtitle: Text(device.fingerprint),
                    trailing: device.isActive
                        ? const Icon(
                            Icons.verified_rounded,
                            color: Colors.green,
                          )
                        : const Icon(Icons.pending_rounded),
                  );
                }).toList(),
              );
            },
            loading: () => const Padding(
              padding: EdgeInsets.symmetric(vertical: 12),
              child: Center(child: CircularProgressIndicator()),
            ),
            error: (error, stackTrace) => Padding(
              padding: const EdgeInsets.symmetric(vertical: 12),
              child: Text('Trusted device list unavailable: $error'),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSectionHeader(String title) {
    return Padding(
      padding: const EdgeInsets.only(bottom: 8, top: 8),
      child: Text(
        title,
        style: const TextStyle(fontSize: 18, fontWeight: FontWeight.bold),
      ),
    );
  }

  Widget _buildNavigationTile({
    required IconData icon,
    required String title,
    required String subtitle,
    Widget? trailing,
    VoidCallback? onTap,
  }) {
    return ListTile(
      leading: Icon(icon),
      title: Text(title),
      subtitle: Text(subtitle),
      trailing: trailing ?? const Icon(Icons.chevron_right),
      onTap: onTap,
    );
  }

  // Dialogs for privacy settings
  Future<void> _showReadReceiptsDialog() async {
    final rust = ref.read(rustServiceProvider);
    final global = await rust.getGlobalReadReceipts();

    if (!mounted) return;
    final result = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Read Receipts'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            SwitchListTile(
              title: const Text('Global Read Receipts'),
              subtitle: const Text(
                'When disabled, others won\'t see read status for any chat',
              ),
              value: global,
              onChanged: (v) async {
                await ref.read(rustServiceProvider).setGlobalReadReceipts(v);
                if (!context.mounted) return;
                Navigator.pop(context, v);
              },
            ),
            ListTile(
              title: const Text('Per-Chat Override'),
              subtitle: const Text(
                'Set read receipts individually for each conversation',
              ),
              trailing: const Icon(Icons.chevron_right),
              onTap: () {
                Navigator.pop(context);
                _showPerChatReadReceipts();
              },
            ),
          ],
        ),
      ),
    );
    if (result != null && mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            'Read receipts ${result ? 'enabled' : 'disabled'} globally',
          ),
        ),
      );
    }
  }

  Future<void> _showTypingIndicatorsDialog() async {
    final rust = ref.read(rustServiceProvider);
    final global = await rust.getGlobalTypingIndicators();

    if (!mounted) return;
    await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Typing Indicators'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            SwitchListTile(
              title: const Text('Global Typing Indicators'),
              subtitle: const Text(
                'When disabled, others won\'t see when you\'re typing',
              ),
              value: global,
              onChanged: (v) async {
                await ref
                    .read(rustServiceProvider)
                    .setGlobalTypingIndicators(v);
                if (!context.mounted) return;
                Navigator.pop(context, v);
              },
            ),
            ListTile(
              title: const Text('Per-Chat Override'),
              subtitle: const Text(
                'Set typing indicators individually for each conversation',
              ),
              trailing: const Icon(Icons.chevron_right),
              onTap: () {
                Navigator.pop(context);
                _showPerChatTypingIndicators();
              },
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _showPerChatReadReceipts() async {
    // Navigate to a screen showing all conversations with read receipt toggles
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text(
          'Per-chat settings coming soon. Use conversation settings in chat.',
        ),
      ),
    );
  }

  Future<void> _showPerChatTypingIndicators() async {
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(
        content: Text(
          'Per-chat settings coming soon. Use conversation settings in chat.',
        ),
      ),
    );
  }

  Future<void> _showDisappearingTimerDialog() async {
    final contacts = ref.read(contactsProvider);
    if (contacts.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Add a contact before setting a timer.')),
      );
      return;
    }
    final selection = await showDialog<(String, int)>(
      context: context,
      builder: (dialogContext) {
        var peerId = contacts.first.peerId;
        var milliseconds = 0;
        const durations = <int, String>{
          0: 'Off',
          15000: '15 seconds',
          60000: '1 minute',
          300000: '5 minutes',
          3600000: '1 hour',
          86400000: '1 day',
          604800000: '7 days',
        };
        return StatefulBuilder(
          builder: (dialogContext, setDialogState) => AlertDialog(
            title: const Text('Disappearing messages'),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                DropdownButtonFormField<String>(
                  initialValue: peerId,
                  decoration: const InputDecoration(labelText: 'Conversation'),
                  items: [
                    for (final contact in contacts)
                      DropdownMenuItem(
                        value: contact.peerId,
                        child: Text(contact.displayName),
                      ),
                  ],
                  onChanged: (value) {
                    if (value != null) setDialogState(() => peerId = value);
                  },
                ),
                const SizedBox(height: 12),
                DropdownButtonFormField<int>(
                  initialValue: milliseconds,
                  decoration: const InputDecoration(labelText: 'Timer'),
                  items: [
                    for (final entry in durations.entries)
                      DropdownMenuItem(
                        value: entry.key,
                        child: Text(entry.value),
                      ),
                  ],
                  onChanged: (value) {
                    if (value != null) {
                      setDialogState(() => milliseconds = value);
                    }
                  },
                ),
              ],
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(dialogContext),
                child: Text(AppLocalizations.of(context)!.cancel),
              ),
              FilledButton(
                onPressed: () =>
                    Navigator.pop(dialogContext, (peerId, milliseconds)),
                child: const Text('Apply'),
              ),
            ],
          ),
        );
      },
    );
    if (selection == null || !mounted) return;
    try {
      await ref
          .read(rustServiceProvider)
          .setConversationDisappearingTimer(
            'conv_${selection.$1}',
            selection.$2,
          );
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Disappearing message timer updated')),
      );
    } catch (error) {
      if (!mounted) return;
      ScaffoldMessenger.of(
        context,
      ).showSnackBar(SnackBar(content: Text(UxCopy.rustError(context, error))));
    }
  }

  Future<void> _showSealedSenderDialog() async {
    final rust = ref.read(rustServiceProvider);
    final config = await rust.getSealedSenderConfig();
    final enabled = config?.$1 ?? true;
    final allowNonContacts = config?.$2 ?? false;

    if (!mounted) return;
    await showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Sealed Sender'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Sealed Sender hides your identity from the network when sending messages. '
              'Recipients see the message but servers cannot link it to you.',
              style: TextStyle(fontSize: 13),
            ),
            const SizedBox(height: 16),
            SwitchListTile(
              title: const Text('Enable Sealed Sender'),
              subtitle: const Text(
                'Messages sent via sealed sender (experimental)',
              ),
              value: enabled,
              onChanged: (v) async {
                await ref
                    .read(rustServiceProvider)
                    .setGlobalSealedSender(v, false);
              },
            ),
            SwitchListTile(
              title: const Text('Allow Non-Contacts'),
              subtitle: const Text(
                'Allow sealed sender for people not in your contacts',
              ),
              value: allowNonContacts,
              onChanged: (v) async {
                await ref
                    .read(rustServiceProvider)
                    .setGlobalSealedSender(enabled, v);
              },
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  Future<void> _showIncognitoKeyboardDialog() async {
    final rust = ref.read(rustServiceProvider);
    final config = await rust.getIncognitoKeyboardConfig();
    var enabled = config?.$1 ?? false;
    var disableLearning = config?.$2 ?? false;
    var disableSuggestions = config?.$3 ?? false;
    var disableAutocorrect = config?.$4 ?? false;

    if (!mounted) return;
    await showDialog(
      context: context,
      builder: (context) => StatefulBuilder(
        builder: (context, setDialogState) => AlertDialog(
          title: const Text('Incognito Keyboard'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Text(
                'When enabled, the keyboard will not learn from your typing, '
                'show suggestions, or autocorrect. This prevents sensitive words '
                'from being stored in keyboard dictionaries.',
                style: TextStyle(fontSize: 13),
              ),
              const SizedBox(height: 16),
              SwitchListTile(
                title: const Text('Enable Incognito Keyboard'),
                value: enabled,
                onChanged: (v) {
                  setDialogState(() => enabled = v);
                },
              ),
              SwitchListTile(
                title: const Text('Disable Learning'),
                subtitle: const Text(
                  'Prevent keyboard from learning new words',
                ),
                value: disableLearning,
                onChanged: (v) => setDialogState(() => disableLearning = v),
              ),
              SwitchListTile(
                title: const Text('Disable Suggestions'),
                subtitle: const Text('Hide word suggestions above keyboard'),
                value: disableSuggestions,
                onChanged: (v) => setDialogState(() => disableSuggestions = v),
              ),
              SwitchListTile(
                title: const Text('Disable Autocorrect'),
                subtitle: const Text('Turn off automatic correction'),
                value: disableAutocorrect,
                onChanged: (v) => setDialogState(() => disableAutocorrect = v),
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: Text(AppLocalizations.of(context)!.cancel),
            ),
            ElevatedButton(
              onPressed: () async {
                await ref
                    .read(rustServiceProvider)
                    .setIncognitoKeyboard(
                      enabled: enabled,
                      disableLearning: disableLearning,
                      disableSuggestions: disableSuggestions,
                      disableAutocorrect: disableAutocorrect,
                    );
                if (!context.mounted) return;
                Navigator.pop(context);
              },
              child: Text(AppLocalizations.of(context)!.save),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _showUsernameDialog() async {
    final rust = ref.read(rustServiceProvider);
    final username = await rust.getUsername();

    if (!mounted) return;
    final controller = TextEditingController(text: username ?? '');

    await showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Username / Handle'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Your username lets people find you without QR codes. '
              'Format: @username (3-32 chars, letters/numbers/underscore)',
              style: TextStyle(fontSize: 13),
            ),
            const SizedBox(height: 16),
            TextField(
              controller: controller,
              decoration: InputDecoration(
                labelText: 'Username',
                prefixText: '@',
                border: const OutlineInputBorder(),
                helperText: '3-32 chars, letters/numbers/underscore only',
              ),
              onChanged: (v) {},
            ),
            if (username != null) ...[
              const SizedBox(height: 8),
              Text(
                'Current: @$username',
                style: TextStyle(color: Theme.of(context).colorScheme.primary),
              ),
            ],
          ],
        ),
        actions: [
          if (username != null)
            TextButton(
              onPressed: () async {
                await ref.read(rustServiceProvider).removeUsername();
                if (!context.mounted) return;
                Navigator.pop(context);
                ScaffoldMessenger.of(context).showSnackBar(
                  const SnackBar(content: Text('Username removed')),
                );
              },
              child: const Text('Remove', style: TextStyle(color: Colors.red)),
            ),
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          ElevatedButton(
            onPressed: () async {
              final username = controller.text.trim();
              if (username.isEmpty) return;
              try {
                await ref.read(rustServiceProvider).setUsername(username);
                if (!context.mounted) return;
                Navigator.pop(context);
                ScaffoldMessenger.of(context).showSnackBar(
                  SnackBar(content: Text('Username set to @$username')),
                );
              } catch (e) {
                if (!context.mounted) return;
                ScaffoldMessenger.of(context).showSnackBar(
                  SnackBar(
                    content: Text('Error: $e'),
                    backgroundColor: Colors.red,
                  ),
                );
              }
            },
            child: Text(username == null ? 'Set Username' : 'Update'),
          ),
        ],
      ),
    );
  }

  Future<void> _showRegistrationLockDialog() async {
    final rust = ref.read(rustServiceProvider);
    final status = await rust.getRegistrationLockStatus();

    if (!mounted) return;
    if (!status) {
      // Not set - prompt to set up
      final controller = TextEditingController();
      await showDialog(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Registration Lock'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                'Registration Lock prevents anyone from registering your account on a new device '
                'without your PIN. If you lose this PIN, you cannot recover your account.',
                style: TextStyle(fontSize: 13),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: controller,
                decoration: const InputDecoration(
                  labelText: 'PIN (6+ digits)',
                  border: OutlineInputBorder(),
                  helperText: '6+ digits, numbers only',
                ),
                keyboardType: TextInputType.number,
                obscureText: true,
                maxLength: 32,
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context),
              child: Text(AppLocalizations.of(context)!.cancel),
            ),
            ElevatedButton(
              onPressed: () async {
                final pin = controller.text.trim();
                if (pin.length < 6) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(
                      content: Text('PIN must be at least 6 digits'),
                    ),
                  );
                  return;
                }
                if (!RegExp(r'^\d+$').hasMatch(pin)) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('PIN must be numbers only')),
                  );
                  return;
                }
                try {
                  await ref.read(rustServiceProvider).setRegistrationLock(pin);
                  if (!context.mounted) return;
                  Navigator.pop(context);
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('Registration Lock enabled')),
                  );
                } catch (e) {
                  if (!context.mounted) return;
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(
                      content: Text('Error: $e'),
                      backgroundColor: Colors.red,
                    ),
                  );
                }
              },
              child: const Text('Enable'),
            ),
          ],
        ),
      );
      return;
    }

    // Status is enabled - show options
    if (!mounted) return;
    final controller = TextEditingController();
    await showDialog(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Registration Lock'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
              'Registration Lock is enabled. You can disable it or verify your PIN.',
              style: TextStyle(fontSize: 13),
            ),
            const SizedBox(height: 16),
            TextField(
              controller: controller,
              decoration: const InputDecoration(
                labelText: 'Enter PIN to verify/disable',
                border: OutlineInputBorder(),
              ),
              keyboardType: TextInputType.number,
              obscureText: true,
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          TextButton(
            onPressed: () async {
              await ref.read(rustServiceProvider).removeRegistrationLock();
              if (!context.mounted) return;
              Navigator.pop(context);
              ScaffoldMessenger.of(context).showSnackBar(
                const SnackBar(content: Text('Registration Lock disabled')),
              );
            },
            child: const Text('Disable', style: TextStyle(color: Colors.red)),
          ),
          ElevatedButton(
            onPressed: () async {
              final pin = controller.text.trim();
              if (pin.isEmpty) return;
              try {
                final valid = await ref
                    .read(rustServiceProvider)
                    .verifyRegistrationLock(pin);
                if (!context.mounted) return;
                if (valid) {
                  Navigator.pop(context);
                  ScaffoldMessenger.of(
                    context,
                  ).showSnackBar(const SnackBar(content: Text('PIN verified')));
                } else {
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(
                      content: Text('Invalid PIN'),
                      backgroundColor: Colors.red,
                    ),
                  );
                }
              } catch (e) {
                if (!context.mounted) return;
                ScaffoldMessenger.of(context).showSnackBar(
                  SnackBar(
                    content: Text('Error: $e'),
                    backgroundColor: Colors.red,
                  ),
                );
              }
            },
            child: const Text('Verify PIN'),
          ),
        ],
      ),
    );
  }
}
