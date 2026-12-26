import 'dart:async';
import 'dart:io';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_map/flutter_map.dart';
import 'package:record/record.dart';
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import '../../l10n/ux_copy.dart';
import '../../providers/chat_provider.dart';
import '../../providers/contacts_provider.dart';
import '../../providers/enhanced_messaging_provider.dart';
import '../../services/rust_service.dart';
import '../../widgets/message_bubble.dart';
import '../../widgets/sticker_picker.dart';
import '../../widgets/location_picker.dart';
import '../../src/location/live_location_manager.dart';
import 'package:file_picker/file_picker.dart';
import 'package:image_picker/image_picker.dart';
import 'package:latlong2/latlong.dart' as ll;
import 'package:ghost_sovereign/models/message.dart';
import '../calls/call_screen.dart';
import '../bots/bots_screen.dart';
import '../payments/payments_screen.dart';
import '../media/preview_screen.dart';

class ChatScreen extends ConsumerStatefulWidget {
  final String peerId;
  final String peerName;
  const ChatScreen({super.key, required this.peerId, this.peerName = ''});

  @override
  ConsumerState<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends ConsumerState<ChatScreen> {
  final _controller = TextEditingController();
  final _audioRecorder = AudioRecorder();
  final _searchController = TextEditingController();
  bool _isRecording = false;
  bool _isSearching = false;
  String? _replyId;
  String? _replyPreview;
  int? _disappearingSeconds;
  Timer? _typingDebounce;
  StreamSubscription<TypingEvent>? _typingSub;
  // Safety net: drop a peer's typing flag if its stop-edge is lost.
  final Map<String, Timer> _typingExpiry = {};
  final Set<String> _typingUsers = {};
  final ImagePicker _imagePicker = ImagePicker();
  // reactions cache: messageId -> emoji -> list of userIds (simplified display)
  final Map<String, Map<String, List<String>>> _reactions = {};
  LiveLocationUpdate? _incomingLiveLocation;
  StreamSubscription<LiveLocationUpdate>? _liveLocationSub;
  Timer? _liveLocationExpiry;
  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      unawaited(
        ref.read(chatProvider.notifier).markConversationRead(widget.peerId),
      );
      _startTypingPoll();
      _startExpirySweep();
      ref.read(chatProvider.notifier).sweepExpiredAndRefresh();
      _liveLocationSub = ref
          .read(rustServiceProvider)
          .liveLocationUpdates
          .listen((update) {
            if (!mounted || update.senderId != widget.peerId) return;
            setState(() => _incomingLiveLocation = update);
            _liveLocationExpiry?.cancel();
            _liveLocationExpiry = Timer(
              update.expiresAt.difference(DateTime.now()),
              () {
                if (mounted) setState(() => _incomingLiveLocation = null);
              },
            );
          });
    });
    _controller.addListener(_onTextChanged);
  }

  void _onTextChanged() {
    final text = _controller.text;
    final convId = 'conv_${widget.peerId}';
    if (text.isNotEmpty) {
      _typingDebounce?.cancel();
      ref.read(rustServiceProvider).sendTypingIndicator(convId, true);
      _typingDebounce = Timer(const Duration(seconds: 3), () {
        ref.read(rustServiceProvider).sendTypingIndicator(convId, false);
      });
    } else {
      _typingDebounce?.cancel();
      ref.read(rustServiceProvider).sendTypingIndicator(convId, false);
    }
  }

  void _startTypingPoll() {
    // polling getTypingUserIds every second (network + battery).
    _typingSub?.cancel();
    final convId = 'conv_${widget.peerId}';
    final myId = ref.read(chatProvider.notifier).myPeerId;
    _typingSub = ref
        .read(rustServiceProvider)
        .typingStream
        .where(
          (e) =>
              e.conversationId == convId &&
              e.senderId.isNotEmpty &&
              e.senderId != myId,
        )
        .listen((e) {
          if (!mounted) return;
          _typingExpiry[e.senderId]?.cancel();
          if (e.isTyping) {
            _typingExpiry[e.senderId] = Timer(const Duration(seconds: 6), () {
              if (mounted && _typingUsers.remove(e.senderId)) setState(() {});
            });
            if (_typingUsers.add(e.senderId) && mounted) setState(() {});
          } else {
            _typingExpiry.remove(e.senderId);
            if (_typingUsers.remove(e.senderId) && mounted) setState(() {});
          }
        });
  }

  Timer? _expirySweepTimer;
  Future<void> _sendText() async {
    final text = _controller.text.trim();
    if (text.isEmpty) return;
    final capturedReplyId = _replyId;
    final capturedPreview = _replyPreview;
    try {
      await ref
          .read(chatProvider.notifier)
          .sendMessage(
            widget.peerId,
            text,
            replyTo: capturedReplyId,
            selfDestruct: _disappearingSeconds,
          );
    } catch (e) {
      if (mounted) {
        final strings = AppLocalizations.of(context)!;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(strings.errorWithDetails(e.toString()))),
        );
      }
      return;
    }
    // Link reply durably using the real sent message id (last state entry). The pending id above is now the sent id.
    if (capturedReplyId != null) {
      final all = ref.read(chatProvider);
      final last = all.isNotEmpty ? all.last : null;
      final realId =
          last?.id.toString() ??
          DateTime.now().millisecondsSinceEpoch.toString();
      unawaited(
        ref
            .read(enhancedMessagingServiceProvider)
            .createReply(
              messageId: realId,
              repliedToMessageId: capturedReplyId,
              repliedToSender: widget.peerId,
              repliedToContentPreview: capturedPreview ?? '',
            )
            .then<void>(
              (_) {},
              onError: (Object error, StackTrace stackTrace) {
              },
            ),
      );
    }
    _controller.clear();
    setState(() {
      _replyId = null;
      _replyPreview = null;
    });
    await ref
        .read(rustServiceProvider)
        .sendTypingIndicator('conv_${widget.peerId}', false);
  }

  void _startExpirySweep() {
    _expirySweepTimer?.cancel();
    _expirySweepTimer = Timer.periodic(const Duration(seconds: 10), (_) async {
      await ref.read(chatProvider.notifier).sweepExpiredAndRefresh();
      if (mounted) setState(() {});
    });
  }

  Future<void> _pickImage() async {
    final strings = AppLocalizations.of(context)!;
    try {
      final XFile? image = await _imagePicker.pickImage(
        source: ImageSource.gallery,
      );
      if (image != null) {
        final file = File(image.path);
        // WhatsApp-parity: caption preview before send (was orphan screen).
        String caption = '';
        if (mounted) {
          final result = await Navigator.push<String>(
            context,
            MaterialPageRoute(builder: (_) => MediaPreviewScreen(file: file)),
          );
          if (result == null) return; // user cancelled (back button)
          caption = result.trim();
        }
        await ref
            .read(chatProvider.notifier)
            .sendFileMessage(widget.peerId, file);
        if (caption.isNotEmpty) {
          await ref
              .read(chatProvider.notifier)
              .sendMessage(widget.peerId, caption);
        }
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(strings.errorWithDetails(e.toString()))),
        );
      }
    }
  }

  Future<void> _pickFile() async {
    final strings = AppLocalizations.of(context)!;
    try {
      final result = await FilePicker.platform.pickFiles();
      if (result == null || result.files.isEmpty) return;
      final path = result.files.single.path;
      if (path == null) return;
      // Stability: fail fast on absurd sizes (Rust also caps 200MB P2P).
      try {
        final len = await File(path).length();
        if (len > 200 * 1024 * 1024) {
          if (mounted) {
            ScaffoldMessenger.of(
              context,
            ).showSnackBar(SnackBar(content: Text(strings.fileTooLarge)));
          }
          return;
        }
      } catch (e) {
        final _ = e;
      }
      await ref
          .read(chatProvider.notifier)
          .sendFileMessage(widget.peerId, File(path));
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(strings.errorWithDetails(e.toString()))),
        );
      }
    }
  }

  Future<void> _startRecording() async {
    final strings = AppLocalizations.of(context)!;
    try {
      if (await _audioRecorder.hasPermission()) {
        final config = const RecordConfig(
          encoder: AudioEncoder.aacLc,
          numChannels: 1,
          sampleRate: 44100,
          bitRate: 128000,
        );
        await _audioRecorder.start(config, path: '');
        setState(() => _isRecording = true);
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text(strings.micError(e.toString()))));
      }
    }
  }

  Future<void> _stopRecording() async {
    final strings = AppLocalizations.of(context)!;
    try {
      final path = await _audioRecorder.stop();
      if (path != null) {
        await ref
            .read(chatProvider.notifier)
            .sendVoiceMessage(widget.peerId, path);
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(strings.recordingError(e.toString()))),
        );
      }
    }
    setState(() => _isRecording = false);
  }

  void _showReactionPicker(String messageId) {
    final strings = AppLocalizations.of(context)!;
    showModalBottomSheet(
      context: context,
      builder: (ctx) {
        const emojis = ['❤️', '👍', '👎', '😂', '😮', '😢', '🙏', '🔥'];
        return Container(
          padding: const EdgeInsets.all(12),
          child: Wrap(
            spacing: 8,
            children: emojis
                .map(
                  (e) => GestureDetector(
                    onTap: () async {
                      Navigator.pop(ctx);
                      try {
                        await ref
                            .read(enhancedMessagingServiceProvider)
                            .addReaction(messageId: messageId, emoji: e);
                        setState(() {
                          _reactions.putIfAbsent(messageId, () => {});
                          _reactions[messageId]!
                              .putIfAbsent(e, () => [])
                              .add('me');
                        });
                      } catch (err) {
                        if (mounted) {
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(
                              content: Text(
                                strings.reactionFailed(err.toString()),
                              ),
                            ),
                          );
                        }
                      }
                    },
                    child: Text(e, style: const TextStyle(fontSize: 28)),
                  ),
                )
                .toList(),
          ),
        );
      },
    );
  }

  void _showDisappearingSheet() {
    final strings = AppLocalizations.of(context)!;
    showModalBottomSheet(
      context: context,
      builder: (ctx) {
        final options = <int?>[null, 15, 60, 300, 3600, 86400];
        final labels = [
          strings.timerOff,
          strings.timer15Seconds,
          strings.timer1Minute,
          strings.timer5Minutes,
          strings.timer1Hour,
          strings.timer1Day,
        ];
        return ListView.builder(
          shrinkWrap: true,
          itemCount: options.length,
          itemBuilder: (_, i) => ListTile(
            title: Text(labels[i]),
            trailing: _disappearingSeconds == options[i]
                ? const Icon(Icons.check, color: Colors.green)
                : null,
            onTap: () async {
              Navigator.pop(ctx);
              try {
                await ref
                    .read(enhancedMessagingServiceProvider)
                    .setDisappearingTimer(
                      conversationId: 'conv_${widget.peerId}',
                      timer: Duration(seconds: options[i] ?? 0),
                    );
                if (mounted) {
                  setState(() => _disappearingSeconds = options[i]);
                }
              } catch (error) {
                if (mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(content: Text(UxCopy.rustError(context, error))),
                  );
                }
              }
            },
          ),
        );
      },
    );
  }

  void _showMessageActions(ChatMessage m) {
    final isMine = m.isMine;
    final strings = AppLocalizations.of(context)!;
    showModalBottomSheet(
      context: context,
      builder: (ctx) => SafeArea(
        child: Wrap(
          children: [
            ListTile(
              leading: const Icon(Icons.reply),
              title: Text(strings.reply),
              onTap: () {
                Navigator.pop(ctx);
                setState(() {
                  _replyId = m.id.toString();
                  _replyPreview = m.textContent;
                });
              },
            ),
            ListTile(
              leading: const Icon(Icons.emoji_emotions_outlined),
              title: Text(strings.react),
              onTap: () {
                Navigator.pop(ctx);
                _showReactionPicker(m.id.toString());
              },
            ),
            ListTile(
              leading: const Icon(Icons.forward),
              title: Text(strings.forward),
              onTap: () {
                Navigator.pop(ctx);
                _showForwardPicker(m.id);
              },
            ),
            if (isMine)
              ListTile(
                leading: const Icon(Icons.edit),
                title: Text(strings.edit),
                onTap: () {
                  Navigator.pop(ctx);
                  _showEditDialog(m);
                },
              ),
            ListTile(
              leading: Icon(Icons.delete, color: Colors.red.shade300),
              title: Text(
                isMine ? strings.deleteForEveryone : strings.deleteForMe,
                style: TextStyle(color: Colors.red.shade300),
              ),
              onTap: () async {
                Navigator.pop(ctx);
                final forEveryone = isMine;
                await ref
                    .read(chatProvider.notifier)
                    .deleteMessage(
                      widget.peerId,
                      m.id,
                      forEveryone: forEveryone,
                    );
                if (mounted) setState(() {});
              },
            ),
            ListTile(
              leading: const Icon(Icons.bookmark_border),
              title: Text(strings.save),
              onTap: () async {
                Navigator.pop(ctx);
                try {
                  await ref
                      .read(rustServiceProvider)
                      .saveMessage(m.id.toString());
                  if (mounted) {
                    ScaffoldMessenger.of(
                      context,
                    ).showSnackBar(SnackBar(content: Text(strings.saved)));
                  }
                } catch (e) {
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text(strings.saveFailed(e.toString()))),
                    );
                  }
                }
              },
            ),
            ListTile(
              leading: const Icon(Icons.copy),
              title: Text(strings.copyText),
              onTap: () async {
                Navigator.pop(ctx);
                final t = m.textContent?.toString() ?? '';
                if (t.isEmpty) {
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text(strings.nothingToCopy)),
                    );
                  }
                  return;
                }
                await Clipboard.setData(ClipboardData(text: t));
                if (mounted) {
                  ScaffoldMessenger.of(
                    context,
                  ).showSnackBar(SnackBar(content: Text(strings.copied)));
                }
              },
            ),
          ],
        ),
      ),
    );
  }

  void _showEditDialog(ChatMessage m) {
    final strings = AppLocalizations.of(context)!;
    final ctrl = TextEditingController(text: m.textContent ?? '');
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(strings.editMessage),
        content: TextField(controller: ctrl, maxLines: null, autofocus: true),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(strings.cancel),
          ),
          ElevatedButton(
            onPressed: () async {
              final t = ctrl.text.trim();
              Navigator.pop(ctx);
              if (t.isEmpty) return;
              await ref
                  .read(chatProvider.notifier)
                  .editMessage(widget.peerId, m.id, t);
              if (mounted) setState(() {});
            },
            child: Text(strings.save),
          ),
        ],
      ),
    );
  }

  void _showForwardPicker(int messageId) {
    final strings = AppLocalizations.of(context)!;
    final contacts = ref.read(contactsProvider);
    showModalBottomSheet(
      context: context,
      builder: (ctx) => ListView(
        shrinkWrap: true,
        children: contacts
            .map(
              (c) => ListTile(
                title: Text(c.displayName),
                onTap: () async {
                  Navigator.pop(ctx);
                  await ref
                      .read(chatProvider.notifier)
                      .forwardMessage(messageId, c.peerId);
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(
                        content: Text(strings.forwardedTo(c.displayName)),
                      ),
                    );
                  }
                },
              ),
            )
            .toList(),
      ),
    );
  }

  void _showContactSharePicker() {
    final contacts = ref.read(contactsProvider);
    final strings = AppLocalizations.of(context)!;
    showModalBottomSheet(
      context: context,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Padding(
              padding: const EdgeInsets.all(12),
              child: Text(
                strings.shareContactTitle,
                style: const TextStyle(
                  fontWeight: FontWeight.bold,
                  fontSize: 16,
                ),
              ),
            ),
            Flexible(
              child: ListView(
                shrinkWrap: true,
                children: contacts
                    .map(
                      (c) => ListTile(
                        leading: CircleAvatar(
                          child: Text(
                            c.displayName.isEmpty
                                ? '?'
                                : c.displayName[0].toUpperCase(),
                          ),
                        ),
                        title: Text(c.displayName),
                        subtitle: Text(
                          c.peerId.length > 24
                              ? '${c.peerId.substring(0, 12)}…'
                              : c.peerId,
                          style: const TextStyle(
                            fontSize: 11,
                            fontFamily: 'monospace',
                          ),
                        ),
                        onTap: () async {
                          Navigator.pop(ctx);
                          await ref
                              .read(chatProvider.notifier)
                              .sendContactMessage(
                                widget.peerId,
                                c.displayName,
                                c.peerId,
                              );
                          if (mounted) setState(() {});
                        },
                      ),
                    )
                    .toList(),
              ),
            ),
          ],
        ),
      ),
    );
  }

  void _showPollSheet() {
    final strings = AppLocalizations.of(context)!;
    final qCtrl = TextEditingController();
    final oCtrls = [TextEditingController(), TextEditingController()];
    showModalBottomSheet(
      context: context,
      isScrollControlled: true,
      builder: (ctx) => Padding(
        padding: EdgeInsets.only(
          bottom: MediaQuery.of(ctx).viewInsets.bottom,
          left: 16,
          right: 16,
          top: 16,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              strings.createPoll,
              style: const TextStyle(fontWeight: FontWeight.bold, fontSize: 16),
            ),
            TextField(
              controller: qCtrl,
              decoration: InputDecoration(labelText: strings.question),
            ),
            ...oCtrls.map(
              (c) => TextField(
                controller: c,
                decoration: InputDecoration(labelText: strings.option),
              ),
            ),
            const SizedBox(height: 12),
            ElevatedButton(
              onPressed: () async {
                final q = qCtrl.text.trim();
                final opts = oCtrls
                    .map((c) => c.text.trim())
                    .where((s) => s.isNotEmpty)
                    .toList();
                if (q.isEmpty || opts.length < 2) return;
                Navigator.pop(ctx);
                final id = await ref
                    .read(chatProvider.notifier)
                    .createPoll(widget.peerId, q, opts);
                if (mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(
                      content: Text(
                        id != null
                            ? strings.pollCreated(id)
                            : strings.pollFailed,
                      ),
                    ),
                  );
                }
              },
              child: Text(strings.create),
            ),
            const SizedBox(height: 16),
          ],
        ),
      ),
    );
  }

  void _showScheduleSheet() {
    final strings = AppLocalizations.of(context)!;
    final tCtrl = TextEditingController();
    DateTime? picked = DateTime.now().add(const Duration(minutes: 10));
    showModalBottomSheet(
      context: context,
      isScrollControlled: true,
      builder: (ctx) => Padding(
        padding: EdgeInsets.only(
          bottom: MediaQuery.of(ctx).viewInsets.bottom,
          left: 16,
          right: 16,
          top: 16,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              strings.scheduleMessage,
              style: const TextStyle(fontWeight: FontWeight.bold),
            ),
            TextField(
              controller: tCtrl,
              decoration: InputDecoration(labelText: strings.messageHint),
            ),
            const SizedBox(height: 8),
            ElevatedButton(
              onPressed: () async {
                final txt = tCtrl.text.trim();
                if (txt.isEmpty) return;
                Navigator.pop(ctx);
                final sid = await ref
                    .read(chatProvider.notifier)
                    .scheduleMessage(widget.peerId, txt, picked);
                if (mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(
                      content: Text(
                        sid != null
                            ? strings.scheduled
                            : strings.scheduleFailed,
                      ),
                    ),
                  );
                }
              },
              child: Text(strings.scheduleForTenMinutes),
            ),
          ],
        ),
      ),
    );
  }

  @override
  void dispose() {
    if (_isRecording) {
      _audioRecorder.stop().catchError((_, __) => null);
    }
    _typingDebounce?.cancel();
    _typingSub?.cancel();
    _liveLocationSub?.cancel();
    _liveLocationExpiry?.cancel();
    for (final t in _typingExpiry.values) {
      t.cancel();
    }
    _typingExpiry.clear();
    _expirySweepTimer?.cancel();
    _controller.removeListener(_onTextChanged);
    _controller.dispose();
    _searchController.dispose();
    _audioRecorder.dispose();
    if (mounted) {
      ref
          .read(rustServiceProvider)
          .sendTypingIndicator('conv_${widget.peerId}', false);
    }
    super.dispose();
  }

  Future<void> _showLiveLocationShareDialog() async {
    final strings = AppLocalizations.of(context)!;
    final accepted = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: Text(strings.liveLocationTitle),
        content: Text(strings.liveLocationConsent),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialogContext, false),
            child: Text(strings.cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(dialogContext, true),
            child: Text(strings.shareLiveLocation),
          ),
        ],
      ),
    );
    if (accepted != true || !mounted) return;

    final manager = LiveLocationManager(
      rustService: ref.read(rustServiceProvider),
      peerId: widget.peerId,
      conversationId: 'conv_${widget.peerId}',
    );
    try {
      await manager.start();
    } catch (error) {
      manager.dispose();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              error.toString().contains('permission')
                  ? strings.liveLocationPermissionDenied
                  : error.toString(),
            ),
          ),
        );
      }
      return;
    }
    if (!mounted) {
      manager.dispose();
      return;
    }
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (dialogContext) => AlertDialog(
        title: Text(strings.liveLocationTitle),
        content: SizedBox(
          width: 420,
          height: 320,
          child: ValueListenableBuilder(
            valueListenable: manager.position,
            builder: (context, position, _) {
              if (position == null) {
                return const Center(child: CircularProgressIndicator());
              }
              final point = ll.LatLng(position.latitude, position.longitude);
              return Column(
                children: [
                  Expanded(
                    child: FlutterMap(
                      options: MapOptions(
                        initialCenter: point,
                        initialZoom: 15,
                        interactionOptions: const InteractionOptions(
                          flags: InteractiveFlag.all,
                        ),
                      ),
                      children: [
                        TileLayer(
                          urlTemplate:
                              'https://tile.openstreetmap.org/{z}/{x}/{y}.png',
                          userAgentPackageName: 'com.ghost.ghost_sovereign',
                        ),
                        MarkerLayer(
                          markers: [
                            Marker(
                              point: point,
                              width: 48,
                              height: 48,
                              child: const Icon(
                                Icons.my_location,
                                color: Colors.blue,
                                size: 36,
                              ),
                            ),
                          ],
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 12),
                  SizedBox(
                    width: double.infinity,
                    child: FilledButton.icon(
                      onPressed: () async {
                        await manager.stop();
                        if (dialogContext.mounted) {
                          Navigator.pop(dialogContext);
                        }
                      },
                      icon: const Icon(Icons.stop_circle_outlined),
                      label: Text(strings.stopSharingLocation),
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ),
    );
    manager.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final strings = AppLocalizations.of(context)!;
    final allMessages = ref.watch(messagesForPeerProvider(widget.peerId));
    final messages = _isSearching && _searchController.text.isNotEmpty
        ? allMessages
              .where(
                (m) => (m.textContent ?? '').toLowerCase().contains(
                  _searchController.text.toLowerCase(),
                ),
              )
              .toList()
        : allMessages;
    final matchingContacts = ref
        .watch(contactsProvider)
        .where((c) => c.peerId == widget.peerId);
    final isOnline =
        matchingContacts.isNotEmpty && matchingContacts.first.isOnline;
    String presenceText;
    try {
      if (_typingUsers.isNotEmpty) {
        presenceText = strings.peerTyping;
      } else if (isOnline) {
        presenceText = strings.online;
      } else {
        presenceText = ref
            .read(rustServiceProvider)
            .presenceLabel(widget.peerId);
      }
    } catch (_) {
      presenceText = _typingUsers.isNotEmpty
          ? strings.peerTyping
          : (isOnline ? strings.online : strings.offline);
    }

    // mark read when messages change and screen is visible
    ref.listen(chatProvider, (_, __) {
      if (mounted) {
        unawaited(
          ref.read(chatProvider.notifier).markConversationRead(widget.peerId),
        );
      }
    });

    return Scaffold(
      appBar: AppBar(
        title: _isSearching
            ? TextField(
                controller: _searchController,
                autofocus: true,
                decoration: InputDecoration(
                  hintText: strings.searchInConversation,
                  border: InputBorder.none,
                ),
                onChanged: (_) => setState(() {}),
              )
            : Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    widget.peerName.isEmpty ? strings.contact : widget.peerName,
                  ),
                  Semantics(
                    label: '${strings.presence}: $presenceText',
                    child: Text(
                      presenceText,
                      style: TextStyle(
                        fontSize: 12,
                        color: _typingUsers.isNotEmpty
                            ? Colors.lightBlueAccent
                            : Colors.grey[400],
                      ),
                    ),
                  ),
                ],
              ),
        actions: [
          if (!_isSearching) ...[
            IconButton(
              tooltip: _isSearching
                  ? strings.closeSearch
                  : strings.searchConversation,
              icon: Icon(_isSearching ? Icons.close : Icons.search),
              onPressed: () => setState(() {
                _isSearching = !_isSearching;
                if (!_isSearching) _searchController.clear();
              }),
            ),
            IconButton(
              icon: Icon(
                _disappearingSeconds != null
                    ? Icons.timer
                    : Icons.timer_outlined,
                color: _disappearingSeconds != null
                    ? Colors.orangeAccent
                    : null,
              ),
              onPressed: _showDisappearingSheet,
              tooltip: strings.disappearingTimer,
            ),
            IconButton(
              icon: const Icon(Icons.poll_outlined),
              onPressed: _showPollSheet,
              tooltip: strings.createPoll,
            ),
            IconButton(
              icon: const Icon(Icons.schedule),
              onPressed: _showScheduleSheet,
              tooltip: strings.scheduleMessage,
            ),
            IconButton(
              icon: const Icon(Icons.smart_toy_outlined),
              tooltip: strings.openBots,
              onPressed: () => Navigator.push(
                context,
                MaterialPageRoute(builder: (_) => const BotsScreen()),
              ),
            ),
            IconButton(
              icon: const Icon(Icons.payments_outlined),
              tooltip: strings.openPayments,
              onPressed: () => Navigator.push(
                context,
                MaterialPageRoute(builder: (_) => const PaymentsScreen()),
              ),
            ),
            PopupMenuButton<String>(
              onSelected: (v) async {
                if (v == 'block') {
                  try {
                    await ref
                        .read(rustServiceProvider)
                        .blockUser(widget.peerId);
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text(strings.userBlocked)),
                      );
                    }
                  } catch (e) {
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(
                          content: Text(strings.blockFailed(e.toString())),
                        ),
                      );
                    }
                  }
                } else if (v == 'clear') {
                  await ref
                      .read(chatProvider.notifier)
                      .markConversationRead(widget.peerId);
                } else if (v == 'sweep') {
                  await ref
                      .read(chatProvider.notifier)
                      .sweepExpiredAndRefresh();
                  setState(() {});
                }
              },
              itemBuilder: (_) => [
                PopupMenuItem(value: 'block', child: Text(strings.blockUser)),
                PopupMenuItem(value: 'clear', child: Text(strings.markAsRead)),
                PopupMenuItem(
                  value: 'sweep',
                  child: Text(strings.sweepExpired),
                ),
              ],
            ),
          ] else
            IconButton(
              tooltip: strings.closeSearch,
              icon: const Icon(Icons.close),
              onPressed: () => setState(() {
                _isSearching = false;
                _searchController.clear();
              }),
            ),
          IconButton(
            icon: const Icon(Icons.phone),
            onPressed: () => _initiateCall(false),
            tooltip: strings.voiceCall,
          ),
          IconButton(
            icon: const Icon(Icons.videocam),
            onPressed: () => _initiateCall(true),
            tooltip: strings.videoCall,
          ),
        ],
      ),
      body: Column(
        children: [
          if (_incomingLiveLocation != null &&
              _incomingLiveLocation!.expiresAt.isAfter(DateTime.now()))
            SizedBox(
              height: 190,
              child: Semantics(
                label: AppLocalizations.of(context)!.liveLocationTitle,
                child: FlutterMap(
                  options: MapOptions(
                    initialCenter: ll.LatLng(
                      _incomingLiveLocation!.latitude,
                      _incomingLiveLocation!.longitude,
                    ),
                    initialZoom: 14,
                  ),
                  children: [
                    TileLayer(
                      urlTemplate:
                          'https://tile.openstreetmap.org/{z}/{x}/{y}.png',
                      userAgentPackageName: 'com.ghost.ghost_sovereign',
                    ),
                    MarkerLayer(
                      markers: [
                        Marker(
                          point: ll.LatLng(
                            _incomingLiveLocation!.latitude,
                            _incomingLiveLocation!.longitude,
                          ),
                          width: 48,
                          height: 48,
                          child: const Icon(
                            Icons.location_on,
                            color: Colors.red,
                            size: 36,
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          if (_typingUsers.isNotEmpty)
            Container(
              width: double.infinity,
              color: Colors.white10,
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
              child: Text(
                _typingUsers.length == 1
                    ? strings.peerTyping
                    : strings.peersTyping,
                style: const TextStyle(
                  fontSize: 12,
                  color: Colors.lightBlueAccent,
                  fontStyle: FontStyle.italic,
                ),
              ),
            ),
          if (_disappearingSeconds != null)
            Container(
              width: double.infinity,
              color: Colors.orange.withValues(alpha: 0.15),
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
              child: Row(
                children: [
                  const Icon(Icons.timer, size: 14, color: Colors.orangeAccent),
                  const SizedBox(width: 6),
                  Text(
                    strings.disappearingSeconds('$_disappearingSeconds'),
                    style: const TextStyle(
                      fontSize: 11,
                      color: Colors.orangeAccent,
                    ),
                  ),
                  const Spacer(),
                  IconButton(
                    tooltip: strings.cancel,
                    icon: const Icon(
                      Icons.close,
                      size: 18,
                      color: Colors.orangeAccent,
                    ),
                    onPressed: () =>
                        setState(() => _disappearingSeconds = null),
                  ),
                ],
              ),
            ),
          Expanded(
            child: messages.isEmpty
                ? Center(
                    child: Text(
                      _isSearching
                          ? strings.noSearchResults
                          : strings.noMessages,
                    ),
                  )
                : ListView.builder(
                    reverse: true,
                    itemCount: messages.length,
                    itemBuilder: (_, i) {
                      final m = messages[i];
                      final reactionGroups = _reactions[m.id.toString()];
                      return GestureDetector(
                        onLongPress: () => _showMessageActions(m),
                        child: MessageBubble(
                          message: m,
                          onReply: () => setState(() {
                            _replyId = m.id.toString();
                            _replyPreview =
                                m.textContent != null &&
                                    m.textContent!.length > 60
                                ? '${m.textContent!.substring(0, 60)}…'
                                : m.textContent;
                          }),
                          onReaction: () =>
                              _showReactionPicker(m.id.toString()),
                          reactionGroups: reactionGroups,
                          replyPreview: m.replyToId != null
                              ? _replyPreview
                              : null,
                        ),
                      );
                    },
                  ),
          ),
          if (_replyId != null)
            Container(
              color: Colors.black38,
              padding: const EdgeInsets.all(8),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      strings.replyingTo(
                        _replyPreview ??
                            strings.messageReference(_replyId ?? ''),
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  const Spacer(),
                  IconButton(
                    tooltip: strings.cancel,
                    icon: const Icon(Icons.close),
                    onPressed: () => setState(() {
                      _replyId = null;
                      _replyPreview = null;
                    }),
                  ),
                ],
              ),
            ),
          _buildInputBar(),
        ],
      ),
    );
  }

  bool _showStickerPicker = false;
  void _toggleStickerPicker() =>
      setState(() => _showStickerPicker = !_showStickerPicker);

  Widget _buildInputBar() {
    final strings = AppLocalizations.of(context)!;
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (_showStickerPicker)
          StickerPicker(
            peerId: widget.peerId,
            conversationId: 'conv_${widget.peerId}',
            onSent: (_) => setState(() => _showStickerPicker = false),
          ),
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
          color: Theme.of(context).colorScheme.surfaceContainerHighest,
          child: Row(
            children: [
              IconButton(
                icon: const Icon(Icons.emoji_emotions_outlined),
                onPressed: _toggleStickerPicker,
                tooltip: strings.stickerGif,
              ),
              IconButton(
                icon: const Icon(Icons.attach_file),
                onPressed: _pickFile,
                tooltip: strings.attachFile,
              ),
              IconButton(
                icon: const Icon(Icons.image),
                onPressed: _pickImage,
                tooltip: strings.chooseImage,
              ),
              IconButton(
                icon: const Icon(Icons.person_add_alt),
                onPressed: _showContactSharePicker,
                tooltip: strings.shareContact,
              ),
              IconButton(
                tooltip: strings.shareLiveLocation,
                constraints: const BoxConstraints(minWidth: 48, minHeight: 48),
                icon: const Icon(Icons.my_location),
                onPressed: _showLiveLocationShareDialog,
              ),
              IconButton(
                icon: const Icon(Icons.location_on_outlined),
                onPressed: () async {
                  final picked = await showDialog<ll.LatLng>(
                    context: context,
                    builder: (_) => const LocationPickerDialog(),
                  );
                  if (picked == null) return;
                  try {
                    await ref
                        .read(chatProvider.notifier)
                        .sendLocationMessage(
                          widget.peerId,
                          picked.latitude,
                          picked.longitude,
                        );
                  } catch (e) {
                    if (mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(
                          content: Text(strings.locationFailed(e.toString())),
                        ),
                      );
                    }
                  }
                },
                tooltip: strings.shareLocation,
              ),
              Expanded(
                child: Semantics(
                  label: strings.messageInput,
                  textField: true,
                  hint: strings.typeMessage,
                  child: TextField(
                    controller: _controller,
                    maxLines: null,
                    decoration: InputDecoration.collapsed(
                      hintText: strings.messageHint,
                    ),
                    onSubmitted: (_) => _sendText(),
                    onTap: () {
                      if (_showStickerPicker) {
                        setState(() => _showStickerPicker = false);
                      }
                    },
                  ),
                ),
              ),
              _isRecording
                  ? Semantics(
                      label: strings.stopRecording,
                      button: true,
                      child: IconButton(
                        tooltip: strings.stopRecording,
                        icon: const Icon(Icons.stop, color: Colors.red),
                        onPressed: _stopRecording,
                      ),
                    )
                  : Semantics(
                      label: strings.recordVoiceMessage,
                      button: true,
                      child: IconButton(
                        tooltip: strings.recordVoiceMessage,
                        icon: const Icon(Icons.mic),
                        onPressed: _startRecording,
                      ),
                    ),
              Semantics(
                label: strings.sendMessage,
                button: true,
                child: IconButton(
                  tooltip: strings.sendMessage,
                  icon: const Icon(Icons.send),
                  onPressed: _sendText,
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }

  void _initiateCall(bool isVideo) {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => CallScreen(
          peerId: widget.peerId,
          peerName: widget.peerName,
          isVideo: isVideo,
          isIncoming: false,
        ),
      ),
    );
  }
}
