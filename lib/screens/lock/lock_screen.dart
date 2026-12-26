import 'dart:async';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:local_auth/local_auth.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

enum AutoLockTimeout { instant, seconds30, minute1, minute5, never }

extension AutoLockTimeoutExt on AutoLockTimeout {
  Duration? get duration {
    switch (this) {
      case AutoLockTimeout.instant: return Duration.zero;
      case AutoLockTimeout.seconds30: return const Duration(seconds: 30);
      case AutoLockTimeout.minute1: return const Duration(minutes: 1);
      case AutoLockTimeout.minute5: return const Duration(minutes: 5);
      case AutoLockTimeout.never: return null;
    }
  }
  String get label {
    switch (this) {
      case AutoLockTimeout.instant: return 'Instant';
      case AutoLockTimeout.seconds30: return '30 seconds';
      case AutoLockTimeout.minute1: return '1 minute';
      case AutoLockTimeout.minute5: return '5 minutes';
      case AutoLockTimeout.never: return 'Never';
    }
  }
}

final autoLockTimeoutProvider = StateProvider<AutoLockTimeout>((ref) => AutoLockTimeout.instant);
final flagSecureProvider = StateProvider<bool>((ref) => true);

class LockScreen extends ConsumerStatefulWidget {
  final Widget child;
  const LockScreen({super.key, required this.child});

  @override
  ConsumerState<LockScreen> createState() => _LockScreenState();
}

class _LockScreenState extends ConsumerState<LockScreen> with WidgetsBindingObserver {
  final LocalAuthentication _auth = LocalAuthentication();
  bool _isLocked = false;
  Timer? _lockTimer;
  static const _flagSecureChannel = MethodChannel('ghost_sovereign/flag_secure');
  final _pinCtrl = TextEditingController();
  String? _pinError;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _applyFlagSecure(true);
  }

  void _applyFlagSecure(bool enable) {
    try {
      _flagSecureChannel.invokeMethod('setFlagSecure', {'enable': enable});
    } catch (_) {
      final _ = null;
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused) {
      final timeout = ref.read(autoLockTimeoutProvider).duration;
      if (timeout == null) return; // never
      if (timeout == Duration.zero) {
        if (mounted) setState(() => _isLocked = true);
      } else {
        _lockTimer?.cancel();
        _lockTimer = Timer(timeout, () {
          if (mounted) setState(() => _isLocked = true);
        });
      }
    } else if (state == AppLifecycleState.resumed) {
      _lockTimer?.cancel();
      // keep locked until explicit unlock
    }
  }

  Future<void> _unlock() async {
    try {
      final canCheck = await _auth.canCheckBiometrics.catchError((_) => false);
      final available = await _auth.isDeviceSupported().catchError((_) => false);
      // If biometrics unavailable, fall through to PIN (no silent failure).
      if (canCheck == true && available == true) {
        final authenticated = await _auth.authenticate(
          localizedReason: 'Unlock Ghost Sovereign',
          options: const AuthenticationOptions(biometricOnly: false, stickyAuth: true),
        );
        if (authenticated && mounted) setState(() => _isLocked = false);
        return;
      }
      // No biometric path: user must use PIN below (do not auto-unlock).
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Biometrics unavailable — enter PIN below')),
        );
      }
    } catch (e) {
      final _ = e;
    }
  }

  Future<void> _unlockWithPin() async {
    final pin = _pinCtrl.text.trim();
    if (pin.length < 6) {
      setState(() => _pinError = 'PIN must be at least 6 digits');
      return;
    }
    setState(() => _pinError = null);
    try {
      final ok = await rust_api.unlockProfile(pin: pin);
      if (ok && mounted) {
        _pinCtrl.clear();
        setState(() => _isLocked = false);
      } else if (mounted) {
        setState(() => _pinError = 'Incorrect PIN');
      }
    } catch (e) {
      if (mounted) setState(() => _pinError = 'Unlock failed: $e');
    }
  }

  @override
  Widget build(BuildContext context) {
    final flagSecure = ref.watch(flagSecureProvider);
    // re-apply when toggled
    WidgetsBinding.instance.addPostFrameCallback((_) => _applyFlagSecure(flagSecure));
    if (_isLocked) {
      return Scaffold(
        body: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(24),
            child: Column(mainAxisSize: MainAxisSize.min, children: [
              const Icon(Icons.lock, size: 80),
              const SizedBox(height: 20),
              const Text('Ghost Sovereign is locked'),
              const SizedBox(height: 8),
              Text('Auto-lock: ${ref.watch(autoLockTimeoutProvider).label}', style: const TextStyle(fontSize: 12, color: Colors.grey)),
              const SizedBox(height: 20),
              ElevatedButton(onPressed: _unlock, child: const Text('Unlock with biometrics')),
              const SizedBox(height: 16),
              const Divider(),
              const Text('Or enter PIN', style: TextStyle(fontSize: 12, color: Colors.grey)),
              const SizedBox(height: 8),
              Semantics(
                label: 'PIN fallback',
                textField: true,
                child: TextField(
                  controller: _pinCtrl,
                  obscureText: true,
                  keyboardType: TextInputType.number,
                  maxLength: 32,
                  decoration: InputDecoration(
                    labelText: 'Security PIN',
                    errorText: _pinError,
                    border: const OutlineInputBorder(),
                  ),
                  onSubmitted: (_) => _unlockWithPin(),
                ),
              ),
              const SizedBox(height: 8),
              FilledButton(onPressed: _unlockWithPin, child: const Text('Unlock with PIN')),
              const SizedBox(height: 12),
              TextButton(onPressed: () => ref.read(autoLockTimeoutProvider.notifier).state = AutoLockTimeout.never, child: const Text('Disable auto-lock (not recommended)')),
            ]),
          ),
        ),
      );
    }
    return widget.child;
  }

  @override
  void dispose() {
    _lockTimer?.cancel();
    _pinCtrl.dispose();
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }
}
