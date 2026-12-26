// ignore_for_file: file_names
// lib/screens/contacts/ContactViaQrScreen.dart
// PURE P2P DISCOVERY VIA QR CODE — ZERO CENTRAL SERVERS
// Two modes: Show My QR (encode local peer ID + multiaddr) and Scan Contact QR.

import 'dart:convert';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:share_plus/share_plus.dart';
import '../../services/rust_service.dart';
import '../../providers/contacts_provider.dart';

class ContactViaQrScreen extends ConsumerStatefulWidget {
  const ContactViaQrScreen({super.key});

  @override
  ConsumerState<ContactViaQrScreen> createState() => _ContactViaQrScreenState();
}

class _ContactViaQrScreenState extends ConsumerState<ContactViaQrScreen> {
  bool _showQr = false;
  String _qrData = '';
  String _myPeerId = '';
  String _transportPeerId = '';
  bool _isLoading = true;

  @override
  void initState() {
    super.initState();
    _loadQrData();
  }

  Future<void> _loadQrData() async {
    setState(() => _isLoading = true);
    try {
      final rust = ref.read(rustServiceProvider);
      final peerId = await rust.getMyPeerId();
      final qr = await rust.getMyQrData();
      if (mounted) {
        setState(() {
          _myPeerId = peerId;
          final parts = qr.split('|');
          _transportPeerId = parts.length >= 3 ? parts[2] : '';
          _qrData = qr;
          _isLoading = false;
        });
      }
    } catch (e) {
      if (mounted) setState(() => _isLoading = false);
    }
  }

  String _buildInviteLink() {
    if (_myPeerId.isEmpty) return '';
    final query = <String, String>{'peer': _myPeerId};
    if (_transportPeerId.isNotEmpty) query['transportPeer'] = _transportPeerId;
    return Uri(scheme: 'ghost', host: 'add', queryParameters: query).toString();
  }

  Future<void> _copyInviteLink() async {
    final link = _buildInviteLink();
    if (link.isEmpty) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Peer ID not ready yet')));
      return;
    }
    await Clipboard.setData(ClipboardData(text: link));
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Invite link copied')));
  }

  Future<void> _shareInviteLink() async {
    final link = _buildInviteLink();
    if (link.isEmpty) return;
    await SharePlus.instance.share(ShareParams(text: link, subject: 'Ghost Sovereign Invite'));
  }

  Future<void> _scanQr() async {
    final result = await Navigator.push<String>(
      context,
      MaterialPageRoute(builder: (_) => const _QrScannerPage()),
    );
    if (result == null || result.isEmpty) return;
    if (!mounted) return;
    try {
      await ref.read(rustServiceProvider).addContactFromQr(result);
      // Also update local provider state for immediate UI feedback
      final parsed = _parseQrForDisplay(result);
      if (parsed != null && parsed.isNotEmpty) {
        // addContact already called via rust service, but also ensure provider has it
        final name = parsed.length > 20 ? '${parsed.substring(0, 8)}...' : parsed;
        try {
          await ref.read(contactsProvider.notifier).addContact(parsed, name);
        } catch (_) {
          final _ = null;
        }
      }
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Contact added from QR')));
    } catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Invalid QR: $e')));
    }
  }

  String? _parseQrForDisplay(String data) {
    final s = data.trim();
    if (s.startsWith('ghost://')) {
      final uri = Uri.tryParse(s);
      return uri?.queryParameters['peer'];
    }
    if (s.startsWith('ghost_peer|')) {
      final parts = s.split('|');
      if (parts.length >= 2) return parts[1].trim();
    }
    // Try JSON
    try {
      final j = jsonDecode(s);
      if (j is Map && j['peerId'] is String) return j['peerId'] as String;
      if (j is Map && j['peer'] is String) return j['peer'] as String;
    } catch (_) {
      final _ = null;
    }
    // Fallback: raw peerId
    if (s.length >= 10 && s.length <= 128) return s;
    return null;
  }

  bool _hasPublicAddress(String qrData) {
    final parts = qrData.split('|');
    return parts.length >= 4 && parts[3].isNotEmpty;
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Contact via QR')),
      body: _isLoading
          ? const Center(child: CircularProgressIndicator())
          : Padding(
              padding: const EdgeInsets.all(24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  // Show My QR section
                  ElevatedButton.icon(
                    onPressed: () => setState(() => _showQr = !_showQr),
                    icon: Icon(_showQr ? Icons.visibility_off : Icons.qr_code),
                    label: Text(_showQr ? 'Hide My QR' : 'Show My QR'),
                    style: ElevatedButton.styleFrom(padding: const EdgeInsets.symmetric(vertical: 16)),
                  ),
                  if (_showQr) ...[
                    const SizedBox(height: 16),
                    Container(
                      padding: const EdgeInsets.all(16),
                      decoration: BoxDecoration(
                        color: Colors.white,
                        borderRadius: BorderRadius.circular(16),
                        boxShadow: [BoxShadow(color: Colors.black.withValues(alpha: 0.1), blurRadius: 10)],
                      ),
                      child: _qrData.isEmpty
                          ? const Text('Peer ID not available — create/restore profile first', textAlign: TextAlign.center)
                          : Column(
                              children: [
                                QrImageView(data: _qrData, size: 220, backgroundColor: Colors.white),
                                const SizedBox(height: 12),
                                SelectableText(_qrData, style: const TextStyle(fontSize: 10, color: Colors.black87), textAlign: TextAlign.center),
                                const SizedBox(height: 8),
                                SelectableText(_buildInviteLink(), style: const TextStyle(fontSize: 9, color: Colors.black54, fontFamily: 'monospace'), textAlign: TextAlign.center),
                                if (!_hasPublicAddress(_qrData)) ...[
                                  const SizedBox(height: 12),
                                  Container(
                                    padding: const EdgeInsets.all(12),
                                    decoration: BoxDecoration(
                                      color: Colors.orange.shade50,
                                      borderRadius: BorderRadius.circular(8),
                                      border: Border.all(color: Colors.orange.shade200),
                                    ),
                                    child: Row(
                                      children: [
                                        Icon(Icons.warning_amber_rounded, color: Colors.orange.shade700, size: 20),
                                        const SizedBox(width: 8),
                                        Expanded(
                                          child: Text(
                                            'بدون عنوان عام، الاتصال يتطلب LAN أو mDNS',
                                            style: TextStyle(
                                              fontSize: 11,
                                              color: Colors.orange.shade800,
                                            ),
                                            textAlign: TextAlign.center,
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ],
                              ],
                            ),
                    ),
                    const SizedBox(height: 12),
                    Row(
                      children: [
                        Expanded(
                          child: OutlinedButton.icon(
                            onPressed: _copyInviteLink,
                            icon: const Icon(Icons.copy, size: 18),
                            label: const Text('Copy Invite Link'),
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: OutlinedButton.icon(
                            onPressed: _shareInviteLink,
                            icon: const Icon(Icons.share, size: 18),
                            label: const Text('Share Link'),
                          ),
                        ),
                      ],
                    ),
                  ],
                  const SizedBox(height: 24),
                  const Divider(),
                  const SizedBox(height: 24),
                  // Scan Contact QR section
                  ElevatedButton.icon(
                    onPressed: _scanQr,
                    icon: const Icon(Icons.qr_code_scanner),
                    label: const Text('Scan Contact QR'),
                    style: ElevatedButton.styleFrom(padding: const EdgeInsets.symmetric(vertical: 16), backgroundColor: const Color(0xFF00E5FF), foregroundColor: Colors.black),
                  ),
                  const SizedBox(height: 12),
                  const Text(
                    'Discovery is manual via QR/link only.\nNo central server is used for messaging.',
                    style: TextStyle(fontSize: 12, color: Colors.grey),
                    textAlign: TextAlign.center,
                  ),
                  const SizedBox(height: 8),
                  const Text(
                    'Calls use a configured TURN relay only when provided.\nFCM is used only as wake-up signal.',
                    style: TextStyle(fontSize: 11, color: Colors.grey),
                    textAlign: TextAlign.center,
                  ),
                ],
              ),
            ),
    );
  }
}

class _QrScannerPage extends StatefulWidget {
  const _QrScannerPage();

  @override
  State<_QrScannerPage> createState() => _QrScannerPageState();
}

class _QrScannerPageState extends State<_QrScannerPage> {
  final MobileScannerController _controller = MobileScannerController();
  bool _handled = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Scan Contact QR')),
      body: MobileScanner(
        controller: _controller,
        onDetect: (capture) {
          if (_handled) return;
          final raw = capture.barcodes.firstOrNull?.rawValue;
          if (raw != null && raw.isNotEmpty) {
            _handled = true;
            _controller.stop();
            Navigator.pop(context, raw);
          }
        },
      ),
    );
  }
}
