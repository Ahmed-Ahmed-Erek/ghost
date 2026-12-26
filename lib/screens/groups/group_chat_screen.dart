import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:file_picker/file_picker.dart';
import 'package:latlong2/latlong.dart' as ll;
import 'package:image_picker/image_picker.dart';
import 'package:path_provider/path_provider.dart';
import 'package:record/record.dart';
import '../../providers/chat_provider.dart';
import '../../services/rust_service.dart';
import '../../widgets/message_bubble.dart';
import '../../widgets/location_picker.dart';
import '../media/preview_screen.dart';
import 'package:share_plus/share_plus.dart';
import 'package:flutter/services.dart';

class GroupChatScreen extends ConsumerStatefulWidget {
  final String groupId;
  final String groupName;

  const GroupChatScreen({
    super.key,
    required this.groupId,
    required this.groupName,
  });

  @override
  ConsumerState<GroupChatScreen> createState() => _GroupChatScreenState();
}

class _GroupChatScreenState extends ConsumerState<GroupChatScreen> {
  final _controller = TextEditingController();
  final _audioRecorder = AudioRecorder();
  bool _isRecording = false;
  String? _replyId;
  final ImagePicker _imagePicker = ImagePicker();
  List<String> _members = [];
  StreamSubscription<TypingEvent>? _typingSub;
  final Map<String, Timer> _typingExpiry = {};
  final Set<String> _typingUsers = {};

  @override
  void initState() {
    super.initState();
    _loadMembers();
    _startTypingPoll();
  }

  Future<void> _loadMembers() async {
    try {
      final groups = await ref.read(rustServiceProvider).getGroups();
      final g = groups.firstWhere(
        (x) => x.id == widget.groupId,
        orElse: () => groups.first,
      );
      if (mounted) setState(() => _members = g.members);
    } catch (e) {
      final _ = e;
    }
  }

  void _startTypingPoll() {
    _typingSub?.cancel();
    final myId = ref.read(chatProvider.notifier).myPeerId;
    _typingSub = ref
        .read(rustServiceProvider)
        .typingStream
        .where(
          (e) =>
              e.senderId.isNotEmpty &&
              e.senderId != myId &&
              _isGroupConversation(e.conversationId),
        )
        .listen((e) {
          if (!context.mounted) return;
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

  /// Typing wake-ups may carry the raw group id or a `conv_` alias.
  bool _isGroupConversation(String conversationId) {
    if (conversationId == widget.groupId) return true;
    final norm = conversationId.startsWith('conv_')
        ? conversationId.substring(5)
        : conversationId;
    return norm == widget.groupId;
  }

  Future<void> _sendText() async {
    final text = _controller.text.trim();
    if (text.isEmpty) return;
    // P0 moderation: @all is allowed (highlighted in bubble via @mention parser).
    // For groups >32 members, only admins/owners may use @all (WhatsApp parity) — block, don't just warn.
    if (text.contains('@all') && _members.length > 32) {
      bool isAdmin = false;
      try {
        isAdmin = await ref
            .read(rustServiceProvider)
            .isGroupAdminOrOwner(widget.groupId);
      } catch (e) {
        final _ = e;
      }
      if (!isAdmin) {
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(
              content: Text(
                '@all in large groups is admin-only — message not sent',
              ),
            ),
          );
        }
        return;
      }
    }
    // Single source of truth: RustService fans out + streams via SimMessage -> chatProvider._onInbox.
    // Do NOT call chatProvider.sendMessage (was causing triple echo: RustService + chatProvider + stream).
    unawaited(
      ref
          .read(rustServiceProvider)
          .sendGroupTextAction(widget.groupId, text)
          .then((_) {
            // Mark as read locally; stream will deliver echo via chatProvider
          })
          .catchError((e) {
            if (mounted) {
              ScaffoldMessenger.of(
                context,
              ).showSnackBar(SnackBar(content: Text('Send failed: $e')));
            }
          }),
    );
    _controller.clear();
    setState(() => _replyId = null);
  }

  Future<void> _pickImage() async {
    try {
      final XFile? image = await _imagePicker.pickImage(
        source: ImageSource.gallery,
      );
      if (image != null) {
        final file = File(image.path);
        String caption = '';
        if (mounted) {
          final result = await Navigator.push<String>(
            context,
            MaterialPageRoute(builder: (_) => MediaPreviewScreen(file: file)),
          );
          if (result == null) return;
          caption = result.trim();
        }
        await ref
            .read(rustServiceProvider)
            .sendFileAction(
              widget.groupId,
              file.path,
              image.name.split('/').last,
              groupId: widget.groupId,
            );
        if (caption.isNotEmpty) {
          await ref
              .read(rustServiceProvider)
              .sendGroupTextAction(widget.groupId, caption);
        }
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Error: $e')));
      }
    }
  }

  Future<void> _pickFile() async {
    try {
      final result = await FilePicker.platform.pickFiles();
      if (result == null || result.files.isEmpty) return;
      final file = result.files.single;
      final path = file.path;
      if (path == null) return;
      try {
        final len = await File(path).length();
        if (len > 200 * 1024 * 1024) {
          if (mounted) {
            ScaffoldMessenger.of(context).showSnackBar(
              SnackBar(
                content: Text(AppLocalizations.of(context)!.fileTooLarge),
              ),
            );
          }
          return;
        }
      } catch (e) {
        final _ = e;
      }
      await ref
          .read(rustServiceProvider)
          .sendFileAction(
            widget.groupId,
            path,
            file.name,
            groupId: widget.groupId,
          );
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Error: $e')));
      }
    }
  }

  Future<void> _startRecording() async {
    try {
      if (await _audioRecorder.hasPermission()) {
        const cfg = RecordConfig(
          encoder: AudioEncoder.aacLc,
          numChannels: 1,
          sampleRate: 44100,
          bitRate: 128000,
        );
        await _audioRecorder.start(cfg, path: '');
        setState(() => _isRecording = true);
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Mic error: $e')));
      }
    }
  }

  Future<void> _stopRecording() async {
    try {
      final path = await _audioRecorder.stop();
      if (path != null) {
        await ref
            .read(rustServiceProvider)
            .sendVoiceAction(widget.groupId, path, groupId: widget.groupId);
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Recording error: $e')));
      }
    }
    setState(() => _isRecording = false);
  }

  @override
  void dispose() {
    _controller.dispose();
    _audioRecorder.dispose();
    _typingSub?.cancel();
    for (final t in _typingExpiry.values) {
      t.cancel();
    }
    _typingExpiry.clear();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final messages = ref.watch(messagesForPeerProvider(widget.groupId));
    return Scaffold(
      appBar: AppBar(
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(widget.groupName),
            Text(
              '${_members.length} members${_typingUsers.isNotEmpty ? ' • typing…' : ''}',
              style: TextStyle(
                fontSize: 12,
                color: _typingUsers.isNotEmpty
                    ? Colors.lightBlueAccent
                    : Colors.grey[400],
              ),
            ),
          ],
        ),
        actions: [
          IconButton(
            icon: const Icon(Icons.group_add),
            onPressed: _showAddMember,
            tooltip: 'Add member',
          ),
          IconButton(
            icon: const Icon(Icons.share),
            onPressed: _shareInvite,
            tooltip: 'Share invite link',
          ),
          PopupMenuButton<String>(
            onSelected: (v) async {
              if (v == 'leave') {
                final confirm = await showDialog<bool>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    title: const Text('Leave group?'),
                    content: const Text(
                      'You will be removed from this group and epoch will rotate.',
                    ),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.pop(ctx, false),
                        child: Text(AppLocalizations.of(context)!.cancel),
                      ),
                      FilledButton(
                        onPressed: () => Navigator.pop(ctx, true),
                        child: const Text('Leave'),
                      ),
                    ],
                  ),
                );
                if (confirm != true) return;
                try {
                  await ref
                      .read(rustServiceProvider)
                      .leaveGroup(widget.groupId);
                  if (!context.mounted) return;
                  ScaffoldMessenger.of(
                    context,
                  ).showSnackBar(const SnackBar(content: Text('Left group')));
                  Navigator.pop(context);
                } catch (e) {
                  if (context.mounted) {
                    ScaffoldMessenger.of(
                      context,
                    ).showSnackBar(SnackBar(content: Text('Leave failed: $e')));
                  }
                }
              } else if (v == 'info') {
                _showGroupInfo();
              } else if (v == 'invite') {
                unawaited(_shareInvite());
              } else if (v == 'welcome') {
                unawaited(_editWelcome());
              }
            },
            itemBuilder: (_) => [
              const PopupMenuItem(
                value: 'info',
                child: Text('Group info & admins'),
              ),
              const PopupMenuItem(
                value: 'invite',
                child: Text('Copy invite link'),
              ),
              const PopupMenuItem(
                value: 'welcome',
                child: Text('Welcome message'),
              ),
              const PopupMenuItem(
                value: 'leave',
                child: Text('Leave', style: TextStyle(color: Colors.red)),
              ),
            ],
          ),
        ],
      ),
      body: Column(
        children: [
          if (_typingUsers.isNotEmpty)
            Container(
              width: double.infinity,
              color: Colors.white10,
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
              child: Text(
                '${_typingUsers.join(', ')} typing…',
                style: const TextStyle(
                  fontSize: 12,
                  color: Colors.lightBlueAccent,
                  fontStyle: FontStyle.italic,
                ),
              ),
            ),
          Expanded(
            child: messages.isEmpty
                ? const Center(
                    child: Text('No group messages yet — say hello!'),
                  )
                : ListView.builder(
                    reverse: true,
                    itemCount: messages.length,
                    itemBuilder: (_, i) {
                      final m = messages[i];
                      return GestureDetector(
                        onLongPress: () => _showGroupMessageActions(m),
                        child: MessageBubble(
                          message: m,
                          onReply: () =>
                              setState(() => _replyId = m.id.toString()),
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
                  Text('Replying to $_replyId'),
                  const Spacer(),
                  IconButton(
                    icon: const Icon(Icons.close),
                    onPressed: () => setState(() => _replyId = null),
                  ),
                ],
              ),
            ),
          _buildInputBar(),
        ],
      ),
    );
  }

  Widget _buildInputBar() {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
      color: Theme.of(context).colorScheme.surfaceContainerHighest,
      child: Row(
        children: [
          IconButton(icon: const Icon(Icons.attach_file), onPressed: _pickFile),
          IconButton(icon: const Icon(Icons.image), onPressed: _pickImage),
          IconButton(
            icon: const Icon(Icons.alternate_email),
            tooltip: 'Mention all (@all)',
            onPressed: () {
              final cur = _controller.text;
              final insert = cur.isEmpty || cur.endsWith(' ')
                  ? '@all '
                  : ' @all ';
              _controller.text = '$cur$insert';
              _controller.selection = TextSelection.collapsed(
                offset: _controller.text.length,
              );
            },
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
                    .read(rustServiceProvider)
                    .sendLocationAction(
                      widget.groupId,
                      picked.latitude,
                      picked.longitude,
                      groupId: widget.groupId,
                    );
              } catch (e) {
                if (mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    SnackBar(content: Text('Location failed: $e')),
                  );
                }
              }
            },
            tooltip: 'Share location',
          ),
          Expanded(
            child: TextField(
              controller: _controller,
              maxLines: null,
              decoration: const InputDecoration.collapsed(
                hintText: 'Message to group',
              ),
              onSubmitted: (_) => _sendText(),
            ),
          ),
          _isRecording
              ? IconButton(
                  icon: const Icon(Icons.stop, color: Colors.red),
                  onPressed: _stopRecording,
                )
              : IconButton(
                  icon: const Icon(Icons.mic),
                  onPressed: _startRecording,
                ),
          IconButton(icon: const Icon(Icons.send), onPressed: _sendText),
        ],
      ),
    );
  }

  void _showAddMember() {
    final ctrl = TextEditingController();
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Add member'),
        content: TextField(
          controller: ctrl,
          decoration: const InputDecoration(hintText: 'Peer ID (base64url)'),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          ElevatedButton(
            onPressed: () async {
              final id = ctrl.text.trim();
              if (id.isEmpty) return;
              Navigator.pop(ctx);
              try {
                await ref
                    .read(rustServiceProvider)
                    .addMemberToGroup(widget.groupId, id);
                setState(() => _members = [..._members, id]);
                if (mounted) {
                  ScaffoldMessenger.of(
                    context,
                  ).showSnackBar(const SnackBar(content: Text('Member added')));
                }
                // P0: welcome message (WhatsApp/Telegram parity) — sent as group text if set.
                try {
                  final welcome = await _loadWelcome();
                  if (welcome.trim().isNotEmpty) {
                    await ref
                        .read(rustServiceProvider)
                        .sendGroupTextAction(
                          widget.groupId,
                          '👋 Welcome <@$id>! $welcome',
                        );
                  }
                } catch (e) {
                  final _ = e;
                }
              } catch (e) {
                if (mounted) {
                  ScaffoldMessenger.of(
                    context,
                  ).showSnackBar(SnackBar(content: Text('Add failed: $e')));
                }
              }
            },
            child: const Text('Add'),
          ),
        ],
      ),
    );
  }

  /// P0 moderation: admin/owner may delete any member message for everyone;
  /// members may delete own. Uses existing E2EE `deleteMessage(forEveryone)`.
  Future<void> _showGroupMessageActions(dynamic m) async {
    bool isAdmin = false;
    try {
      isAdmin = await ref
          .read(rustServiceProvider)
          .isGroupAdminOrOwner(widget.groupId);
    } catch (e) {
      final _ = e;
    }
    final isMine = (m.isMine as bool?) ?? false;
    if (!isMine && !isAdmin) return;
    if (!mounted) return;
    await showModalBottomSheet(
      context: context,
      builder: (ctx) => SafeArea(
        child: Wrap(
          children: [
            ListTile(
              leading: const Icon(Icons.reply),
              title: Text(AppLocalizations.of(context)!.reply),
              onTap: () {
                Navigator.pop(ctx);
                setState(() => _replyId = m.id.toString());
              },
            ),
            ListTile(
              leading: Icon(Icons.delete, color: Colors.red.shade300),
              title: Text(
                isMine ? 'Delete for everyone' : 'Delete (admin) for everyone',
                style: TextStyle(color: Colors.red.shade300),
              ),
              onTap: () async {
                Navigator.pop(ctx);
                try {
                  await ref
                      .read(rustServiceProvider)
                      .deleteMessage(m.id.toString(), forEveryone: true);
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(content: Text('Deleted for everyone')),
                    );
                  }
                } catch (e) {
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(content: Text('Delete failed: $e')),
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

  Future<File> _welcomeFile() async {
    final dir = await getApplicationDocumentsDirectory();
    return File('${dir.path}/ghost_group_welcome.json');
  }

  Future<String> _loadWelcome() async {
    try {
      final f = await _welcomeFile();
      if (!await f.exists()) return '';
      final map = jsonDecode(await f.readAsString()) as Map<String, dynamic>;
      return (map[widget.groupId] ?? '').toString();
    } catch (_) {
      return '';
    }
  }

  Future<void> _editWelcome() async {
    final ctrl = TextEditingController(text: await _loadWelcome());
    if (!mounted) return;
    await showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Group welcome message'),
        content: TextField(
          controller: ctrl,
          maxLines: 3,
          decoration: const InputDecoration(
            hintText: 'Shown when a new member joins (e.g. rules, intro)',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          FilledButton(
            onPressed: () async {
              Navigator.pop(ctx);
              try {
                final f = await _welcomeFile();
                Map<String, dynamic> map = {};
                try {
                  if (await f.exists()) {
                    map =
                        jsonDecode(await f.readAsString())
                            as Map<String, dynamic>;
                  }
                } catch (e) {
                  final _ = e;
                }
                map[widget.groupId] = ctrl.text.trim();
                await f.writeAsString(jsonEncode(map));
                if (mounted) {
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('Welcome message saved')),
                  );
                }
              } catch (e) {
                if (mounted) {
                  ScaffoldMessenger.of(
                    context,
                  ).showSnackBar(SnackBar(content: Text('Save failed: $e')));
                }
              }
            },
            child: Text(AppLocalizations.of(context)!.save),
          ),
        ],
      ),
    );
  }

  void _showGroupInfo() {
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(widget.groupName),
        content: SizedBox(
          width: double.maxFinite,
          child: FutureBuilder<List<String>>(
            future: _memberRoles(),
            builder: (_, __) => ListView.builder(
              shrinkWrap: true,
              itemCount: _members.length,
              itemBuilder: (_, i) {
                final pid = _members[i];
                final role = _roleFor(pid);
                return ListTile(
                  title: Text(
                    pid.length > 16
                        ? '${pid.substring(0, 8)}… ($role)'
                        : '$pid ($role)',
                  ),
                  subtitle: Text(
                    pid,
                    style: const TextStyle(
                      fontSize: 10,
                      fontFamily: 'monospace',
                    ),
                  ),
                  trailing: PopupMenuButton<String>(
                    onSelected: (v) => _memberAction(pid, v),
                    itemBuilder: (_) => [
                      if (role != 'admin' && role != 'owner')
                        const PopupMenuItem(
                          value: 'promote',
                          child: Text('Promote to admin'),
                        ),
                      if (role == 'admin')
                        const PopupMenuItem(
                          value: 'demote',
                          child: Text('Demote to member'),
                        ),
                      if (role != 'owner')
                        const PopupMenuItem(
                          value: 'remove',
                          child: Text(
                            'Remove',
                            style: TextStyle(color: Colors.red),
                          ),
                        ),
                    ],
                  ),
                );
              },
            ),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  final Map<String, String> _rolesCache = {};
  String _roleFor(String pid) => _rolesCache[pid] ?? 'member';

  Future<List<String>> _memberRoles() async {
    try {
      final svc = ref.read(rustServiceProvider);
      for (final m in _members) {
        _rolesCache[m] = svc.groupRole(widget.groupId, m);
      }
    } catch (e) {
      final _ = e;
    }
    return _members;
  }

  Future<void> _memberAction(String pid, String action) async {
    final svc = ref.read(rustServiceProvider);
    try {
      if (action == 'promote') {
        await svc.promoteToAdmin(widget.groupId, pid);
        if (mounted) {
          ScaffoldMessenger.of(
            context,
          ).showSnackBar(const SnackBar(content: Text('Promoted to admin')));
        }
      } else if (action == 'demote') {
        await svc.demoteToMember(widget.groupId, pid);
        if (mounted) {
          ScaffoldMessenger.of(
            context,
          ).showSnackBar(const SnackBar(content: Text('Demoted to member')));
        }
      } else if (action == 'remove') {
        await svc.removeMemberFromGroup(widget.groupId, pid);
        setState(() => _members = _members.where((m) => m != pid).toList());
        if (mounted) {
          ScaffoldMessenger.of(
            context,
          ).showSnackBar(const SnackBar(content: Text('Member removed')));
        }
        return;
      }
      setState(() => _rolesCache[pid] = svc.groupRole(widget.groupId, pid));
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('$action failed: $e')));
      }
    }
  }

  Future<void> _shareInvite() async {
    try {
      final link = ref
          .read(rustServiceProvider)
          .buildGroupInviteLink(widget.groupId);
      if (link.isEmpty) throw Exception('Group not found');
      await Clipboard.setData(ClipboardData(text: link));
      await SharePlus.instance.share(
        ShareParams(text: link, subject: 'Join ${widget.groupName} on Ghost'),
      );
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Invite link copied & shared')),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Invite failed: $e')));
      }
    }
  }
}
