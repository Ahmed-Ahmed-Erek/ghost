import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:async';
import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:qr_flutter/qr_flutter.dart';
import '../../l10n/ux_copy.dart';
import '../../providers/multi_device_provider.dart';
import '../../services/rust_service.dart';
import '../../src/rust/api.dart' as rust_api;
import '../contacts/qr_scanner_screen.dart';

class DevicesScreen extends ConsumerStatefulWidget {
  const DevicesScreen({super.key});
  @override
  ConsumerState<DevicesScreen> createState() => _S();
}

class _S extends ConsumerState<DevicesScreen> {
  String? _pairingUri;
  bool _generating = false;
  bool _verifying = false;
  String? _pairingProgress;
  bool _pollingPairingRequest = false;
  DateTime? _lastPairingPollErrorAt;
  Timer? _pairingPollTimer;
  Timer? _pairingExpiryTimer;
  DateTime? _pairingDeadline;
  String? _pairingStatus;
  String? _pairingError;
  final Set<String> _shownPairingRequests = {};

  @override
  void initState() {
    super.initState();
    Future.microtask(() => ref.read(linkedDevicesProvider.notifier).reload());
  }

  @override
  void dispose() {
    _pairingPollTimer?.cancel();
    _pairingExpiryTimer?.cancel();
    super.dispose();
  }

  Future<void> _generateQr() async {
    setState(() {
      _generating = true;
      _pairingStatus = null;
      _pairingError = null;
    });
    try {
      final uri = await ref
          .read(linkedDevicesProvider.notifier)
          .generatePairingUri(deviceName: 'Ghost');
      setState(() {
        _pairingUri = uri;
        _pairingStatus = 'waiting';
        _pairingDeadline = DateTime.now().add(const Duration(minutes: 10));
      });
      _pairingPollTimer?.cancel();
      _pairingPollTimer = Timer.periodic(
        const Duration(seconds: 4),
        (_) => _pollPairingRequest(uri),
      );
      _pairingExpiryTimer?.cancel();
      _pairingExpiryTimer = Timer.periodic(
        const Duration(seconds: 1),
        (_) => _refreshPairingExpiry(uri),
      );
    } catch (e) {
      if (mounted) {
        setState(() {
          _pairingStatus = 'failed';
          _pairingError = UxCopy.rustError(context, e);
        });
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(UxCopy.rustError(context, e))));
      }
    } finally {
      if (mounted) setState(() => _generating = false);
    }
  }

  void _refreshPairingExpiry(String uri) {
    if (!mounted || _pairingUri != uri || _pairingStatus != 'waiting') return;
    if (_pairingDeadline != null &&
        !DateTime.now().isBefore(_pairingDeadline!)) {
      _pairingPollTimer?.cancel();
      _pairingExpiryTimer?.cancel();
      setState(() {
        _pairingStatus = 'failed';
        _pairingError = UxCopy.text(context, 'failedPairing');
      });
      return;
    }
    setState(() {});
  }

  String _pairingCountdown() {
    final deadline = _pairingDeadline;
    if (deadline == null) return '';
    final seconds = deadline.difference(DateTime.now()).inSeconds.clamp(0, 600);
    final minutes = (seconds ~/ 60).toString().padLeft(2, '0');
    final remaining = (seconds % 60).toString().padLeft(2, '0');
    return UxCopy.text(
      context,
      'pairingExpires',
    ).replaceAll('{minutes}', minutes).replaceAll('{seconds}', remaining);
  }

  Future<void> _pollPairingRequest(String uri) async {
    if (_pollingPairingRequest || !mounted || _pairingUri != uri) return;
    _pollingPairingRequest = true;
    var approvalAttempted = false;
    try {
      final requestJson = await rust_api.pollGhostLinkRequest(qrData: uri);
      if (requestJson == null || !mounted) return;
      final request = jsonDecode(requestJson);
      if (request is! Map<String, dynamic> ||
          request['requesterId'] is! String ||
          request['requestHash'] is! String) {
        throw const FormatException('Invalid pairing request response');
      }
      final requesterId = request['requesterId'] as String;
      if (!_shownPairingRequests.add(requesterId)) return;
      final approved = await showDialog<bool>(
        context: context,
        barrierDismissible: false,
        builder: (dialogContext) => AlertDialog(
          title: const Text('Approve linked device?'),
          content: Text(
            'A device ending in ${requesterId.length > 12 ? requesterId.substring(requesterId.length - 12) : requesterId} is requesting a secure link. '
            'Approving transfers encrypted session ratchets, never the private identity key.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(dialogContext, false),
              child: const Text('Deny'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(dialogContext, true),
              child: const Text('Approve'),
            ),
          ],
        ),
      );
      if (approved == true && mounted) {
        approvalAttempted = true;
        final linkedId = await rust_api.approveGhostLinkRequest(
          qrData: uri,
          expectedRequestHash: request['requestHash'] as String,
        );
        await ref.read(linkedDevicesProvider.notifier).reload();
        if (mounted) {
          _pairingPollTimer?.cancel();
          _pairingExpiryTimer?.cancel();
          setState(() => _pairingStatus = 'approved');
          ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(
              content: Text(
                'Securely linked ${linkedId.length > 12 ? linkedId.substring(0, 12) : linkedId}',
              ),
            ),
          );
        }
      } else if (approved == false && mounted) {
        _pairingPollTimer?.cancel();
        _pairingExpiryTimer?.cancel();
        setState(() {
          _pairingStatus = 'failed';
          _pairingError = UxCopy.text(context, 'failedPairing');
        });
      }
    } catch (error) {
      if (mounted && approvalAttempted && _pairingStatus == 'waiting') {
        setState(() {
          _pairingStatus = 'failed';
          _pairingError = UxCopy.rustError(context, error);
        });
        _pairingPollTimer?.cancel();
        _pairingExpiryTimer?.cancel();
      }
      final now = DateTime.now();
      final shouldNotify =
          _lastPairingPollErrorAt == null ||
          now.difference(_lastPairingPollErrorAt!) >
              const Duration(seconds: 30);
      _lastPairingPollErrorAt = now;
      if (mounted && shouldNotify) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(UxCopy.rustError(context, error))),
        );
      }
    } finally {
      _pollingPairingRequest = false;
    }
  }

  Future<void> _scanAndLink() async {
    final res = await Navigator.push(
      context,
      MaterialPageRoute(builder: (_) => const QrScannerScreen()),
    );
    if (res == null) return;
    final code = res is String ? res : res.toString();
    final trimmed = code.trim();
    if (trimmed.isEmpty) return;
    final isGhost =
        trimmed.startsWith('ghost_link://') || trimmed.startsWith('ghost://');
    if (!isGhost) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Invalid QR: not a ghost_link')),
        );
      }
      return;
    }
    setState(() {
      _verifying = true;
      _pairingProgress =
          'Verifying QR and requesting encrypted session transfer…';
    });
    try {
      final verified = await ref
          .read(linkedDevicesProvider.notifier)
          .verifyPairingCode(trimmed);
      if (!verified) {
        if (mounted) {
          setState(() {
            _pairingStatus = 'failed';
            _pairingError = UxCopy.text(context, 'pairingError');
          });
        }
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(
              content: Text(UxCopy.text(context, 'pairingError')),
              backgroundColor: Colors.red,
            ),
          );
        }
        return;
      }
      if (mounted) {
        setState(() => _pairingStatus = 'waiting');
        setState(
          () => _pairingProgress =
              'Waiting for approval and encrypted session transfer…',
        );
      }
      final r = await ref
          .read(linkedDevicesProvider.notifier)
          .linkDevice('Linked via QR', trimmed);
      if (mounted) {
        setState(() {
          _pairingStatus = r.success ? 'approved' : 'failed';
          _pairingError = r.success
              ? null
              : UxCopy.rustError(context, r.error ?? '');
        });
      }
      if (mounted) {
        final error = r.error ?? '';
        final expired =
            !r.success &&
            (error.toLowerCase().contains('expired') ||
                error.toLowerCase().contains('timed out') ||
                error.toLowerCase().contains('timeout'));
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              r.success
                  ? 'Linked ${r.targetDeviceId ?? ""}!'
                  : expired
                  ? UxCopy.text(context, 'failedPairing')
                  : UxCopy.rustError(context, r.error ?? ''),
            ),
            backgroundColor: r.success ? Colors.green : Colors.red,
            duration: expired
                ? const Duration(seconds: 8)
                : const Duration(seconds: 4),
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _pairingStatus = 'failed';
          _pairingError = UxCopy.rustError(context, e);
        });
        final message = e.toString();
        final expired =
            message.toLowerCase().contains('expired') ||
            message.toLowerCase().contains('timed out') ||
            message.toLowerCase().contains('timeout');
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              expired
                  ? UxCopy.text(context, 'failedPairing')
                  : UxCopy.rustError(context, e),
            ),
            backgroundColor: Colors.red,
            duration: const Duration(seconds: 8),
          ),
        );
      }
    } finally {
      if (mounted) {
        setState(() {
          _verifying = false;
          _pairingProgress = null;
        });
      }
    }
  }

  @override
  Widget build(BuildContext c) {
    final devices = ref.watch(linkedDevicesProvider);
    final devicesLoadState = ref.watch(linkedDevicesLoadStateProvider);
    final syncAsync = ref.watch(activeSyncSessionProvider);
    final myIdAsync = ref.watch(_myPeerIdProvider);
    return Scaffold(
      appBar: AppBar(
        title: Text(UxCopy.text(context, 'devicesTitle')),
        actions: [
          IconButton(
            icon: const Icon(Icons.refresh),
            tooltip: 'Refresh devices',
            onPressed: () => ref.read(linkedDevicesProvider.notifier).reload(),
          ),
        ],
      ),
      body: RefreshIndicator(
        onRefresh: () => ref.read(linkedDevicesProvider.notifier).reload(),
        child: ListView(
          padding: const EdgeInsets.all(12),
          children: [
            if (_pairingStatus != null)
              Card(
                child: ListTile(
                  leading: Icon(
                    _pairingStatus == 'approved'
                        ? Icons.check_circle_outline
                        : _pairingStatus == 'failed'
                        ? Icons.error_outline
                        : Icons.hourglass_top,
                  ),
                  title: Text(
                    _pairingStatus == 'approved'
                        ? UxCopy.text(context, 'approvedPairing')
                        : _pairingStatus == 'failed'
                        ? UxCopy.text(context, 'failedPairing')
                        : UxCopy.text(context, 'waitingPairing'),
                  ),
                  subtitle: Text(
                    _pairingStatus == 'waiting'
                        ? _pairingCountdown()
                        : _pairingError ?? '',
                  ),
                ),
              ),
            if (devicesLoadState.hasError)
              Card(
                child: ListTile(
                  leading: const Icon(Icons.error_outline),
                  title: Text(
                    UxCopy.rustError(context, devicesLoadState.error!),
                  ),
                ),
              ),
            if (_verifying) ...[
              const LinearProgressIndicator(),
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 12),
                child: Semantics(
                  liveRegion: true,
                  label: _pairingProgress ?? 'Transferring encrypted sessions',
                  child: Text(
                    _pairingProgress ?? 'Transferring encrypted sessions…',
                    textAlign: TextAlign.center,
                  ),
                ),
              ),
            ],
            // Sync status banner
            syncAsync.when(
              data: (s) {
                if (s == null) return const SizedBox.shrink();
                final pct = s.totalMessages > 0
                    ? (s.messagesSynced / s.totalMessages).clamp(0.0, 1.0)
                    : 0.0;
                return Card(
                  color: s.phase == SyncPhase.failed
                      ? Colors.red.shade50
                      : Colors.blue.shade50,
                  child: Padding(
                    padding: const EdgeInsets.all(12),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            const Icon(Icons.sync, size: 18),
                            const SizedBox(width: 8),
                            Expanded(
                              child: Text(
                                'Sync ${s.targetDeviceId.substring(0, 8)}… • ${s.phase.name}',
                                style: const TextStyle(
                                  fontWeight: FontWeight.bold,
                                ),
                              ),
                            ),
                            if (s.phase == SyncPhase.failed)
                              const Icon(
                                Icons.error,
                                color: Colors.red,
                                size: 18,
                              ),
                          ],
                        ),
                        const SizedBox(height: 8),
                        LinearProgressIndicator(
                          value: s.phase == SyncPhase.completed
                              ? 1
                              : s.phase == SyncPhase.failed
                              ? null
                              : pct,
                        ),
                        const SizedBox(height: 4),
                        Text(
                          '${s.messagesSynced}/${s.totalMessages} messages • ${s.phase.name}',
                          style: const TextStyle(
                            fontSize: 11,
                            color: Colors.grey,
                          ),
                        ),
                        if (s.error != null)
                          Text(
                            UxCopy.rustError(context, s.error!),
                            style: const TextStyle(color: Colors.red),
                          ),
                        if (s.merkleRoot != null)
                          SelectableText(
                            'Merkle: ${s.merkleRoot!.substring(0, 16)}…',
                            style: const TextStyle(
                              fontSize: 9,
                              fontFamily: 'monospace',
                            ),
                          ),
                      ],
                    ),
                  ),
                );
              },
              loading: () => const SizedBox.shrink(),
              error: (e, _) => const SizedBox.shrink(),
            ),
            // Primary QR generation
            Card(
              elevation: 2,
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Column(
                  children: [
                    Row(
                      children: [
                        const Icon(Icons.qr_code_2, size: 20),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            'Pair new device',
                            style: const TextStyle(fontWeight: FontWeight.bold),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    const Text(
                      'Generate a signed ghost_link QR on this device and scan it on your companion. '
                      'The link expires after 10 minutes, and recent reuse is rejected during this app session. '
                      'It never contains the private identity key. '
                      'Pairing uses a temporary X25519 key; approve the request here to transfer encrypted session ratchets.',
                      style: TextStyle(fontSize: 11, color: Colors.grey),
                      textAlign: TextAlign.center,
                    ),
                    const SizedBox(height: 12),
                    myIdAsync.when(
                      data: (myId) {
                        final safe = myId.isEmpty ? 'loading' : myId;
                        return Column(
                          children: [
                            if (_pairingUri != null)
                              Container(
                                padding: const EdgeInsets.all(12),
                                decoration: BoxDecoration(
                                  color: Colors.white,
                                  borderRadius: BorderRadius.circular(12),
                                  border: Border.all(
                                    color: Colors.grey.shade300,
                                  ),
                                ),
                                child: Column(
                                  children: [
                                    QrImageView(
                                      data: _pairingUri!,
                                      size: 180,
                                      backgroundColor: Colors.white,
                                    ),
                                    const SizedBox(height: 8),
                                    SelectableText(
                                      _pairingUri!,
                                      style: const TextStyle(
                                        fontSize: 9,
                                        fontFamily: 'monospace',
                                      ),
                                    ),
                                    const SizedBox(height: 4),
                                    Text(
                                      'Scan within 10 minutes • signed and single-use',
                                      style: TextStyle(
                                        fontSize: 9,
                                        color: Colors.grey.shade600,
                                      ),
                                    ),
                                  ],
                                ),
                              )
                            else
                              Container(
                                padding: const EdgeInsets.all(12),
                                decoration: BoxDecoration(
                                  color: Colors.grey.shade100,
                                  borderRadius: BorderRadius.circular(12),
                                ),
                                child: const Column(
                                  children: [
                                    Icon(
                                      Icons.qr_code_2,
                                      size: 64,
                                      color: Colors.grey,
                                    ),
                                    SizedBox(height: 8),
                                    Text(
                                      'No pairing QR yet — tap Generate to create a signed ghost_link QR for a companion device.',
                                      style: TextStyle(
                                        fontSize: 11,
                                        color: Colors.grey,
                                      ),
                                      textAlign: TextAlign.center,
                                    ),
                                  ],
                                ),
                              ),
                            const SizedBox(height: 12),
                            Wrap(
                              alignment: WrapAlignment.center,
                              spacing: 12,
                              runSpacing: 8,
                              children: [
                                ElevatedButton.icon(
                                  icon: _generating
                                      ? const SizedBox(
                                          width: 14,
                                          height: 14,
                                          child: CircularProgressIndicator(
                                            strokeWidth: 2,
                                          ),
                                        )
                                      : const Icon(Icons.qr_code),
                                  label: Text(
                                    _generating ? 'Generating…' : 'Generate QR',
                                  ),
                                  onPressed: _generating ? null : _generateQr,
                                ),
                                const SizedBox(width: 12),
                                OutlinedButton.icon(
                                  icon: _verifying
                                      ? const SizedBox(
                                          width: 14,
                                          height: 14,
                                          child: CircularProgressIndicator(
                                            strokeWidth: 2,
                                          ),
                                        )
                                      : const Icon(Icons.qr_code_scanner),
                                  label: Text(
                                    _verifying ? 'Verifying…' : 'Scan QR',
                                  ),
                                  onPressed: _verifying ? null : _scanAndLink,
                                ),
                              ],
                            ),
                            if (safe != 'loading')
                              Padding(
                                padding: const EdgeInsets.only(top: 8),
                                child: SelectableText(
                                  'My peer ID: $safe',
                                  style: const TextStyle(
                                    fontSize: 9,
                                    fontFamily: 'monospace',
                                    color: Colors.grey,
                                  ),
                                ),
                              ),
                          ],
                        );
                      },
                      loading: () => const CircularProgressIndicator(),
                      error: (e, _) => Text(UxCopy.rustError(context, e)),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
            Wrap(
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: 8,
              runSpacing: 4,
              children: [
                const Text(
                  'Linked devices',
                  style: TextStyle(fontWeight: FontWeight.bold),
                ),
                Text(
                  '${devices.length} device(s)',
                  style: TextStyle(
                    fontSize: 12,
                    color: Theme.of(context).colorScheme.onSurfaceVariant,
                  ),
                ),
                IconButton(
                  icon: const Icon(Icons.qr_code_scanner, size: 20),
                  tooltip: 'Scan link QR',
                  onPressed: _scanAndLink,
                ),
              ],
            ),
            const Divider(),
            if (devices.isEmpty && devicesLoadState.isLoading)
              const Padding(
                padding: EdgeInsets.all(24),
                child: Center(child: CircularProgressIndicator()),
              )
            else if (devices.isEmpty && !devicesLoadState.hasError)
              Padding(
                padding: const EdgeInsets.all(24),
                child: Column(
                  children: [
                    Icon(
                      Icons.devices_other_outlined,
                      size: 56,
                      color: Theme.of(context).colorScheme.onSurfaceVariant,
                    ),
                    const SizedBox(height: 12),
                    Text(
                      'No linked devices yet',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                    const SizedBox(height: 8),
                    Text(
                      'Generate a secure pairing QR to link another device.',
                      textAlign: TextAlign.center,
                      style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                        color: Theme.of(context).colorScheme.onSurfaceVariant,
                      ),
                    ),
                  ],
                ),
              )
            else
              ...devices.map(
                (d) => Card(
                  margin: const EdgeInsets.symmetric(vertical: 4),
                  child: ListTile(
                    leading: CircleAvatar(
                      backgroundColor: d.isCurrent
                          ? Colors.green
                          : Colors.blueGrey,
                      child: Text(
                        d.deviceName.isNotEmpty
                            ? d.deviceName[0].toUpperCase()
                            : '?',
                        style: const TextStyle(color: Colors.white),
                      ),
                    ),
                    title: Wrap(
                      crossAxisAlignment: WrapCrossAlignment.center,
                      spacing: 6,
                      children: [
                        Text(
                          d.deviceName.isEmpty ? 'Unnamed' : d.deviceName,
                          style: const TextStyle(fontWeight: FontWeight.w600),
                        ),
                        if (d.isCurrent)
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6,
                              vertical: 2,
                            ),
                            decoration: BoxDecoration(
                              color: Colors.green,
                              borderRadius: BorderRadius.circular(8),
                            ),
                            child: const Text(
                              'THIS DEVICE',
                              style: TextStyle(
                                fontSize: 9,
                                color: Colors.white,
                              ),
                            ),
                          ),
                      ],
                    ),
                    subtitle: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          '${d.deviceId.length > 12 ? d.deviceId.substring(0, 12) : d.deviceId}… • ${d.status.name} • ${d.fingerprint.length > 8 ? d.fingerprint.substring(0, 8) : d.fingerprint}…',
                          style: const TextStyle(fontSize: 11),
                        ),
                        Text(
                          'Seen: ${d.lastSeenAt.toLocal().toString().split('.').first} • Chain: ${d.chainIndex} • Merkle: ${d.merkleRoot != null && d.merkleRoot!.length > 8 ? d.merkleRoot!.substring(0, 8) : "—"}…',
                          style: const TextStyle(
                            fontSize: 10,
                            color: Colors.grey,
                          ),
                        ),
                      ],
                    ),
                    trailing: Wrap(
                      spacing: 4,
                      children: [
                        IconButton(
                          icon: const Icon(Icons.sync, color: Colors.blue),
                          tooltip: 'Sync now (Merkle)',
                          onPressed: d.isCurrent
                              ? null
                              : () => ref
                                    .read(linkedDevicesProvider.notifier)
                                    .startSync(d.deviceId),
                        ),
                        IconButton(
                          icon: const Icon(Icons.link_off, color: Colors.red),
                          tooltip: 'Unlink',
                          onPressed: () async {
                            final confirm = await showDialog<bool>(
                              context: c,
                              builder: (_) => AlertDialog(
                                title: const Text('Unlink device?'),
                                content: Text(
                                  'Unlink ${d.deviceName}? This revokes its sync session and companion access.',
                                ),
                                actions: [
                                  TextButton(
                                    onPressed: () => Navigator.pop(c, false),
                                    child: Text(
                                      AppLocalizations.of(context)!.cancel,
                                    ),
                                  ),
                                  TextButton(
                                    onPressed: () => Navigator.pop(c, true),
                                    child: const Text(
                                      'Unlink',
                                      style: TextStyle(color: Colors.red),
                                    ),
                                  ),
                                ],
                              ),
                            );
                            if (confirm == true) {
                              try {
                                await ref
                                    .read(linkedDevicesProvider.notifier)
                                    .revokeDevice(d.deviceId);
                              } catch (error) {
                                if (c.mounted) {
                                  ScaffoldMessenger.of(c).showSnackBar(
                                    SnackBar(
                                      content: Text(UxCopy.rustError(c, error)),
                                    ),
                                  );
                                }
                              }
                            }
                          },
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            const SizedBox(height: 12),
            const Text(
              'Security: ghost_link QR is Ed25519-signed and X25519+HKDF-derived. Sesame per-device chains provide forward secrecy and out-of-order delivery. History sync uses Merkle tree + sequence numbers; verifySyncConsistency compares Merkle roots. Unlink revokes the companion.',
              style: TextStyle(fontSize: 10, color: Colors.grey),
              textAlign: TextAlign.center,
            ),
          ],
        ),
      ),
    );
  }
}

final _myPeerIdProvider = FutureProvider<String>(
  (ref) async => await ref.read(rustServiceProvider).getMyPeerId(),
);
