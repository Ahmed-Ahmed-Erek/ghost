import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:convert';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:crypto/crypto.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import 'package:share_plus/share_plus.dart';

class SafetyNumberScreen extends ConsumerStatefulWidget {
  final String peerId;
  final String peerName;
  const SafetyNumberScreen({
    super.key,
    required this.peerId,
    required this.peerName,
  });

  @override
  ConsumerState<SafetyNumberScreen> createState() => _SafetyNumberScreenState();
}

class _SafetyNumberScreenState extends ConsumerState<SafetyNumberScreen> {
  String _mySafetyNumber = '';
  String _peerSafetyNumber = '';
  String _qrData = '';
  bool _verified = false;
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _loadSafetyNumbers();
  }

  Future<void> _loadSafetyNumbers() async {
    setState(() => _loading = true);
    try {
      final rust = ref.read(rustServiceProvider);

      // Get local profile
      final myProfile = await rust.getProfile();
      if (myProfile == null) {
        throw StateError('Local profile is unavailable');
      }

      // Get peer's public key from contacts
      final contacts = await rust.getContacts();
      final contact = contacts.firstWhere(
        (c) => c.$1 == widget.peerId,
        orElse: () => ('', '', ''),
      );

      if (contact.$3.isEmpty) {
        throw Exception('Peer not found in contacts');
      }

      // Compute safety numbers
      final mySafetyNumber = _computeSafetyNumber(
        myProfile['ed25519Public'] as String,
        contact.$3,
      );

      // Both parties should compute the same safety number (keys are sorted internally)
      final peerSafetyNumber = _computeSafetyNumber(
        myProfile['ed25519Public'] as String,
        contact.$3,
      );

      // Generate QR code data for scanning
      final qrData = jsonEncode({
        'type': 'safety_number_verification',
        'myPeerId': myProfile['userId'],
        'myKey': myProfile['ed25519Public'],
        'peerId': widget.peerId,
        'peerKey': contact.$3,
        'safetyNumber': mySafetyNumber,
      });

      setState(() {
        _mySafetyNumber = mySafetyNumber;
        _peerSafetyNumber = peerSafetyNumber;
        _qrData = qrData;
        _loading = false;
      });
      await _checkVerified();
    } catch (e) {
      setState(() => _loading = false);
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('Failed to load safety number: $e')),
        );
      }
    }
  }

  String _computeSafetyNumber(String key1, String key2) {
    // - decode base64url/standard to raw 32B Ed25519 keys
    // - sort raw bytes lexicographically, SHA256(sorted[0]||sorted[1])
    // - hex uppercase, truncate 30 chars, grouped 5 (6 groups).
    List<int> decode(String k) {
      final t = k.trim();
      if (t.isEmpty) {
        throw const FormatException('Public key cannot be empty');
      }
      // Peer IDs use URL-safe base64 without padding.
      var encoded = t.replaceAll('-', '+').replaceAll('_', '/');
      while (encoded.length % 4 != 0) {
        encoded += '=';
      }
      final bytes = base64.decode(encoded);
      if (bytes.length != 32) {
        throw const FormatException('Ed25519 public keys must be 32 bytes');
      }
      return bytes;
    }

    int cmpBytes(List<int> a, List<int> b) {
      final n = a.length < b.length ? a.length : b.length;
      for (int i = 0; i < n; i++) {
        if (a[i] != b[i]) return a[i] - b[i];
      }
      return a.length - b.length;
    }

    final b1 = decode(key1);
    final b2 = decode(key2);
    final sorted = [b1, b2]..sort(cmpBytes);
    final digest = sha256.convert([...sorted[0], ...sorted[1]]);
    var hexRep = digest.toString().toUpperCase();
    if (hexRep.length > 30) hexRep = hexRep.substring(0, 30);
    final groups = <String>[];
    for (int i = 0; i < hexRep.length; i += 5) {
      final end = (i + 5 < hexRep.length) ? i + 5 : hexRep.length;
      groups.add(hexRep.substring(i, end));
    }
    return groups.join(' ');
  }

  Future<void> _markVerified() async {
    try {
      await ref.read(rustServiceProvider).setVerified(widget.peerId, true);
      if (!mounted) return;
      setState(() => _verified = true);
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('Contact verified! Safety number persisted.'),
          backgroundColor: Colors.green,
        ),
      );
    } catch (error) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Failed to save verification: $error')),
      );
    }
  }

  Future<void> _checkVerified() async {
    try {
      final v = await ref.read(rustServiceProvider).isVerified(widget.peerId);
      if (mounted && v) setState(() => _verified = true);
    } catch (error) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('Failed to load verification status: $error')),
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    return Scaffold(
      appBar: AppBar(
        title: const Text('Safety Number'),
        actions: [
          IconButton(
            icon: const Icon(Icons.refresh),
            onPressed: _loadSafetyNumbers,
            tooltip: 'Refresh',
          ),
        ],
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : SingleChildScrollView(
              padding: const EdgeInsets.all(24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.center,
                children: [
                  // Header
                  CircleAvatar(
                    radius: 40,
                    backgroundColor: theme.colorScheme.primaryContainer,
                    child: Text(
                      widget.peerName[0].toUpperCase(),
                      style: theme.textTheme.headlineMedium?.copyWith(
                        color: theme.colorScheme.onPrimaryContainer,
                      ),
                    ),
                  ),
                  const SizedBox(height: 16),
                  Text(widget.peerName, style: theme.textTheme.headlineSmall),
                  const SizedBox(height: 8),
                  Text(
                    'Verify this contact\'s identity',
                    style: theme.textTheme.bodyMedium?.copyWith(
                      color: theme.colorScheme.onSurfaceVariant,
                    ),
                  ),
                  const SizedBox(height: 32),

                  // Verification status
                  Container(
                    padding: const EdgeInsets.all(16),
                    decoration: BoxDecoration(
                      color: _verified
                          ? Colors.green.withValues(alpha: 0.1)
                          : theme.colorScheme.surfaceContainerHighest,
                      borderRadius: BorderRadius.circular(16),
                      border: Border.all(
                        color: _verified
                            ? Colors.green
                            : theme.colorScheme.outlineVariant,
                      ),
                    ),
                    child: Row(
                      children: [
                        Icon(
                          _verified
                              ? Icons.verified
                              : Icons.warning_amber_rounded,
                          color: _verified
                              ? Colors.green
                              : theme.colorScheme.error,
                          size: 32,
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Text(
                            _verified
                                ? 'Verified - Safety numbers match'
                                : 'Not verified - Compare numbers with contact',
                            style: theme.textTheme.bodyLarge?.copyWith(
                              color: _verified
                                  ? Colors.green
                                  : theme.colorScheme.onSurfaceVariant,
                            ),
                          ),
                        ),
                        if (!_verified)
                          FilledButton(
                            onPressed: _markVerified,
                            child: const Text('Mark Verified'),
                          ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 32),

                  // Safety numbers comparison
                  Text(
                    'Your Safety Number',
                    style: theme.textTheme.titleMedium?.copyWith(
                      color: theme.colorScheme.primary,
                    ),
                  ),
                  const SizedBox(height: 8),
                  Container(
                    padding: const EdgeInsets.all(16),
                    decoration: BoxDecoration(
                      color: theme.colorScheme.surfaceContainerHighest,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: SelectableText(
                      _mySafetyNumber,
                      style: theme.textTheme.bodyLarge?.copyWith(
                        fontFamily: 'monospace',
                        letterSpacing: 2,
                      ),
                      textAlign: TextAlign.center,
                    ),
                  ),
                  const SizedBox(height: 24),

                  Text(
                    '${widget.peerName}\'s Safety Number',
                    style: theme.textTheme.titleMedium?.copyWith(
                      color: theme.colorScheme.secondary,
                    ),
                  ),
                  const SizedBox(height: 8),
                  Container(
                    padding: const EdgeInsets.all(16),
                    decoration: BoxDecoration(
                      color: theme.colorScheme.surfaceContainerHighest,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: SelectableText(
                      _peerSafetyNumber,
                      style: theme.textTheme.bodyLarge?.copyWith(
                        fontFamily: 'monospace',
                        letterSpacing: 2,
                      ),
                      textAlign: TextAlign.center,
                    ),
                  ),
                  const SizedBox(height: 24),

                  // Comparison note
                  Container(
                    padding: const EdgeInsets.all(16),
                    decoration: BoxDecoration(
                      color: theme.colorScheme.primaryContainer.withValues(
                        alpha: 0.3,
                      ),
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Column(
                      children: [
                        Icon(
                          Icons.info_outline,
                          color: theme.colorScheme.primary,
                        ),
                        const SizedBox(height: 8),
                        Text(
                          'Compare the numbers above with your contact\'s screen. '
                          'Both numbers must match exactly for the verification to be valid. '
                          'You can also scan each other\'s QR codes.',
                          style: theme.textTheme.bodyMedium,
                          textAlign: TextAlign.center,
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 32),

                  // QR Code for scanning
                  Text('Scan QR Code', style: theme.textTheme.titleMedium),
                  const SizedBox(height: 16),
                  Container(
                    padding: const EdgeInsets.all(16),
                    decoration: BoxDecoration(
                      color: Colors.white,
                      borderRadius: BorderRadius.circular(16),
                      border: Border.all(
                        color: theme.colorScheme.outlineVariant,
                      ),
                    ),
                    child: QrImageView(
                      data: _qrData,
                      size: 200,
                      backgroundColor: Colors.white,
                    ),
                  ),
                  const SizedBox(height: 16),
                  Text(
                    'Ask your contact to scan this code',
                    style: theme.textTheme.bodySmall?.copyWith(
                      color: theme.colorScheme.onSurfaceVariant,
                    ),
                  ),
                  const SizedBox(height: 24),

                  // Scan button
                  OutlinedButton.icon(
                    icon: const Icon(Icons.qr_code_scanner),
                    label: const Text('Scan Contact\'s QR Code'),
                    onPressed: () {
                      Navigator.push(
                        context,
                        MaterialPageRoute(
                          builder: (_) => SafetyNumberScannerScreen(
                            expectedPeerId: widget.peerId,
                            expectedPeerKey: _peerSafetyNumber,
                          ),
                        ),
                      );
                    },
                  ),
                  const SizedBox(height: 24),

                  // Share button
                  FilledButton.icon(
                    icon: const Icon(Icons.share),
                    label: const Text('Share Safety Number'),
                    onPressed: () async {
                      final text =
                          'Ghost safety number for ${widget.peerName} (${widget.peerId}): $_peerSafetyNumber';
                      try {
                        await SharePlus.instance.share(
                          ShareParams(
                            text: text,
                            subject: 'Ghost safety number',
                          ),
                        );
                      } catch (_) {
                        await Clipboard.setData(ClipboardData(text: text));
                        if (context.mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            const SnackBar(
                              content: Text(
                                'Safety number copied (share unavailable)',
                              ),
                            ),
                          );
                        }
                      }
                    },
                  ),
                  const SizedBox(height: 12),
                  // P0: on-demand forward-secrecy rotation (HKDF ghost:rekey:v1).
                  // Exposes the previously Dart-unreachable rotate_session_for_peer.
                  OutlinedButton.icon(
                    icon: const Icon(Icons.refresh),
                    label: const Text('Rotate session keys'),
                    onPressed: () async {
                      final ok = await showDialog<bool>(
                        context: context,
                        builder: (ctx) => AlertDialog(
                          title: const Text('Rotate session keys?'),
                          content: const Text(
                            'Derives a fresh session root (HKDF ghost:rekey:v1) for this contact. '
                            'Use after device loss or suspected compromise. Old ciphertext cannot be read with the new root.',
                          ),
                          actions: [
                            TextButton(
                              onPressed: () => Navigator.pop(ctx, false),
                              child: Text(AppLocalizations.of(context)!.cancel),
                            ),
                            FilledButton(
                              onPressed: () => Navigator.pop(ctx, true),
                              child: const Text('Rotate'),
                            ),
                          ],
                        ),
                      );
                      if (ok != true || !context.mounted) return;
                      try {
                        final sid = await ref
                            .read(rustServiceProvider)
                            .rotateSession(widget.peerId);
                        if (context.mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text('Session rotated • $sid')),
                          );
                        }
                      } catch (e) {
                        if (context.mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text('Rotate failed: $e')),
                          );
                        }
                      }
                    },
                  ),
                ],
              ),
            ),
    );
  }
}

class SafetyNumberScannerScreen extends ConsumerStatefulWidget {
  final String expectedPeerId;
  final String expectedPeerKey;
  const SafetyNumberScannerScreen({
    super.key,
    required this.expectedPeerId,
    required this.expectedPeerKey,
  });

  @override
  ConsumerState<SafetyNumberScannerScreen> createState() =>
      _SafetyNumberScannerScreenState();
}

class _SafetyNumberScannerScreenState
    extends ConsumerState<SafetyNumberScannerScreen> {
  String? _result;
  String? _error;
  final MobileScannerController _controller = MobileScannerController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _onDetect(BarcodeCapture capture) async {
    if (_result != null) return;
    final raw = capture.barcodes.isEmpty
        ? null
        : capture.barcodes.first.rawValue;
    if (raw == null || raw.isEmpty) return;
    try {
      // Expected QR: {"type":"safety_number_verification","safetyNumber":"..."} or plain safety number.
      String scannedNumber = raw.trim();
      try {
        final decoded = jsonDecode(raw);
        if (decoded is Map<String, dynamic>) {
          scannedNumber =
              (decoded['safetyNumber'] ?? decoded['safety_number'] ?? raw)
                  .toString()
                  .trim();
        }
      } catch (_) {
        final _ = null;
      }
      // Normalize spaces for comparison.
      String norm(String s) =>
          s.replaceAll(RegExp(r'\s+'), ' ').trim().toUpperCase();
      final match =
          norm(scannedNumber) == norm(widget.expectedPeerKey) ||
          // Also accept full QR payload containing the number.
          norm(raw).contains(norm(widget.expectedPeerKey));
      if (match) {
        await ref
            .read(rustServiceProvider)
            .setVerified(widget.expectedPeerId, true);
      }
      if (!mounted) return;
      setState(() {
        _result = match ? 'Verified' : 'Mismatch';
        _error = match ? null : 'Scanned: $scannedNumber';
      });
    } catch (e) {
      if (mounted) {
        setState(() => _error = 'Verification could not be saved: $e');
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Scan Safety Number QR')),
      body: _result != null
          ? _buildResult()
          : Column(
              children: [
                Expanded(
                  child: MobileScanner(
                    controller: _controller,
                    onDetect: _onDetect,
                  ),
                ),
                if (_error != null)
                  Padding(
                    padding: const EdgeInsets.all(12),
                    child: Text(
                      _error!,
                      style: const TextStyle(
                        color: Colors.redAccent,
                        fontSize: 12,
                      ),
                    ),
                  ),
                const Padding(
                  padding: EdgeInsets.all(16),
                  child: Text(
                    'Point camera at contact\'s QR code',
                    textAlign: TextAlign.center,
                  ),
                ),
              ],
            ),
    );
  }

  Widget _buildResult() {
    final isMatch = _result == 'Verified';
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Icon(
              isMatch ? Icons.check_circle : Icons.cancel,
              size: 80,
              color: isMatch ? Colors.green : Colors.red,
            ),
            const SizedBox(height: 24),
            Text(
              isMatch
                  ? 'Safety Numbers Match!'
                  : 'Safety Numbers Do Not Match!',
              style: Theme.of(context).textTheme.headlineSmall,
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 16),
            Text(
              isMatch
                  ? 'This contact\'s identity has been verified.'
                  : 'Do not communicate sensitive information with this contact.',
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 32),
            FilledButton(
              onPressed: () => Navigator.pop(context),
              child: const Text('Done'),
            ),
          ],
        ),
      ),
    );
  }
}
