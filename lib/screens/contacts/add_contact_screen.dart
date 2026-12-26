import 'dart:convert';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import 'package:qr_flutter/qr_flutter.dart';
import '../../l10n/ux_copy.dart';
import '../../providers/contacts_provider.dart';
import '../../services/rust_service.dart';
import '../../src/rust/api.dart' as rust_api;

class AddContactScreen extends ConsumerStatefulWidget {
  const AddContactScreen({super.key});

  @override
  ConsumerState<AddContactScreen> createState() => _AddContactScreenState();
}

class _AddContactScreenState extends ConsumerState<AddContactScreen> {
  final _username = TextEditingController();
  final _link = TextEditingController();
  int _tabIndex = 0;
  bool _loading = false;
  bool _scannerActive = false;
  String? _myQrData;
  String? _error;
  String? _previewPeerId;
  String? _previewName;

  @override
  void initState() {
    super.initState();
    _loadMyQr();
  }

  Future<void> _loadMyQr() async {
    try {
      final value = await ref.read(rustServiceProvider).getMyQrData();
      if (mounted) setState(() => _myQrData = value);
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    }
  }

  Future<void> _findUsername() async {
    final value = _username.text.trim().replaceFirst(RegExp(r'^@'), '');
    if (value.isEmpty) {
      setState(() {
        _previewPeerId = null;
        _previewName = null;
        _error = null;
      });
      return;
    }
    setState(() {
      _loading = true;
      _error = null;
      _previewPeerId = null;
      _previewName = null;
    });
    try {
      final result = await rust_api.resolveUsername(username: value);
      if (!mounted) return;
      if (result == null) {
        setState(() => _error = UxCopy.text(context, 'userNotFound'));
      } else {
        setState(() {
          _previewPeerId = result.$1;
          _previewName = result.$2;
        });
      }
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _parseLink() async {
    final value = _link.text.trim();
    if (value.isEmpty) {
      setState(() {
        _previewPeerId = null;
        _previewName = null;
        _error = null;
      });
      return;
    }
    setState(() {
      _loading = true;
      _error = null;
      _previewPeerId = null;
      _previewName = null;
    });
    try {
      String? peerId;
      String? name;
      if (value.startsWith('ghost_link://')) {
        final info = rust_api.parseGhostLink(uri: value);
        if (info.valid) {
          peerId = info.pubKey;
          name = info.deviceName;
        }
      } else if (value.startsWith('ghost://')) {
        final uri = Uri.parse(value);
        if (uri.host == 'add' || uri.path == '/add') {
          peerId = uri.queryParameters['peer'];
        }
      }
      final resolvedPeerId = peerId;
      if (resolvedPeerId == null || !_isValidPeerId(resolvedPeerId)) {
        throw const FormatException('Invalid Ghost invitation link');
      }
      if (!mounted) return;
      setState(() {
        _previewPeerId = resolvedPeerId;
        _previewName = name ?? _shortId(resolvedPeerId);
      });
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  String? _peerIdFromQr(String value) {
    final raw = value.trim();
    if (raw.startsWith('ghost_link://')) {
      final info = rust_api.parseGhostLink(uri: raw);
      return info.valid && _isValidPeerId(info.pubKey) ? info.pubKey : null;
    }
    if (raw.startsWith('ghost://')) {
      final uri = Uri.tryParse(raw);
      final peer = uri?.queryParameters['peer'];
      return peer != null && _isValidPeerId(peer) ? peer : null;
    }
    if (raw.startsWith('ghost_peer|')) {
      final values = raw.split('|');
      final peer = values.length > 1 ? values[1] : null;
      return peer != null && _isValidPeerId(peer) ? peer : null;
    }
    try {
      final decoded = jsonDecode(raw);
      if (decoded is Map<String, dynamic>) {
        final peer =
            (decoded['peerId'] ?? decoded['peer'] ?? decoded['peer_id'])
                ?.toString();
        return peer != null && _isValidPeerId(peer) ? peer : null;
      }
    } catch (_) {
      // A plain base64url peer ID is also a supported QR payload.
    }
    return _isValidPeerId(raw) ? raw : null;
  }

  bool _isValidPeerId(String peerId) {
    try {
      return base64Url.decode(base64Url.normalize(peerId)).length == 32;
    } catch (_) {
      try {
        return base64.decode(base64.normalize(peerId)).length == 32;
      } catch (_) {
        return false;
      }
    }
  }

  Future<void> _addPreview() async {
    final peerId = _previewPeerId;
    if (peerId == null) return;
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      await ref
          .read(contactsProvider.notifier)
          .addContact(peerId, _previewName ?? _shortId(peerId));
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(UxCopy.text(context, 'contactAdded'))),
      );
      Navigator.of(context).pop();
    } catch (error) {
      if (mounted) setState(() => _error = UxCopy.rustError(context, error));
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  String _shortId(String value) =>
      value.length > 12 ? '${value.substring(0, 8)}…' : value;

  @override
  Widget build(BuildContext context) {
    String copy(String key) => UxCopy.text(context, key);
    return DefaultTabController(
      length: 3,
      child: Scaffold(
        appBar: AppBar(title: Text(copy('addContact'))),
        body: SafeArea(
          child: Column(
            children: [
              TabBar(
                isScrollable: true,
                onTap: (index) => setState(() {
                  _tabIndex = index;
                  _error = null;
                  _scannerActive = false;
                }),
                tabs: [
                  Tab(text: copy('qr')),
                  Tab(text: copy('username')),
                  Tab(text: copy('pasteLink')),
                ],
              ),
              Expanded(
                child: SingleChildScrollView(
                  padding: const EdgeInsets.all(20),
                  child: FocusTraversalGroup(
                    child: switch (_tabIndex) {
                      0 => _qrTab(copy),
                      1 => _usernameTab(copy),
                      _ => _pasteTab(copy),
                    },
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _qrTab(String Function(String) copy) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Text(copy('scanInstructions')),
      const SizedBox(height: 12),
      if (_scannerActive)
        SizedBox(
          height: 300,
          child: ClipRRect(
            borderRadius: BorderRadius.circular(16),
            child: MobileScanner(
              onDetect: (capture) {
                final raw = capture.barcodes.firstOrNull?.rawValue;
                if (raw == null) return;
                try {
                  final peerId = _peerIdFromQr(raw);
                  if (peerId == null) {
                    setState(
                      () => _error = UxCopy.text(context, 'invalidContactQr'),
                    );
                    return;
                  }
                  setState(() {
                    _previewPeerId = peerId;
                    _previewName = _shortId(peerId);
                    _scannerActive = false;
                    _error = null;
                  });
                } catch (error) {
                  setState(() => _error = UxCopy.rustError(context, error));
                }
              },
              errorBuilder: (context, error) =>
                  Center(child: Text(copy('cameraUnavailable'))),
            ),
          ),
        )
      else
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(copy('emptyScan')),
            const SizedBox(height: 8),
            OutlinedButton.icon(
              onPressed: () => setState(() => _scannerActive = true),
              icon: const Icon(Icons.qr_code_scanner),
              label: Text(copy('scanInstructions')),
            ),
          ],
        ),
      if (_myQrData?.isNotEmpty == true) ...[
        const SizedBox(height: 24),
        Center(child: Text(copy('myQr'))),
        Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 180),
            child: AspectRatio(
              aspectRatio: 1,
              child: QrImageView(
                data: _myQrData!,
                backgroundColor: Colors.white,
              ),
            ),
          ),
        ),
      ] else if (_myQrData == null && _error == null) ...[
        const SizedBox(height: 12),
        const Center(child: CircularProgressIndicator()),
      ] else if (_myQrData?.isEmpty == true) ...[
        Text(copy('qrUnavailable')),
      ],
      if (_previewPeerId != null) _previewCard(copy),
      if (_error != null) _errorMessage(_error!),
    ],
  );

  Widget _usernameTab(String Function(String) copy) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      TextField(
        controller: _username,
        textInputAction: TextInputAction.search,
        onSubmitted: (_) => _findUsername(),
        decoration: InputDecoration(
          labelText: copy('usernameHint'),
          prefixText: '@',
          prefixIcon: const Icon(Icons.alternate_email),
        ),
      ),
      const SizedBox(height: 12),
      FilledButton(
        onPressed: _loading ? null : _findUsername,
        child: Text(copy('findUsername')),
      ),
      if (_loading) const LinearProgressIndicator(),
      if (!_loading && _previewPeerId == null && _error == null)
        Padding(
          padding: const EdgeInsets.only(top: 20),
          child: Text(copy('emptyUsername')),
        ),
      if (_previewPeerId != null) _previewCard(copy),
      if (_error != null) _errorMessage(_error!),
    ],
  );

  Widget _pasteTab(String Function(String) copy) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      TextField(
        controller: _link,
        minLines: 1,
        maxLines: 4,
        decoration: InputDecoration(
          labelText: copy('linkHint'),
          prefixIcon: const Icon(Icons.link),
        ),
      ),
      const SizedBox(height: 12),
      FilledButton(
        onPressed: _loading ? null : _parseLink,
        child: Text(copy('addFromLink')),
      ),
      if (_loading) const LinearProgressIndicator(),
      if (!_loading && _previewPeerId == null && _error == null)
        Padding(
          padding: const EdgeInsets.only(top: 20),
          child: Text(copy('emptyLink')),
        ),
      if (_previewPeerId != null) _previewCard(copy),
      if (_error != null) _errorMessage(_error!),
    ],
  );

  Widget _previewCard(String Function(String) copy) => Card(
    margin: const EdgeInsets.only(top: 20),
    child: Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            copy('contactPreview'),
            style: Theme.of(context).textTheme.titleMedium,
          ),
          const SizedBox(height: 8),
          Text(_previewName ?? ''),
          SelectableText(_previewPeerId ?? ''),
          const SizedBox(height: 12),
          FilledButton.icon(
            onPressed: _loading ? null : _addPreview,
            icon: const Icon(Icons.person_add_alt_1),
            label: _loading
                ? const CircularProgressIndicator()
                : Text(copy('sendRequest')),
          ),
        ],
      ),
    ),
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
    _username.dispose();
    _link.dispose();
    super.dispose();
  }
}
