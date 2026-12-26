import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:share_plus/share_plus.dart';
import '../../services/rust_service.dart';
import '../contacts/ContactViaQrScreen.dart';

class InviteScreen extends ConsumerStatefulWidget {
  final String? peerId;
  const InviteScreen({super.key, this.peerId});

  @override
  ConsumerState<InviteScreen> createState() => _InviteScreenState();
}

class _InviteScreenState extends ConsumerState<InviteScreen>
    with SingleTickerProviderStateMixin {
  String _displayPeerId = '';
  String _transportPeerId = '';
  late AnimationController _animController;
  late Animation<double> _fadeAnim;

  @override
  void initState() {
    super.initState();
    _animController = AnimationController(
        vsync: this, duration: const Duration(milliseconds: 1500));
    _fadeAnim = CurvedAnimation(parent: _animController, curve: Curves.easeIn);
    _animController.forward();
    _loadPeerId();
  }

  Future<void> _loadPeerId() async {
    final service = ref.read(rustServiceProvider);
    final id = widget.peerId ?? await service.getMyPeerId();
    final transportId = widget.peerId == null
      ? await service.getMyTransportPeerId()
      : '';
    String? firstAddr;
    if (widget.peerId == null) {
      final addrs = await service.getListenAddresses();
      if (addrs.isNotEmpty) firstAddr = addrs.first;
    }
    if (!mounted) return;
    setState(() {
      _displayPeerId = id;
      _transportPeerId = transportId;
      _firstPublicAddr = firstAddr;
    });
  }

  String? _firstPublicAddr;

  @override
  void dispose() {
    _animController.dispose();
    super.dispose();
  }

  void _shareLink() {
    if (_displayPeerId.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Peer ID not available yet')),
      );
      return;
    }
    SharePlus.instance.share(
      ShareParams(
        text: 'Join me on Ghost Sovereign! My Peer ID: $_displayPeerId\nDownload: https://ghost.app',
        subject: 'Join Ghost Sovereign',
      ),
    );
  }

  String _inviteLink() {
    if (_displayPeerId.isEmpty) return '';
    final query = <String, String>{'peer': _displayPeerId};
    if (_transportPeerId.isNotEmpty) query['transportPeer'] = _transportPeerId;
    if (_firstPublicAddr != null && _firstPublicAddr!.isNotEmpty) {
      query['addr'] = _firstPublicAddr!;
    }
    return Uri(scheme: 'ghost', host: 'add', queryParameters: query).toString();
  }

  Future<void> _copyInviteLink() async {
    final link = _inviteLink();
    if (link.isEmpty) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Peer ID not ready yet')));
      return;
    }
    await Clipboard.setData(ClipboardData(text: link));
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Invite link copied: $link')));
  }

  Future<void> _copyPeerId() async {
    if (_displayPeerId.isEmpty) return;
    await Clipboard.setData(ClipboardData(text: _displayPeerId));
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Copied!')));
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: const Color(0xFF0A0A0A),
      appBar: AppBar(
          title: const Text('Invite'), backgroundColor: Colors.transparent),
      body: FadeTransition(
        opacity: _fadeAnim,
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(30),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Container(
                  padding: const EdgeInsets.all(24),
                  decoration: BoxDecoration(
                    color: Colors.white,
                    borderRadius: BorderRadius.circular(24),
                    boxShadow: [
                      BoxShadow(
                          color: const Color(0xFF00E5FF).withValues(alpha: 0.3),
                          blurRadius: 20)
                    ],
                  ),
                  child: QrImageView(
                    data: _transportPeerId.isEmpty
                      ? 'ghost_peer|$_displayPeerId'
                      : _firstPublicAddr != null && _firstPublicAddr!.isNotEmpty
                          ? 'ghost_peer|$_displayPeerId|$_transportPeerId|$_firstPublicAddr'
                          : 'ghost_peer|$_displayPeerId|$_transportPeerId',
                    size: 220,
                    backgroundColor: Colors.white,
                    errorCorrectionLevel: QrErrorCorrectLevel.M,
                  ),
                ),
                const SizedBox(height: 30),
                Text(
                  'Your Peer ID',
                  style: TextStyle(
                      fontSize: 18,
                      fontWeight: FontWeight.bold,
                      color: Colors.grey[400]),
                ),
                const SizedBox(height: 10),
                SelectableText(
                  _displayPeerId.isEmpty ? 'Loading...' : _displayPeerId,
                  style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 16,
                      color: Colors.white),
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: 8),
                TextButton.icon(
                  onPressed: _copyPeerId,
                  icon: const Icon(Icons.copy, color: Color(0xFF00E5FF)),
                  label: const Text('Copy',
                      style: TextStyle(color: Color(0xFF00E5FF))),
                ),
                const SizedBox(height: 12),
                SelectableText(
                  _inviteLink().isEmpty ? '' : _inviteLink(),
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 11, color: Colors.grey),
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: 12),
                OutlinedButton.icon(
                  onPressed: _copyInviteLink,
                  icon: const Icon(Icons.link, color: Color(0xFF00E5FF)),
                  label: const Text('Copy Invite Link', style: TextStyle(color: Color(0xFF00E5FF))),
                  style: OutlinedButton.styleFrom(
                    side: const BorderSide(color: Color(0xFF00E5FF)),
                    padding: const EdgeInsets.symmetric(horizontal: 32, vertical: 14),
                    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
                  ),
                ),
                const SizedBox(height: 12),
                ElevatedButton.icon(
                  onPressed: _shareLink,
                  icon: const Icon(Icons.share, size: 24),
                  label: const Text('Share Invite Link',
                      style: TextStyle(fontSize: 18)),
                  style: ElevatedButton.styleFrom(
                    backgroundColor: const Color(0xFF00E5FF),
                    foregroundColor: Colors.black,
                    padding: const EdgeInsets.symmetric(
                        horizontal: 40, vertical: 16),
                    shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(16)),
                  ),
                ),
                const SizedBox(height: 12),
                OutlinedButton.icon(
                  onPressed: () => Navigator.push(
                      context,
                      MaterialPageRoute(
                          builder: (_) => const ContactViaQrScreen())),
                  icon: const Icon(Icons.qr_code_scanner,
                      color: Color(0xFF00E5FF)),
                  label: const Text('Scan contact QR',
                      style: TextStyle(color: Color(0xFF00E5FF))),
                  style: OutlinedButton.styleFrom(
                    side: const BorderSide(color: Color(0xFF00E5FF)),
                    padding: const EdgeInsets.symmetric(
                        horizontal: 32, vertical: 14),
                    shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(12)),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
