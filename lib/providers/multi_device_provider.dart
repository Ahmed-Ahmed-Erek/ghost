import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

/// Represents a linked device in the multi-device setup
class LinkedDevice {
  final String deviceId;
  final String deviceName;
  final String fingerprint;
  final String publicKey;
  final bool isCurrent;
  final DateTime addedAt;
  final DateTime lastSeenAt;
  final DeviceStatus status;
  final String? syncSessionId;
  final String? merkleRoot;
  final int chainIndex;

  LinkedDevice({
    required this.deviceId,
    required this.deviceName,
    required this.fingerprint,
    required this.publicKey,
    required this.isCurrent,
    required this.addedAt,
    required this.lastSeenAt,
    required this.status,
    this.syncSessionId,
    this.merkleRoot,
    this.chainIndex = 0,
  });

  LinkedDevice copyWith({
    String? deviceId,
    String? deviceName,
    String? fingerprint,
    String? publicKey,
    bool? isCurrent,
    DateTime? addedAt,
    DateTime? lastSeenAt,
    DeviceStatus? status,
    String? syncSessionId,
    String? merkleRoot,
    int? chainIndex,
  }) {
    return LinkedDevice(
      deviceId: deviceId ?? this.deviceId,
      deviceName: deviceName ?? this.deviceName,
      fingerprint: fingerprint ?? this.fingerprint,
      publicKey: publicKey ?? this.publicKey,
      isCurrent: isCurrent ?? this.isCurrent,
      addedAt: addedAt ?? this.addedAt,
      lastSeenAt: lastSeenAt ?? this.lastSeenAt,
      status: status ?? this.status,
      syncSessionId: syncSessionId ?? this.syncSessionId,
      merkleRoot: merkleRoot ?? this.merkleRoot,
      chainIndex: chainIndex ?? this.chainIndex,
    );
  }
}

enum DeviceStatus { active, syncing, offline, revoked }

/// Sync session between devices (Sesame Double Ratchet)
class SyncSession {
  final String sessionId;
  final String initiatorDeviceId;
  final String targetDeviceId;
  final SyncPhase phase;
  final DateTime startedAt;
  final DateTime? completedAt;
  final String? error;
  final int messagesSynced;
  final int totalMessages;
  final String? merkleRoot;

  SyncSession({
    required this.sessionId,
    required this.initiatorDeviceId,
    required this.targetDeviceId,
    required this.phase,
    required this.startedAt,
    this.completedAt,
    this.error,
    this.messagesSynced = 0,
    this.totalMessages = 0,
    this.merkleRoot,
  });
}

enum SyncPhase {
  initiated,
  exchangingKeys,
  syncingMessages,
  syncingContacts,
  syncingGroups,
  verifyingConsistency,
  completed,
  failed,
}

/// Sesame-style multi-device sync service — true per-device Double Ratchet + Merkle sync + ghost_link QR
class MultiDeviceSyncService {
  final RustService _rust;
  final StreamController<SyncSession> _syncSessionController =
      StreamController<SyncSession>.broadcast();
  final StreamController<LinkedDevice> _deviceChangeController =
      StreamController<LinkedDevice>.broadcast();

  MultiDeviceSyncService(this._rust);

  Stream<SyncSession> get syncSessionStream => _syncSessionController.stream;
  Stream<LinkedDevice> get deviceChangeStream => _deviceChangeController.stream;

  /// Generate a short-lived, Ed25519-signed ghost_link URI for the pairing QR.
  /// X25519 public material and a unique pairing identifier are bound to the signature.
  Future<String> generatePairingUri({String? deviceName}) async {
    return rust_api.generateGhostLink(deviceName: deviceName);
  }

  /// Verify a ghost_link QR string (signature + freshness)
  Future<bool> verifyPairingCode(String code) async {
    final trimmed = code.trim();
    if (trimmed.isEmpty) return false;
    // Try Rust verification for URI format
    if (trimmed.startsWith('ghost_link://') || trimmed.startsWith('ghost://')) {
      return rust_api.verifyGhostLink(uri: trimmed);
    }
    return false;
  }

  /// Link a new device using QR code pairing — true X3DH + X25519+HKDF + Ed25519 verification.
  Future<LinkingResult> linkDevice({
    required String deviceName,
    required String pairingCode,
  }) async {
    try {
      final code = pairingCode.trim();
      if (code.isEmpty) throw FormatException('Pairing code empty');
      // Prefer the secure ghost_link flow: Rust verifies signature and derives shared key via X25519+HKDF
      if (code.startsWith('ghost_link://') || code.startsWith('ghost://')) {
        // verify first for UX error
        final valid = await verifyPairingCode(code);
        if (!valid) {
          throw Exception('Invalid ghost_link signature or expired QR');
        }
        final deviceId = await rust_api.completeGhostPairing(qrData: code);
        return LinkingResult(
          success: true,
          sessionId: 'pair_$deviceId',
          targetDeviceId: deviceId,
        );
      }
      throw FormatException(
        'Only signed ghost_link pairing QR codes are supported',
      );
    } catch (e) {
      return LinkingResult(success: false, error: e.toString());
    }
  }

  /// Initiate sync with a linked device (Sesame ratchet + Merkle)
  Future<SyncSession> startSync(String targetDeviceId) async {
    final sessionId = 'sync_${DateTime.now().millisecondsSinceEpoch}';
    final myDeviceId = await _getMyDeviceId();

    final session = SyncSession(
      sessionId: sessionId,
      initiatorDeviceId: myDeviceId,
      targetDeviceId: targetDeviceId,
      phase: SyncPhase.initiated,
      startedAt: DateTime.now(),
    );

    _syncSessionController.add(session);
    unawaited(_performSync(session));
    return session;
  }

  Future<void> _performSync(SyncSession session) async {
    try {
      _updateSession(session.copyWith(phase: SyncPhase.exchangingKeys));
      await _exchangeSyncKeys(session);

      _updateSession(session.copyWith(phase: SyncPhase.syncingMessages));
      await _syncMessages(session);

      _updateSession(session.copyWith(phase: SyncPhase.syncingContacts));
      await _syncContacts(session);

      _updateSession(session.copyWith(phase: SyncPhase.syncingGroups));
      await _syncGroups(session);

      _updateSession(session.copyWith(phase: SyncPhase.verifyingConsistency));
      await _verifyConsistency(session);

      _updateSession(
        session.copyWith(
          phase: SyncPhase.completed,
          completedAt: DateTime.now(),
        ),
      );
    } catch (e) {
      _updateSession(
        session.copyWith(phase: SyncPhase.failed, error: e.toString()),
      );
    }
  }

  Future<void> _exchangeSyncKeys(SyncSession session) async {
    // Sesame per-device chain: derive shared sync keys via X25519+HKDF, advance chain ratchet
    await rust_api.exchangeSyncKeys(
      targetDeviceId: session.targetDeviceId,
      sessionId: session.sessionId,
    );
  }

  Future<void> _syncMessages(SyncSession session) async {
    // Delta sync via sequence numbers + Merkle tree (device_messages)
    final messages = await rust_api.getMessagesForSync(
      targetDeviceId: session.targetDeviceId,
      afterSequence: BigInt.from(0),
      limit: 1000,
    );

    _updateSession(session.copyWith(totalMessages: messages.length));

    for (int i = 0; i < messages.length; i += 50) {
      final batch = messages.skip(i).take(50).toList();
      await rust_api.sendSyncBatch(
        targetDeviceId: session.targetDeviceId,
        sessionId: session.sessionId,
        messages: batch,
      );
      _updateSession(
        session.copyWith(
          messagesSynced: (i + batch.length).clamp(0, messages.length).toInt(),
        ),
      );
    }
    // Persist history for Merkle consistency
    final root = await rust_api.getDeviceMerkleRoot(
      deviceId: session.targetDeviceId,
    );
    _updateSession(session.copyWith(merkleRoot: root));
  }

  Future<void> _syncContacts(SyncSession session) async {
    final contacts = await rust_api.getContactsForSync(
      targetDeviceId: session.targetDeviceId,
    );
    if (contacts.isNotEmpty) {
      await rust_api.sendSyncBatch(
        targetDeviceId: session.targetDeviceId,
        sessionId: session.sessionId,
        messages: contacts,
      );
    }
  }

  Future<void> _syncGroups(SyncSession session) async {
    final groups = await rust_api.getGroupsForSync(
      targetDeviceId: session.targetDeviceId,
    );
    if (groups.isNotEmpty) {
      await rust_api.sendSyncBatch(
        targetDeviceId: session.targetDeviceId,
        sessionId: session.sessionId,
        messages: groups,
      );
    }
  }

  Future<void> _verifyConsistency(SyncSession session) async {
    // Merkle root hash comparison across both devices' message history
    await rust_api.verifySyncConsistency(
      targetDeviceId: session.targetDeviceId,
      sessionId: session.sessionId,
    );
  }

  void _updateSession(SyncSession session) {
    _syncSessionController.add(session);
  }

  /// Revoke a linked device (companion unlink)
  Future<void> revokeDevice(String deviceId) async {
    await _rust.revokeTrustedDevice(deviceId);
    _deviceChangeController.add(
      LinkedDevice(
        deviceId: deviceId,
        deviceName: '',
        fingerprint: '',
        publicKey: '',
        isCurrent: false,
        addedAt: DateTime.now(),
        lastSeenAt: DateTime.now(),
        status: DeviceStatus.revoked,
      ),
    );
  }

  /// Get all linked devices with Sesame chain state & Merkle roots
  Future<List<LinkedDevice>> getLinkedDevices() async {
    final devices = await _rust.getTrustedDevices();
    final list = <LinkedDevice>[];
    for (final d in devices) {
      final deviceId = d['deviceId'] as String;
      final root = await rust_api.getDeviceMerkleRoot(deviceId: deviceId);
      int chainIdx = 0;
      final state = await rust_api.getDeviceChainState(deviceId: deviceId);
      if (state != null) chainIdx = state.$2.toInt();
      list.add(
        LinkedDevice(
          deviceId: deviceId,
          deviceName: d['deviceName'] as String,
          fingerprint: d['fingerprint'] as String,
          publicKey: d['publicKey'] as String,
          isCurrent: d['isActive'] as bool,
          addedAt: DateTime.fromMillisecondsSinceEpoch(d['addedAt'] as int),
          lastSeenAt: DateTime.fromMillisecondsSinceEpoch(
            d['lastSeenAt'] as int,
          ),
          status: d['isActive'] as bool
              ? DeviceStatus.active
              : DeviceStatus.offline,
          merkleRoot: root,
          chainIndex: chainIdx,
        ),
      );
    }
    return list;
  }

  Future<String> _getMyDeviceId() async {
    final id = await _rust.getMyPeerId();
    if (id.trim().isNotEmpty) return id;
    final profile = await _rust.getProfile();
    final profileId = profile?['userId'];
    if (profileId is String && profileId.trim().isNotEmpty) return profileId;
    throw StateError('No initialized identity is available for device sync');
  }

  void dispose() {
    _syncSessionController.close();
    _deviceChangeController.close();
  }
}

class LinkingResult {
  final bool success;
  final String? sessionId;
  final String? targetDeviceId;
  final String? error;

  LinkingResult({
    required this.success,
    this.sessionId,
    this.targetDeviceId,
    this.error,
  });
}

/// Extension for SyncSession copyWith
extension SyncSessionExtension on SyncSession {
  SyncSession copyWith({
    String? sessionId,
    String? initiatorDeviceId,
    String? targetDeviceId,
    SyncPhase? phase,
    DateTime? startedAt,
    DateTime? completedAt,
    String? error,
    int? messagesSynced,
    int? totalMessages,
    String? merkleRoot,
  }) {
    return SyncSession(
      sessionId: sessionId ?? this.sessionId,
      initiatorDeviceId: initiatorDeviceId ?? this.initiatorDeviceId,
      targetDeviceId: targetDeviceId ?? this.targetDeviceId,
      phase: phase ?? this.phase,
      startedAt: startedAt ?? this.startedAt,
      completedAt: completedAt ?? this.completedAt,
      error: error ?? this.error,
      messagesSynced: messagesSynced ?? this.messagesSynced,
      totalMessages: totalMessages ?? this.totalMessages,
      merkleRoot: merkleRoot ?? this.merkleRoot,
    );
  }
}

/// Provider for multi-device sync service
final multiDeviceSyncServiceProvider = Provider<MultiDeviceSyncService>((ref) {
  final service = MultiDeviceSyncService(ref.read(rustServiceProvider));
  ref.onDispose(service.dispose);
  return service;
});

/// State notifier for linked devices
class LinkedDevicesNotifier extends StateNotifier<List<LinkedDevice>> {
  final MultiDeviceSyncService _service;
  final void Function(AsyncValue<void> state) _onLoadState;

  LinkedDevicesNotifier(this._service, this._onLoadState) : super([]) {
    unawaited(_loadDevices());
  }

  Future<void> _loadDevices() async {
    _onLoadState(const AsyncValue.loading());
    try {
      final devices = await _service.getLinkedDevices();
      state = devices;
      _onLoadState(const AsyncValue.data(null));
    } catch (error, stackTrace) {
      _onLoadState(AsyncValue.error(error, stackTrace));
    }
  }

  Future<void> reload() async => _loadDevices();

  Future<LinkingResult> linkDevice(
    String deviceName,
    String pairingCode,
  ) async {
    final result = await _service.linkDevice(
      deviceName: deviceName,
      pairingCode: pairingCode,
    );
    if (result.success) {
      await _loadDevices();
    }
    return result;
  }

  Future<void> revokeDevice(String deviceId) async {
    await _service.revokeDevice(deviceId);
    await _loadDevices();
  }

  Future<SyncSession> startSync(String deviceId) =>
      _service.startSync(deviceId);

  Future<String> generatePairingUri({String? deviceName}) =>
      _service.generatePairingUri(deviceName: deviceName);

  Future<bool> verifyPairingCode(String code) =>
      _service.verifyPairingCode(code);
}

/// Provider for linked devices
final linkedDevicesLoadStateProvider = StateProvider<AsyncValue<void>>(
  (ref) => const AsyncValue.loading(),
);

final linkedDevicesProvider =
    StateNotifierProvider<LinkedDevicesNotifier, List<LinkedDevice>>(
      (ref) => LinkedDevicesNotifier(
        ref.read(multiDeviceSyncServiceProvider),
        (state) =>
            ref.read(linkedDevicesLoadStateProvider.notifier).state = state,
      ),
    );

/// Provider for active sync session
final activeSyncSessionProvider = StreamProvider<SyncSession?>((ref) {
  return ref
      .read(multiDeviceSyncServiceProvider)
      .syncSessionStream
      .map<SyncSession?>((session) => session);
});
