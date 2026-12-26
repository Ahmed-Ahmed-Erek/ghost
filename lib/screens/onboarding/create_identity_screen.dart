import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:qr_flutter/qr_flutter.dart';
import '../../l10n/ux_copy.dart';
import '../../providers/auth_provider.dart';
import '../../services/rust_service.dart';
import '../home_shell.dart';

class CreateIdentityScreen extends ConsumerStatefulWidget {
  const CreateIdentityScreen({super.key});

  @override
  ConsumerState<CreateIdentityScreen> createState() =>
      _CreateIdentityScreenState();
}

class _CreateIdentityScreenState extends ConsumerState<CreateIdentityScreen> {
  final _name = TextEditingController();
  final _pin = TextEditingController();
  String? _error;
  String? _qrData;
  String? _username;
  int _step = 0;
  bool _loading = false;
  bool _phraseSaved = false;
  bool _skipDetails = false;

  int get _pinStrength {
    final pin = _pin.text;
    if (pin.length < 6) return 0;
    if (pin.length < 8 || RegExp(r'^(\d)\1+$').hasMatch(pin)) return 1;
    return 2;
  }

  Future<void> _createIdentity() async {
    if (_name.text.trim().isEmpty) {
      setState(() => _error = UxCopy.text(context, 'nameRequired'));
      return;
    }
    if (_pin.text.length < 6) {
      setState(() => _error = UxCopy.text(context, 'pinTooShort'));
      return;
    }
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      await ref
          .read(authProvider.notifier)
          .createIdentity(_name.text.trim(), _pin.text);
      if (!mounted) return;
      setState(() {
        _step = 1;
      });
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _finishSecurityCheck() async {
    if (!_phraseSaved) return;
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final service = ref.read(rustServiceProvider);
      final qrData = await service.finishIdentitySetup(_pin.text);
      final username = await service.assignSuggestedUsername(_name.text.trim());
      if (qrData.isEmpty) throw StateError('QR data is not available');
      if (!mounted) return;
      setState(() {
        _qrData = qrData;
        _username = username;
        _step = 2;
      });
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _copyUsername() async {
    final username = _username;
    if (username == null) return;
    await Clipboard.setData(ClipboardData(text: '@$username'));
    if (!mounted) return;
    ScaffoldMessenger.of(
      context,
    ).showSnackBar(SnackBar(content: Text(UxCopy.text(context, 'copied'))));
  }

  void _goToHome() {
    Navigator.of(context).pushReplacement(
      MaterialPageRoute<void>(builder: (_) => const HomeShell()),
    );
  }

  @override
  Widget build(BuildContext context) {
    String copy(String key) => UxCopy.text(context, key);
    return Scaffold(
      appBar: AppBar(
        title: Text(
          copy(
            _step == 0
                ? 'identityTitle'
                : _step == 1
                ? 'securityTitle'
                : 'readyTitle',
          ),
        ),
      ),
      body: SafeArea(
        child: FocusTraversalGroup(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(24),
            child: AnimatedSwitcher(
              duration: const Duration(milliseconds: 180),
              child: switch (_step) {
                0 => _identityStep(copy),
                1 => _securityStep(copy),
                _ => _readyStep(copy),
              },
            ),
          ),
        ),
      ),
    );
  }

  Widget _identityStep(String Function(String) copy) => Column(
    key: const ValueKey('identity-step'),
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Text(copy('identityIntro'), style: Theme.of(context).textTheme.bodyLarge),
      const SizedBox(height: 24),
      TextField(
        controller: _name,
        textCapitalization: TextCapitalization.words,
        textInputAction: TextInputAction.next,
        decoration: InputDecoration(
          labelText: copy('displayName'),
          prefixIcon: const Icon(Icons.person_outline),
        ),
      ),
      const SizedBox(height: 18),
      TextField(
        controller: _pin,
        obscureText: true,
        keyboardType: TextInputType.number,
        textInputAction: TextInputAction.done,
        inputFormatters: [FilteringTextInputFormatter.digitsOnly],
        maxLength: 32,
        onChanged: (_) => setState(() {}),
        onSubmitted: (_) {
          if (!_loading) _createIdentity();
        },
        decoration: InputDecoration(
          labelText: copy('pin'),
          helperText: copy('pinHelper'),
          prefixIcon: const Icon(Icons.lock_outline),
        ),
      ),
      const SizedBox(height: 6),
      Semantics(
        label: '${copy('pinStrength')}: ${copy(_strengthLabel)}',
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('${copy('pinStrength')}: ${copy(_strengthLabel)}'),
            const SizedBox(height: 6),
            LinearProgressIndicator(
              value: _pinStrength / 2,
              minHeight: 8,
              borderRadius: BorderRadius.circular(8),
            ),
          ],
        ),
      ),
      if (_error != null) _errorMessage(_error!),
      const SizedBox(height: 28),
      FilledButton(
        onPressed: _loading ? null : _createIdentity,
        child: _loading
            ? const CircularProgressIndicator()
            : Text(copy('continue')),
      ),
    ],
  );

  String get _strengthLabel => switch (_pinStrength) {
    0 => 'weak',
    1 => 'fair',
    _ => 'strong',
  };

  Widget _securityStep(String Function(String) copy) => Column(
    key: const ValueKey('security-step'),
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const Icon(Icons.verified_user_outlined, size: 56),
      const SizedBox(height: 16),
      Text(copy('securityIntro'), style: Theme.of(context).textTheme.bodyLarge),
      if (!_skipDetails) ...[
        const SizedBox(height: 12),
        Text(copy('securityDetail')),
      ],
      TextButton(
        onPressed: () => setState(() => _skipDetails = true),
        child: Text(copy('skipExplanation')),
      ),
      CheckboxListTile(
        contentPadding: EdgeInsets.zero,
        value: _phraseSaved,
        onChanged: (value) => setState(() => _phraseSaved = value ?? false),
        title: Text(copy('backupAcknowledgement')),
        controlAffinity: ListTileControlAffinity.leading,
      ),
      if (_error != null) _errorMessage(_error!),
      const SizedBox(height: 12),
      FilledButton(
        onPressed: _loading || !_phraseSaved ? null : _finishSecurityCheck,
        child: _loading
            ? const CircularProgressIndicator()
            : Text(copy('ready')),
      ),
    ],
  );

  Widget _readyStep(String Function(String) copy) => Column(
    key: const ValueKey('ready-step'),
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const Icon(Icons.check_circle_outline, size: 60),
      const SizedBox(height: 16),
      Text(copy('readyIntro'), style: Theme.of(context).textTheme.bodyLarge),
      if (_qrData != null) ...[
        const SizedBox(height: 20),
        Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 240),
            child: AspectRatio(
              aspectRatio: 1,
              child: QrImageView(data: _qrData!, backgroundColor: Colors.white),
            ),
          ),
        ),
      ],
      const SizedBox(height: 16),
      Card(
        child: ListTile(
          title: Text(copy('username')),
          subtitle: SelectableText('@${_username ?? ''}'),
          trailing: IconButton(
            tooltip: copy('copyUsername'),
            onPressed: _copyUsername,
            icon: const Icon(Icons.copy),
          ),
        ),
      ),
      const SizedBox(height: 24),
      FilledButton(onPressed: _goToHome, child: Text(copy('finish'))),
    ],
  );

  Widget _errorMessage(String message) => Padding(
    padding: const EdgeInsets.only(top: 16),
    child: Semantics(
      liveRegion: true,
      child: Text(
        message,
        style: TextStyle(color: Theme.of(context).colorScheme.error),
      ),
    ),
  );

  @override
  void dispose() {
    _name.dispose();
    _pin.dispose();
    super.dispose();
  }
}
