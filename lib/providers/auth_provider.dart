import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart';
import 'package:uuid/uuid.dart';

enum AuthState { uninitialized, onboarding, authenticated, error }

final authProvider =
    NotifierProvider<AuthNotifier, AuthState>(AuthNotifier.new);

final currentProfileProvider = StateProvider<Profile?>((ref) => null);

class TrustedDevice {
  final String deviceId;
  final String deviceName;
  final String fingerprint;
  final bool isActive;
  final int lastSeenAt;

  const TrustedDevice({
    required this.deviceId,
    required this.deviceName,
    required this.fingerprint,
    required this.isActive,
    required this.lastSeenAt,
  });
}

final trustedDevicesProvider =
    FutureProvider<List<TrustedDevice>>((ref) async {
  final devices = await ref.read(rustServiceProvider).getTrustedDevices();
  return devices
      .map((device) => TrustedDevice(
            deviceId: device['deviceId'] as String,
            deviceName: device['deviceName'] as String,
            fingerprint: device['fingerprint'] as String,
            isActive: device['isActive'] as bool,
            lastSeenAt: device['lastSeenAt'] as int,
          ))
      .toList();
});

class AuthNotifier extends Notifier<AuthState> {
  @override
  AuthState build() {
    _init();
    return AuthState.uninitialized;
  }

  Future<void> _init() async {
    try {
      final rust = ref.read(rustServiceProvider);
      final profile = await rust.getProfile();
      if (profile == null) {
        state = AuthState.onboarding;
        return;
      }

      final userId = profile['userId'];
      final displayName = profile['displayName'];
      final ed25519Public = profile['ed25519Public'];
      final protected = profile['protected'];
      if (userId is! String ||
          userId.isEmpty ||
          displayName is! String ||
          ed25519Public is! String ||
          protected is! bool) {
        throw const FormatException('Stored profile has invalid fields');
      }

      ref.read(currentProfileProvider.notifier).state = Profile(
        userId: userId,
        displayName: displayName,
        ed25519Public: ed25519Public,
        protected: protected,
      );
      state = AuthState.authenticated;
    } catch (_) {
      state = AuthState.error;
    }
  }

  Future<void> retryInit() async {
    state = AuthState.uninitialized;
    await _init();
  }

  /// Create a new identity with full validation
  Future<String> createIdentity(String name, String pin) async {
    if (name.trim().isEmpty) {
      throw ArgumentError('Display name cannot be empty');
    }
    if (name.length > 128) {
      throw ArgumentError('Display name is too long (max 128 characters)');
    }
    if (pin.length < 6) {
      throw ArgumentError('PIN must be at least 6 characters');
    }
    if (pin.length > 32) {
      throw ArgumentError('PIN is too long (max 32 characters)');
    }
    if (!RegExp(r'^[0-9]+$').hasMatch(pin)) {
      throw ArgumentError('PIN must contain only digits');
    }

    try {
      final rust = ref.read(rustServiceProvider);
      final mnemonic = await rust.createProfile(name.trim(), pin);

      if (mnemonic.trim().isEmpty) {
        throw Exception('Failed to generate mnemonic');
      }

      final words = mnemonic.trim().split(RegExp(r'\s+'));
      // BIP39 allows 12, 15, 18, 21, 24 words
      if (![12, 15, 18, 21, 24].contains(words.length)) {
        throw Exception('Invalid mnemonic format: expected 12, 15, 18, 21, or 24 words, got ${words.length}');
      }

      state = AuthState.authenticated;
      return mnemonic;
    } catch (e) {
      state = AuthState.error;
      rethrow;
    }
  }

  /// Restore identity from mnemonic with full validation
  Future<void> restoreIdentity(
      String mnemonic, String name, String pin) async {
    if (mnemonic.trim().isEmpty) {
      throw ArgumentError('Mnemonic cannot be empty');
    }
    if (name.trim().isEmpty) {
      throw ArgumentError('Display name cannot be empty');
    }
    if (name.length > 128) {
      throw ArgumentError('Display name is too long');
    }
    if (pin.length < 6) {
      throw ArgumentError('PIN must be at least 6 characters');
    }
    if (pin.length > 32) {
      throw ArgumentError('PIN is too long (max 32 characters)');
    }
    if (!RegExp(r'^[0-9]+$').hasMatch(pin)) {
      throw ArgumentError('PIN must contain only digits');
    }

    try {
      final words = mnemonic.trim().split(RegExp(r'\s+'));
      // BIP39 allows 12, 15, 18, 21, 24 words
      if (![12, 15, 18, 21, 24].contains(words.length)) {
        throw ArgumentError('Mnemonic must be 12, 15, 18, 21, or 24 words (got ${words.length})');
      }

      for (final word in words) {
        if (word.isEmpty) {
          throw ArgumentError('Invalid mnemonic: empty word');
        }
      }

      final rust = ref.read(rustServiceProvider);
      await rust.restoreProfile(mnemonic.trim(), name.trim(), pin);

      state = AuthState.authenticated;
    } catch (e) {
      state = AuthState.error;
      rethrow;
    }
  }

  /// Refresh authentication state after Rust has atomically activated an imported backup.
  Future<void> completeBackupRestore() async {
    final rust = ref.read(rustServiceProvider);
    await rust.activateRestoredProfile();
    final profile = await rust.getProfile();
    if (profile == null) {
      throw StateError('The restored backup does not contain a valid profile');
    }

    final userId = profile['userId'];
    final displayName = profile['displayName'];
    final ed25519Public = profile['ed25519Public'];
    final protected = profile['protected'];
    if (userId is! String ||
        userId.isEmpty ||
        displayName is! String ||
        ed25519Public is! String ||
        protected is! bool) {
      throw const FormatException('Restored profile has invalid fields');
    }

    ref.read(currentProfileProvider.notifier).state = Profile(
      userId: userId,
      displayName: displayName,
      ed25519Public: ed25519Public,
      protected: protected,
    );
    state = AuthState.authenticated;
  }

  /// Register current device as trusted
  Future<void> registerCurrentDevice(
    String deviceName,
    String fingerprint,
    String publicKey,
  ) async {
    if (deviceName.trim().isEmpty) {
      throw ArgumentError('Device name cannot be empty');
    }
    if (fingerprint.trim().isEmpty) {
      throw ArgumentError('Device fingerprint cannot be empty');
    }
    if (publicKey.trim().isEmpty) {
      throw ArgumentError('Device public key cannot be empty');
    }

    try {
      await ref.read(rustServiceProvider).registerTrustedDevice(
        _generateDeviceId(),
        deviceName.trim(),
        fingerprint.trim(),
        publicKey.trim(),
        true,
      );
    } catch (e) {
      rethrow;
    }
  }

  final _uuid = const Uuid();
  String _generateDeviceId() {
    return 'device_${_uuid.v4()}';
  }
}
