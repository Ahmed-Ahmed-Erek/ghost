import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../../l10n/ux_copy.dart';
import '../../providers/contacts_provider.dart';
import '../../services/rust_service.dart';

class PrivacyControlsScreen extends ConsumerStatefulWidget {
  const PrivacyControlsScreen({super.key});

  @override
  ConsumerState<PrivacyControlsScreen> createState() =>
      _PrivacyControlsScreenState();
}

class _PrivacyControlsScreenState extends ConsumerState<PrivacyControlsScreen> {
  bool _loading = true;
  String? _error;
  String? _saving;
  bool _registrationLock = false;
  bool _sealedSender = false;
  bool _allowNonContacts = false;
  bool _incognitoKeyboard = false;
  bool _disableLearning = false;
  bool _disableSuggestions = false;
  bool _disableAutocorrect = false;
  bool _readReceipts = true;
  bool _typingIndicators = true;
  String? _username;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final rust = ref.read(rustServiceProvider);
      final values = await Future.wait<Object?>([
        rust.getRegistrationLockStatus(),
        rust.getSealedSenderConfig(),
        rust.getIncognitoKeyboardConfig(),
        rust.getGlobalReadReceipts(),
        rust.getGlobalTypingIndicators(),
        rust.getUsername(),
      ]);
      if (!mounted) return;
      final sealed = values[1] as (bool, bool, int)?;
      final keyboard = values[2] as (bool, bool, bool, bool, int)?;
      setState(() {
        _registrationLock = values[0] as bool;
        _sealedSender = sealed?.$1 ?? false;
        _allowNonContacts = sealed?.$2 ?? false;
        _incognitoKeyboard = keyboard?.$1 ?? false;
        _disableLearning = keyboard?.$2 ?? false;
        _disableSuggestions = keyboard?.$3 ?? false;
        _disableAutocorrect = keyboard?.$4 ?? false;
        _readReceipts = values[3] as bool;
        _typingIndicators = values[4] as bool;
        _username = values[5] as String?;
      });
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _save(String key, Future<void> Function() save) async {
    if (_saving != null) return;
    setState(() {
      _saving = key;
      _error = null;
    });
    try {
      await save();
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    } finally {
      if (mounted) setState(() => _saving = null);
    }
  }

  Future<void> _setReadReceipts(bool enabled) =>
      _save('readReceipts', () async {
        await ref.read(rustServiceProvider).setGlobalReadReceipts(enabled);
        if (mounted) setState(() => _readReceipts = enabled);
      });

  Future<void> _setTypingIndicators(bool enabled) =>
      _save('typingIndicators', () async {
        await ref.read(rustServiceProvider).setGlobalTypingIndicators(enabled);
        if (mounted) setState(() => _typingIndicators = enabled);
      });

  Future<void> _setSealedSender(bool enabled) =>
      _save('sealedSender', () async {
        await ref
            .read(rustServiceProvider)
            .setGlobalSealedSender(enabled, _allowNonContacts);
        if (mounted) setState(() => _sealedSender = enabled);
      });

  Future<void> _setAllowNonContacts(bool enabled) =>
      _save('sealedSender', () async {
        await ref
            .read(rustServiceProvider)
            .setGlobalSealedSender(_sealedSender, enabled);
        if (mounted) setState(() => _allowNonContacts = enabled);
      });

  Future<void> _setIncognitoKeyboard(bool enabled) =>
      _save('incognitoKeyboard', () async {
        final rust = ref.read(rustServiceProvider);
        await rust.setIncognitoKeyboard(
          enabled: enabled,
          disableLearning: enabled || _disableLearning,
          disableSuggestions: enabled || _disableSuggestions,
          disableAutocorrect: enabled || _disableAutocorrect,
        );
        if (mounted) {
          setState(() {
            _incognitoKeyboard = enabled;
            if (enabled) {
              _disableLearning = true;
              _disableSuggestions = true;
              _disableAutocorrect = true;
            }
          });
        }
      });

  Future<void> _showRegistrationLockDialog() async {
    final controller = TextEditingController();
    final disabling = _registrationLock;
    final result = await showDialog<String>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: Text(
          disabling ? 'Disable registration lock?' : 'Set registration lock',
        ),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              disabling
                  ? 'Verify your PIN before removing this protection.'
                  : 'Require this PIN when registering your account on another device.',
            ),
            const SizedBox(height: 12),
            TextField(
              controller: controller,
              autofocus: true,
              obscureText: true,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              maxLength: 32,
              decoration: const InputDecoration(
                labelText: 'Registration PIN',
                helperText: 'Use at least 6 digits',
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialogContext),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          FilledButton(
            onPressed: () {
              final pin = controller.text;
              if (pin.length < 6) return;
              Navigator.pop(dialogContext, pin);
            },
            child: Text(disabling ? 'Verify and disable' : 'Enable'),
          ),
        ],
      ),
    );
    controller.dispose();
    if (result == null || !mounted) return;

    await _save('registrationLock', () async {
      final rust = ref.read(rustServiceProvider);
      if (disabling) {
        if (!await rust.verifyRegistrationLock(result)) {
          throw StateError('The registration PIN is incorrect');
        }
        await rust.removeRegistrationLock();
      } else {
        await rust.setRegistrationLock(result);
      }
      if (mounted) setState(() => _registrationLock = !disabling);
    });
  }

  Future<void> _showUsernameDialog() async {
    final controller = TextEditingController(text: _username ?? '');
    var error = '';
    var saving = false;
    await showDialog<void>(
      context: context,
      builder: (dialogContext) => StatefulBuilder(
        builder: (dialogContext, setDialogState) => AlertDialog(
          title: Text(AppLocalizations.of(context)!.contactUsernameTab),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text('Let people find you with a unique @username.'),
              const SizedBox(height: 12),
              TextField(
                controller: controller,
                autofocus: true,
                maxLength: 32,
                textInputAction: TextInputAction.done,
                decoration: const InputDecoration(
                  labelText: 'Username',
                  prefixText: '@',
                  helperText: '3–32 letters, numbers, or underscores',
                ),
              ),
              if (error.isNotEmpty)
                Semantics(
                  liveRegion: true,
                  child: Text(
                    error,
                    style: TextStyle(
                      color: Theme.of(dialogContext).colorScheme.error,
                    ),
                  ),
                ),
            ],
          ),
          actions: [
            if (_username != null)
              TextButton(
                onPressed: saving
                    ? null
                    : () async {
                        final confirm = await showDialog<bool>(
                          context: dialogContext,
                          builder: (confirmContext) => AlertDialog(
                            title: const Text('Remove username?'),
                            content: const Text(
                              'People will no longer be able to find you by this username.',
                            ),
                            actions: [
                              TextButton(
                                onPressed: () =>
                                    Navigator.pop(confirmContext, false),
                                child: const Text('Keep'),
                              ),
                              FilledButton(
                                onPressed: () =>
                                    Navigator.pop(confirmContext, true),
                                child: const Text('Remove'),
                              ),
                            ],
                          ),
                        );
                        if (confirm != true) return;
                        setDialogState(() => saving = true);
                        try {
                          await ref.read(rustServiceProvider).removeUsername();
                          if (!mounted || !dialogContext.mounted) return;
                          setState(() => _username = null);
                          Navigator.pop(dialogContext);
                        } catch (failure) {
                          setDialogState(() {
                            error = UxCopy.rustError(dialogContext, failure);
                            saving = false;
                          });
                        }
                      },
                child: const Text('Remove'),
              ),
            TextButton(
              onPressed: saving ? null : () => Navigator.pop(dialogContext),
              child: Text(AppLocalizations.of(context)!.cancel),
            ),
            FilledButton(
              onPressed: saving
                  ? null
                  : () async {
                      final username = controller.text
                          .trim()
                          .replaceFirst(RegExp(r'^@'), '')
                          .toLowerCase();
                      if (username == _username) {
                        Navigator.pop(dialogContext);
                        return;
                      }
                      setDialogState(() {
                        saving = true;
                        error = '';
                      });
                      try {
                        final available = await ref
                            .read(rustServiceProvider)
                            .isUsernameAvailable(username);
                        if (!available) {
                          setDialogState(() {
                            error = 'That username is already taken.';
                            saving = false;
                          });
                          return;
                        }
                        await ref
                            .read(rustServiceProvider)
                            .setUsername(username);
                        if (!mounted || !dialogContext.mounted) return;
                        setState(() => _username = username);
                        Navigator.pop(dialogContext);
                      } catch (failure) {
                        setDialogState(() {
                          error = UxCopy.rustError(dialogContext, failure);
                          saving = false;
                        });
                      }
                    },
              child: Text(saving ? 'Saving…' : 'Save'),
            ),
          ],
        ),
      ),
    );
    controller.dispose();
  }

  Future<void> _showDisappearingTimerDialog() async {
    final contacts = ref.read(contactsProvider);
    if (contacts.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Add a contact before setting a timer.')),
      );
      return;
    }

    final selected = await showDialog<(String, int)>(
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
                        child: Text(
                          contact.displayName,
                          overflow: TextOverflow.ellipsis,
                        ),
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
    if (selected == null || !mounted) return;
    await _save('disappearingTimer', () async {
      await ref
          .read(rustServiceProvider)
          .setConversationDisappearingTimer('conv_${selected.$1}', selected.$2);
    });
  }

  @override
  Widget build(BuildContext context) {
    if (_loading) {
      return Scaffold(
        appBar: AppBar(title: const Text('Privacy controls')),
        body: const Center(child: CircularProgressIndicator()),
      );
    }
    if (_error != null && _saving == null) {
      return Scaffold(
        appBar: AppBar(title: const Text('Privacy controls')),
        body: Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  Icons.shield_outlined,
                  size: 56,
                  color: Theme.of(context).colorScheme.error,
                ),
                const SizedBox(height: 12),
                Text(_error!, textAlign: TextAlign.center),
                const SizedBox(height: 12),
                FilledButton.icon(
                  onPressed: _load,
                  icon: const Icon(Icons.refresh),
                  label: const Text('Try again'),
                ),
              ],
            ),
          ),
        ),
      );
    }

    return Scaffold(
      appBar: AppBar(
        title: const Text('Privacy controls'),
        actions: [
          IconButton(
            tooltip: 'Refresh privacy settings',
            onPressed: _saving == null ? _load : null,
            icon: const Icon(Icons.refresh),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_saving != null) const LinearProgressIndicator(),
          if (_error != null)
            Semantics(
              liveRegion: true,
              child: MaterialBanner(
                content: Text(_error!),
                leading: const Icon(Icons.error_outline),
                actions: [
                  TextButton(
                    onPressed: () => setState(() => _error = null),
                    child: const Text('Dismiss'),
                  ),
                ],
              ),
            ),
          _sectionTitle(context, 'Account protection'),
          ListTile(
            leading: const Icon(Icons.pin_outlined),
            title: const Text('Registration Lock'),
            subtitle: Text(
              _registrationLock
                  ? 'PIN required to register on a new device'
                  : 'Protect account registration with a PIN',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: _saving == null ? _showRegistrationLockDialog : null,
          ),
          ListTile(
            leading: const Icon(Icons.alternate_email),
            title: Text(AppLocalizations.of(context)!.contactUsernameTab),
            subtitle: Text(_username == null ? 'Not set' : '@$_username'),
            trailing: const Icon(Icons.chevron_right),
            onTap: _saving == null ? _showUsernameDialog : null,
          ),
          const Divider(),
          _sectionTitle(context, 'Messaging privacy'),
          SwitchListTile(
            secondary: const Icon(Icons.mark_email_read_outlined),
            title: const Text('Read receipts'),
            subtitle: const Text(
              'Let contacts know when you have read messages',
            ),
            value: _readReceipts,
            onChanged: _saving == null ? _setReadReceipts : null,
          ),
          SwitchListTile(
            secondary: const Icon(Icons.edit_note),
            title: const Text('Typing indicators'),
            subtitle: const Text('Let contacts know when you are typing'),
            value: _typingIndicators,
            onChanged: _saving == null ? _setTypingIndicators : null,
          ),
          SwitchListTile(
            secondary: const Icon(Icons.visibility_off_outlined),
            title: const Text('Sealed Sender'),
            subtitle: const Text(
              'Hide sender identity from the relay where supported',
            ),
            value: _sealedSender,
            onChanged: _saving == null ? _setSealedSender : null,
          ),
          if (_sealedSender)
            SwitchListTile(
              contentPadding: const EdgeInsetsDirectional.only(
                start: 56,
                end: 16,
              ),
              title: const Text('Allow non-contacts'),
              subtitle: const Text(
                'Permit sealed messages from people not in your contacts',
              ),
              value: _allowNonContacts,
              onChanged: _saving == null ? _setAllowNonContacts : null,
            ),
          SwitchListTile(
            secondary: const Icon(Icons.keyboard_hide_outlined),
            title: const Text('Incognito Keyboard'),
            subtitle: const Text(
              'Disable keyboard learning, suggestions, and autocorrect',
            ),
            value: _incognitoKeyboard,
            onChanged: _saving == null ? _setIncognitoKeyboard : null,
          ),
          ListTile(
            leading: const Icon(Icons.timer_outlined),
            title: const Text('Disappearing Messages'),
            subtitle: const Text(
              'Choose a conversation and set its message timer',
            ),
            trailing: const Icon(Icons.chevron_right),
            onTap: _saving == null ? _showDisappearingTimerDialog : null,
          ),
          const SizedBox(height: 12),
          Text(
            'Privacy settings are stored on this device and applied by the secure messaging service.',
            style: Theme.of(context).textTheme.bodySmall?.copyWith(
              color: Theme.of(context).colorScheme.onSurfaceVariant,
            ),
          ),
        ],
      ),
    );
  }

  Widget _sectionTitle(BuildContext context, String title) => Padding(
    padding: const EdgeInsets.only(bottom: 8, top: 8),
    child: Text(title, style: Theme.of(context).textTheme.titleMedium),
  );
}
