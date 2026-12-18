import 'dart:async';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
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
  final bool initiallyLocked;
  const LockScreen({
    super.key,
    required this.child,
    this.initiallyLocked = true,
  });

  @override
  ConsumerState<LockScreen> createState() => _LockScreenState();
}

class _LockScreenState extends ConsumerState<LockScreen> with WidgetsBindingObserver {
  late bool _isLocked;

  @override
  void initState() {
    super.initState();
    _isLocked = widget.initiallyLocked;
    WidgetsBinding.instance.addObserver(this);
    _applyFlagSecure(true);
  }
  Timer? _lockTimer;
  static const _flagSecureChannel = MethodChannel('ghost_sovereign/flag_secure');
  final _pinCtrl = TextEditingController();
  String? _pinError;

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
              const Text(
                'Unlock with your profile PIN to decrypt the local identity keys.',
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 16),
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
