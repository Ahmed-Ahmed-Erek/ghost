// ignore_for_file: curly_braces_in_flow_control_structures
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'dart:async';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:image_picker/image_picker.dart';
import 'package:video_player/video_player.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust;
import 'package:ghost_sovereign/src/rust/api/stories.dart' as rust_stories;

// ---------------------------------------------------------------------------
// Models & helpers
// ---------------------------------------------------------------------------

enum StoryPrivacy { contacts, closeFriends, custom }

extension StoryPrivacyX on StoryPrivacy {
  String get label {
    switch (this) {
      case StoryPrivacy.contacts:
        return 'Contacts only';
      case StoryPrivacy.closeFriends:
        return 'Close friends';
      case StoryPrivacy.custom:
        return 'Custom list';
    }
  }

  String get apiValue {
    switch (this) {
      case StoryPrivacy.contacts:
        return 'contacts';
      case StoryPrivacy.closeFriends:
        return 'close_friends';
      case StoryPrivacy.custom:
        return 'custom';
    }
  }

  IconData get icon {
    switch (this) {
      case StoryPrivacy.contacts:
        return Icons.contacts;
      case StoryPrivacy.closeFriends:
        return Icons.favorite;
      case StoryPrivacy.custom:
        return Icons.people_alt;
    }
  }
}

class StoryEntry {
  final String storyId;
  final String creatorId;
  final String mediaType; // text | image | video
  final String? caption;
  final int createdAt;
  final int expiresAt;
  final String privacy;
  final String viewersJson;
  const StoryEntry({
    required this.storyId,
    required this.creatorId,
    required this.mediaType,
    required this.caption,
    required this.createdAt,
    required this.expiresAt,
    this.privacy = 'contacts',
    this.viewersJson = '[]',
  });

  Duration get remaining =>
      DateTime.fromMillisecondsSinceEpoch(expiresAt).difference(DateTime.now());
  bool get isExpired => remaining.isNegative;
  bool get isImage => mediaType == 'image';
  bool get isVideo => mediaType == 'video';
  bool get isText => mediaType == 'text';
}

class ViewerRecord {
  final String viewerId;
  final int viewedAt;
  const ViewerRecord(this.viewerId, this.viewedAt);
}

// Riverpod: muted creators set (durable via in-memory + attempt Rust)
final mutedCreatorsProvider = StateProvider<Set<String>>((ref) => <String>{});

// Riverpod: current privacy selection
final storyPrivacyProvider = StateProvider<StoryPrivacy>(
  (ref) => StoryPrivacy.contacts,
);

// ---------------------------------------------------------------------------
// Main Screen
// ---------------------------------------------------------------------------

class StoriesScreen extends ConsumerStatefulWidget {
  const StoriesScreen({super.key});
  @override
  ConsumerState<StoriesScreen> createState() => _StoriesScreenState();
}

class _StoriesScreenState extends ConsumerState<StoriesScreen>
    with WidgetsBindingObserver {
  List<StoryEntry> _stories = [];
  // storyId -> viewers list (local cache; hydrated from viewers_json when available)
  final Map<String, List<ViewerRecord>> _viewers = {};
  // storyId -> cached image bytes for preview (since encrypted_payload is opaque)
  final Map<String, Uint8List> _imageCache = {};
  // P0: storyId -> local video file path (video_player). Never hold full video bytes in memory.
  final Map<String, String> _videoPaths = {};
  // muted creators local mirror
  final Set<String> _mutedLocal = {};
  Timer? _expiryTimer;
  Timer? _countdownTimer;
  bool _loading = true;
  String? _myUserId;
  final ImagePicker _picker = ImagePicker();
  final Map<String, String> _contactNames = {};

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    unawaited(_load());
    _startTimers();
    unawaited(_loadMyId());
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _expiryTimer?.cancel();
    _countdownTimer?.cancel();
    super.dispose();
  }

  Future<void> _loadMyId() async {
    try {
      final p = await rust.loadLocalProfile();
      _myUserId = p?.userId;
    } catch (e) {
      final _ = e;
    }
  }

  List<int> _randomNonce() {
    final r = Random.secure();
    return List<int>.generate(24, (_) => r.nextInt(256));
  }

  Future<void> _load() async {
    setState(() => _loading = true);
    try {
      // My stories (stable) + peer feed (previously dead code path).
      // Merge by storyId so own + contacts' 24h stories both render.
      final rawMine = await rust_stories.getMyStories();
      final mine = rawMine
          .map((s) {
            final caption = s.$4;
            return StoryEntry(
              storyId: s.$1,
              creatorId: s.$2,
              mediaType: s.$3,
              caption: caption,
              createdAt: s.$5.toInt(),
              expiresAt: s.$6.toInt(),
            );
          })
          .where((s) => !s.isExpired)
          .toList();
      final all = <StoryEntry>[...mine];
      final seen = all.map((s) => s.storyId).toSet();
      try {
        final rawAll = await rust_stories.getAllStories();
        for (final s in rawAll) {
          if (seen.contains(s.$1)) continue;
          final entry = StoryEntry(
            storyId: s.$1,
            creatorId: s.$2,
            mediaType: s.$3,
            caption: s.$4,
            createdAt: s.$5.toInt(),
            expiresAt: s.$6.toInt(),
            privacy: s.$7,
            viewersJson: s.$8,
          );
          if (!entry.isExpired) {
            all.add(entry);
            seen.add(entry.storyId);
          }
        }
      } catch (_) {
        // Peer feed optional — own stories still render.
      }
      // Merge local muted state
      _mutedLocal.addAll(ref.read(mutedCreatorsProvider));
      try {
        final muted = await rust_stories.getMutedStoryCreatorsApi();
        _mutedLocal.addAll(muted);
      } catch (e) {
        final _ = e;
      }
      if (mounted) {
        setState(() {
          _stories = all;
          _loading = false;
        });
      }
    } catch (e) {
      if (mounted) {
        setState(() => _loading = false);
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Load failed: $e')));
      }
    }
  }

  // Viewers JSON parsing is handled durably via Rust story_viewers table; local parsing kept for future hydration

  void _startTimers() {
    _expiryTimer?.cancel();
    _expiryTimer = Timer.periodic(const Duration(seconds: 60), (_) async {
      try {
        await rust.sweepExpiredMessages();
        await _load();
      } catch (e) {
        final _ = e;
      }
    });
    _countdownTimer?.cancel();
    _countdownTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted) setState(() {});
    });
  }

  Future<void> _sweepAndReload() async {
    try {
      await rust.sweepExpiredMessages();
      await _load();
    } catch (error) {
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Story cleanup failed: $error')));
      }
    }
  }

  // -------------------------------------------------------------------------
  // Grouping
  // -------------------------------------------------------------------------
  Map<String, List<StoryEntry>> get _groupedByCreator {
    final map = <String, List<StoryEntry>>{};
    for (final s in _stories) {
      map.putIfAbsent(s.creatorId, () => []).add(s);
    }
    // Sort each group's stories by createdAt asc (oldest first for progress)
    for (final k in map.keys) {
      map[k]!.sort((a, b) => a.createdAt.compareTo(b.createdAt));
    }
    return map;
  }

  List<StoryEntry> get _myStories {
    final me = _myUserId;
    if (me == null) return [];
    return _stories.where((s) => s.creatorId == me).toList();
  }

  List<MapEntry<String, List<StoryEntry>>> get _otherGroups {
    final me = _myUserId;
    final grouped = _groupedByCreator.entries
        .where((e) => e.key != me)
        .toList();
    // Muted at bottom
    grouped.sort((a, b) {
      final aMuted = _mutedLocal.contains(a.key);
      final bMuted = _mutedLocal.contains(b.key);
      if (aMuted && !bMuted) return 1;
      if (!aMuted && bMuted) return -1;
      // most recent story first
      final aLast = a.value
          .map((e) => e.createdAt)
          .reduce((x, y) => x > y ? x : y);
      final bLast = b.value
          .map((e) => e.createdAt)
          .reduce((x, y) => x > y ? x : y);
      return bLast.compareTo(aLast);
    });
    return grouped;
  }

  String _displayNameFor(String creatorId) {
    if (_myUserId != null && creatorId == _myUserId) return 'My stories';
    return _contactNames[creatorId] ??
        (creatorId.length > 12 ? '${creatorId.substring(0, 8)}…' : creatorId);
  }

  // -------------------------------------------------------------------------
  // Create story
  // -------------------------------------------------------------------------
  Future<void> _showCreateSheet() async {
    final theme = Theme.of(context);
    await showModalBottomSheet(
      context: context,
      backgroundColor: theme.cardTheme.color,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SizedBox(height: 8),
            Container(
              width: 40,
              height: 4,
              decoration: BoxDecoration(
                color: Colors.white24,
                borderRadius: BorderRadius.circular(8),
              ),
            ),
            const SizedBox(height: 16),
            const Text(
              'Create story • 24h • encrypted at rest',
              style: TextStyle(fontWeight: FontWeight.bold),
            ),
            const SizedBox(height: 16),
            ListTile(
              leading: Container(
                padding: const EdgeInsets.all(8),
                decoration: BoxDecoration(
                  color: const Color(0xFF00E5FF).withValues(alpha: 0.15),
                  borderRadius: BorderRadius.circular(12),
                ),
                child: const Icon(Icons.camera_alt, color: Color(0xFF00E5FF)),
              ),
              title: const Text('Camera'),
              subtitle: const Text('Capture photo or video'),
              onTap: () {
                Navigator.pop(ctx);
                _captureStory(ImageSource.camera);
              },
            ),
            ListTile(
              leading: Container(
                padding: const EdgeInsets.all(8),
                decoration: BoxDecoration(
                  color: Colors.purple.withValues(alpha: 0.15),
                  borderRadius: BorderRadius.circular(12),
                ),
                child: const Icon(
                  Icons.collections,
                  color: Colors.purpleAccent,
                ),
              ),
              title: const Text('Gallery'),
              subtitle: const Text(' Pick image / video'),
              onTap: () {
                Navigator.pop(ctx);
                _captureStory(ImageSource.gallery);
              },
            ),
            ListTile(
              leading: Container(
                padding: const EdgeInsets.all(8),
                decoration: BoxDecoration(
                  color: Colors.orange.withValues(alpha: 0.15),
                  borderRadius: BorderRadius.circular(12),
                ),
                child: const Icon(
                  Icons.text_fields,
                  color: Colors.orangeAccent,
                ),
              ),
              title: const Text('Text story'),
              subtitle: const Text('Share a text update'),
              onTap: () {
                Navigator.pop(ctx);
                _createTextStory();
              },
            ),
            const SizedBox(height: 12),
          ],
        ),
      ),
    );
  }

  Future<void> _captureStory(ImageSource source) async {
    try {
      final XFile? picked = await _picker.pickImage(
        source: source,
        imageQuality: 85,
      );
      if (picked == null) {
        // Try video fallback if image picker cancelled? Try pickVideo
        final XFile? vid = await _picker.pickVideo(source: source);
        if (vid != null) {
          await _confirmAndCreate(mediaType: 'video', file: File(vid.path));
        }
        return;
      }
      // Detect if user actually picked video via gallery's video option not available via pickImage; we check extension
      final ext = picked.path.split('.').last.toLowerCase();
      final isVideo = ['mp4', 'mov', 'avi', 'mkv', 'webm'].contains(ext);
      await _confirmAndCreate(
        mediaType: isVideo ? 'video' : 'image',
        file: File(picked.path),
      );
    } catch (e) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Capture failed: $e')));
    }
  }

  Future<void> _createTextStory() async {
    final captionCtrl = TextEditingController();
    final privacy = ref.read(storyPrivacyProvider);
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => _CaptionDialog(
        controller: captionCtrl,
        initialPrivacy: privacy,
        isTextStory: true,
        onPrivacyChanged: (p) =>
            ref.read(storyPrivacyProvider.notifier).state = p,
      ),
    );
    if (!mounted) return;
    if (confirmed != true) return;
    final caption = captionCtrl.text.trim();
    if (caption.isEmpty) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(const SnackBar(content: Text('Text cannot be empty')));
      return;
    }
    final nonce = _randomNonce();
    final payload = caption
        .codeUnits; // Rust seals the payload with XChaCha20-Poly1305 before storage.
    try {
      final sid = await rust_stories.createStoryWithPrivacyApi(
        mediaType: 'text',
        encryptedPayload: payload,
        nonce: nonce,
        caption: caption,
        privacy: privacy.apiValue,
      );
      if (mounted)
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('Story created • $sid • encrypted at rest')),
        );
      await _load();
    } catch (e) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Create failed: $e')));
    }
  }

  Future<void> _confirmAndCreate({
    required String mediaType,
    required File file,
  }) async {
    // Stability: stat BEFORE reading — a huge pick must be rejected without
    // loading it into RAM (OOM vector on mobile).
    try {
      final len = await file.length();
      if (len > 50 * 1024 * 1024) {
        if (mounted)
          ScaffoldMessenger.of(context).showSnackBar(
            const SnackBar(content: Text('File too large (max 50MB)')),
          );
        return;
      }
      if (len == 0) {
        if (mounted)
          ScaffoldMessenger.of(
            context,
          ).showSnackBar(const SnackBar(content: Text('File is empty')));
        return;
      }
    } catch (e) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Cannot read file: $e')));
      return;
    }
    final captionCtrl = TextEditingController();
    final bytes = await file.readAsBytes();
    if (!mounted) return;
    final previewBytes = bytes.length > 5 * 1024 * 1024
        ? bytes.sublist(0, 5 * 1024 * 1024)
        : bytes;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => _CaptionDialog(
        controller: captionCtrl,
        initialPrivacy: ref.read(storyPrivacyProvider),
        isTextStory: false,
        preview: previewBytes,
        mediaType: mediaType,
        onPrivacyChanged: (p) =>
            ref.read(storyPrivacyProvider.notifier).state = p,
      ),
    );
    if (confirmed != true) return;
    final caption = captionCtrl.text.trim().isEmpty
        ? null
        : captionCtrl.text.trim();
    final nonce = _randomNonce();
    // Rust seals the payload with XChaCha20-Poly1305. Size was validated above.
    try {
      final sid = await rust_stories.createStoryWithPrivacyApi(
        mediaType: mediaType,
        encryptedPayload: bytes,
        nonce: nonce,
        caption: caption,
        privacy: ref.read(storyPrivacyProvider).apiValue,
      );
      if (mediaType == 'video') {
        // P0: keep file path for playback; avoid caching full video bytes in RAM.
        _videoPaths[sid] = file.path;
      } else {
        _imageCache[sid] = bytes;
      }
      if (mounted)
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              '${mediaType.capitalize()} story created • encrypted at rest • 24h',
            ),
          ),
        );
      await _load();
    } catch (e) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Upload failed: $e')));
    }
  }

  // -------------------------------------------------------------------------
  // Viewers, delete, mute, reply
  // -------------------------------------------------------------------------
  void _openStoryViewer(List<StoryEntry> group, int initialIndex) {
    final creatorId = group.first.creatorId;
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => StoryViewerPage(
          stories: group,
          initialIndex: initialIndex,
          myUserId: _myUserId,
          imageCache: _imageCache,
          videoPaths: _videoPaths,
          viewers: _viewers,
          onViewed: (storyId) => _markViewed(storyId),
          onReply: (storyId, text) => _replyToStory(storyId, text),
          onDelete: (storyId) => _deleteStory(storyId),
          onMuteToggle: () => _toggleMute(creatorId),
          isMuted: _mutedLocal.contains(creatorId),
        ),
      ),
    );
  }

  Future<void> _markViewed(String storyId) async {
    // Dart-side: idempotent viewer marking with timestamp; Rust hardened path mirrors this via story_viewers table
    final me = _myUserId ?? 'me';
    final list = _viewers.putIfAbsent(storyId, () => []);
    if (!list.any((v) => v.viewerId == me)) {
      list.add(ViewerRecord(me, DateTime.now().millisecondsSinceEpoch));
    }
    try {
      await rust_stories.markStoryViewedApi(storyId: storyId);
    } catch (_) {
      // Keep the local marker for immediate UX; Rust remains authoritative.
    }
    if (mounted) setState(() {});
  }

  Future<void> _replyToStory(String storyId, String text) async {
    if (text.trim().isEmpty) return;
    StoryEntry? story;
    try {
      story = _stories.firstWhere((s) => s.storyId == storyId);
    } catch (_) {
      story = null;
    }
    final creatorId = story?.creatorId;
    if (creatorId == null) return;
    try {
      // Create 1:1 E2EE message with story reference (surpasses WhatsApp: reply retains story context even after expiry via story_replies table)
      final msg = '↳ Reply to story ${storyId.substring(0, 8)}: $text';
      await rust.sendPrivateMessage(peerId: creatorId, text: msg);
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(const SnackBar(content: Text('Reply sent • E2EE')));
    } catch (e) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Reply failed: $e')));
    }
  }

  Future<void> _deleteStory(String storyId) async {
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Delete story?'),
        content: const Text(
          'This will remove the story for everyone. This cannot be undone.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(AppLocalizations.of(context)!.cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (confirm != true) return;
    try {
      await rust_stories.deleteStoryApi(storyId: storyId);
      // Durable Rust deletion cascades viewers/replies; local purge is for instant UX.
      _stories.removeWhere((s) => s.storyId == storyId);
      _viewers.remove(storyId);
      _imageCache.remove(storyId);
      _videoPaths.remove(storyId);
      if (mounted) {
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(const SnackBar(content: Text('Story deleted')));
        setState(() {});
      }
      await _load();
    } catch (e) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Delete failed: $e')));
    }
  }

  Future<void> _toggleMute(String creatorId) async {
    final isMuted = _mutedLocal.contains(creatorId);
    if (creatorId == _myUserId) return;
    try {
      if (isMuted) {
        _mutedLocal.remove(creatorId);
        ref.read(mutedCreatorsProvider.notifier).state = Set.from(_mutedLocal);
      } else {
        _mutedLocal.add(creatorId);
        ref.read(mutedCreatorsProvider.notifier).state = Set.from(_mutedLocal);
      }
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              isMuted
                  ? 'Unmuted stories'
                  : 'Muted stories from ${_displayNameFor(creatorId)}',
            ),
          ),
        );
        setState(() {});
      }
    } catch (e) {
      if (mounted)
        ScaffoldMessenger.of(
          context,
        ).showSnackBar(SnackBar(content: Text('Mute failed: $e')));
    }
  }

  Future<void> _showViewersSheet(String storyId) async {
    final List<ViewerRecord> viewers = _viewers[storyId] ?? [];
    final theme = Theme.of(context);
    await showModalBottomSheet(
      context: context,
      backgroundColor: theme.cardTheme.color,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SizedBox(height: 8),
            Container(
              width: 40,
              height: 4,
              decoration: BoxDecoration(
                color: Colors.white24,
                borderRadius: BorderRadius.circular(8),
              ),
            ),
            const SizedBox(height: 12),
            Text(
              'Viewers • ${viewers.length}',
              style: const TextStyle(fontWeight: FontWeight.bold),
            ),
            const SizedBox(height: 8),
            if (viewers.isEmpty)
              const Padding(
                padding: EdgeInsets.all(24),
                child: Text(
                  'No viewers yet • restricted by privacy settings',
                  style: TextStyle(color: Colors.white54),
                ),
              )
            else
              Flexible(
                child: ListView.builder(
                  shrinkWrap: true,
                  itemCount: viewers.length,
                  itemBuilder: (_, i) {
                    final v = viewers[i];
                    final dt = DateTime.fromMillisecondsSinceEpoch(v.viewedAt);
                    final when =
                        '${dt.hour.toString().padLeft(2, '0')}:${dt.minute.toString().padLeft(2, '0')} • ${dt.day}/${dt.month}';
                    return ListTile(
                      leading: CircleAvatar(
                        child: Text(
                          v.viewerId.length > 2
                              ? v.viewerId.substring(0, 2).toUpperCase()
                              : '?',
                        ),
                      ),
                      title: Text(_displayNameFor(v.viewerId)),
                      subtitle: Text(when),
                      trailing: const Icon(
                        Icons.visibility,
                        size: 16,
                        color: Colors.white54,
                      ),
                    );
                  },
                ),
              ),
            const SizedBox(height: 12),
          ],
        ),
      ),
    );
  }

  // -------------------------------------------------------------------------
  // Build
  // -------------------------------------------------------------------------
  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final isDark = theme.brightness == Brightness.dark;
    final bg = theme.scaffoldBackgroundColor;
    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        title: Row(
          children: [
            const Text(
              'Stories',
              style: TextStyle(fontWeight: FontWeight.bold),
            ),
            const SizedBox(width: 8),
            Container(
              padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
              decoration: BoxDecoration(
                color: const Color(0xFF00E5FF).withValues(alpha: 0.15),
                borderRadius: BorderRadius.circular(8),
              ),
              child: const Text(
                '24h • encrypted at rest • viewers',
                style: TextStyle(
                  fontSize: 10,
                  color: Color(0xFF00E5FF),
                  fontWeight: FontWeight.bold,
                ),
              ),
            ),
          ],
        ),
        actions: [
          IconButton(
            icon: const Icon(Icons.refresh),
            onPressed: _load,
            tooltip: 'Refresh',
          ),
          PopupMenuButton<String>(
            onSelected: (v) {
              if (v == 'sweep') unawaited(_sweepAndReload());
            },
            itemBuilder: (_) => [
              PopupMenuItem(
                value: 'sweep',
                child: Text(AppLocalizations.of(context)!.sweepExpired),
              ),
            ],
          ),
        ],
      ),
      body: _loading
          ? const Center(
              child: CircularProgressIndicator(color: Color(0xFF00E5FF)),
            )
          : RefreshIndicator(
              color: const Color(0xFF00E5FF),
              onRefresh: _load,
              child: CustomScrollView(
                slivers: [
                  // My stories horizontal
                  SliverToBoxAdapter(
                    child: _buildMyStoriesSection(theme, isDark),
                  ),
                  // Privacy hint
                  SliverToBoxAdapter(
                    child: Padding(
                      padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
                      child: Row(
                        children: [
                          const Icon(
                            Icons.lock,
                            size: 12,
                            color: Colors.white38,
                          ),
                          const SizedBox(width: 6),
                          const Text(
                            'Encrypted at rest • visible to selected audience only',
                            style: TextStyle(
                              fontSize: 11,
                              color: Colors.white38,
                            ),
                          ),
                          const Spacer(),
                          Consumer(
                            builder: (ctx, ref, _) {
                              final p = ref.watch(storyPrivacyProvider);
                              return Container(
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 8,
                                  vertical: 4,
                                ),
                                decoration: BoxDecoration(
                                  color: Colors.white10,
                                  borderRadius: BorderRadius.circular(20),
                                ),
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Icon(
                                      p.icon,
                                      size: 12,
                                      color: const Color(0xFF00E5FF),
                                    ),
                                    const SizedBox(width: 4),
                                    Text(
                                      p.label,
                                      style: const TextStyle(
                                        fontSize: 11,
                                        color: Color(0xFF00E5FF),
                                      ),
                                    ),
                                  ],
                                ),
                              );
                            },
                          ),
                        ],
                      ),
                    ),
                  ),
                  // Recent updates
                  SliverToBoxAdapter(
                    child: Padding(
                      padding: const EdgeInsets.fromLTRB(16, 16, 16, 8),
                      child: Text(
                        'Recent updates',
                        style: TextStyle(
                          fontWeight: FontWeight.bold,
                          color: isDark ? Colors.white : Colors.black,
                        ),
                      ),
                    ),
                  ),
                  if (_otherGroups.isEmpty)
                    SliverToBoxAdapter(
                      child: Padding(
                        padding: const EdgeInsets.all(24),
                        child: Center(
                          child: Column(
                            children: [
                              Icon(
                                Icons.auto_awesome,
                                size: 48,
                                color: Colors.white24,
                              ),
                              const SizedBox(height: 12),
                              const Text(
                                'No stories yet',
                                style: TextStyle(color: Colors.white54),
                              ),
                              const SizedBox(height: 4),
                              const Text(
                                '24h ephemeral • privacy-controlled audience\nCreate your first story to share with selected audience',
                                textAlign: TextAlign.center,
                                style: TextStyle(
                                  fontSize: 12,
                                  color: Colors.white38,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    )
                  else
                    ..._otherGroups.map(
                      (entry) => SliverToBoxAdapter(
                        child: _buildCreatorGroupTile(
                          entry.key,
                          entry.value,
                          isDark,
                        ),
                      ),
                    ),
                  // Muted section
                  if (_mutedLocal.isNotEmpty)
                    SliverToBoxAdapter(
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(16, 16, 16, 4),
                        child: Row(
                          children: [
                            const Icon(
                              Icons.volume_off,
                              size: 14,
                              color: Colors.white38,
                            ),
                            const SizedBox(width: 6),
                            Text(
                              'Muted • ${_mutedLocal.length}',
                              style: const TextStyle(
                                fontSize: 12,
                                color: Colors.white38,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  const SliverToBoxAdapter(child: SizedBox(height: 80)),
                ],
              ),
            ),
      floatingActionButton: FloatingActionButton.extended(
        backgroundColor: const Color(0xFF00E5FF),
        foregroundColor: Colors.black,
        onPressed: _showCreateSheet,
        icon: const Icon(Icons.add),
        label: const Text(
          'New story',
          style: TextStyle(fontWeight: FontWeight.bold),
        ),
      ),
    );
  }

  Widget _buildMyStoriesSection(ThemeData theme, bool isDark) {
    final my = _myStories;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(
          height: 112,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
            separatorBuilder: (_, __) => const SizedBox(width: 12),
            itemCount: my.length + 1,
            itemBuilder: (_, i) {
              if (i == 0) {
                return _addStoryTile(isDark);
              }
              final s = my[i - 1];
              final left = s.remaining;
              final viewers = _viewers[s.storyId]?.length ?? 0;
              final expLabel = left.inHours > 0
                  ? '${left.inHours}h ${left.inMinutes % 60}m left'
                  : '${left.inMinutes % 60}m left';
              return GestureDetector(
                onTap: () => _openStoryViewer(my, i - 1),
                onLongPress: () => _showMyStoryActions(s),
                child: Column(
                  children: [
                    Stack(
                      children: [
                        Container(
                          width: 68,
                          height: 68,
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            border: Border.all(
                              color: const Color(0xFF00E5FF),
                              width: 3,
                            ),
                            color: isDark
                                ? const Color(0xFF121212)
                                : Colors.white,
                          ),
                          child: Center(
                            child: s.isImage
                                ? const Icon(
                                    Icons.image,
                                    color: Color(0xFF00E5FF),
                                  )
                                : s.isVideo
                                ? const Icon(
                                    Icons.videocam,
                                    color: Colors.purpleAccent,
                                  )
                                : const Icon(
                                    Icons.text_fields,
                                    color: Colors.orangeAccent,
                                  ),
                          ),
                        ),
                        Positioned(
                          bottom: 0,
                          right: 0,
                          child: Container(
                            padding: const EdgeInsets.all(2),
                            decoration: const BoxDecoration(
                              color: Colors.black,
                              shape: BoxShape.circle,
                            ),
                            child: const Icon(
                              Icons.check_circle,
                              size: 14,
                              color: Color(0xFF00E5FF),
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 6),
                    SizedBox(
                      width: 72,
                      child: Column(
                        children: [
                          Text(
                            'My story',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 11,
                              color: isDark ? Colors.white : Colors.black,
                            ),
                          ),
                          Text(
                            expLabel,
                            maxLines: 1,
                            style: const TextStyle(
                              fontSize: 9,
                              color: Colors.white54,
                            ),
                          ),
                          Text(
                            '👁 $viewers',
                            style: const TextStyle(
                              fontSize: 9,
                              color: Color(0xFF00E5FF),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              );
            },
          ),
        ),
        if (my.isNotEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: Column(
              children: my.map((s) {
                final left = s.remaining;
                final exp = '${left.inHours}h ${left.inMinutes % 60}m';
                final viewers = _viewers[s.storyId]?.length ?? 0;
                return Card(
                  color: isDark ? const Color(0xFF121212) : Colors.white,
                  margin: const EdgeInsets.only(bottom: 8),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(16),
                  ),
                  child: ListTile(
                    leading: CircleAvatar(
                      backgroundColor: const Color(
                        0xFF00E5FF,
                      ).withValues(alpha: 0.15),
                      child: Icon(
                        s.isImage
                            ? Icons.image
                            : s.isVideo
                            ? Icons.videocam
                            : Icons.text_fields,
                        color: const Color(0xFF00E5FF),
                      ),
                    ),
                    title: Text(
                      s.caption ?? 'Story',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(
                        fontSize: 13,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    subtitle: Text(
                      'expires in $exp • 👁 $viewers • ${s.privacy}',
                      style: const TextStyle(
                        fontSize: 11,
                        color: Colors.white54,
                      ),
                    ),
                    trailing: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        IconButton(
                          icon: const Icon(Icons.visibility, size: 18),
                          onPressed: () => _showViewersSheet(s.storyId),
                          tooltip: 'Viewers',
                        ),
                        IconButton(
                          icon: const Icon(
                            Icons.delete_outline,
                            size: 18,
                            color: Colors.redAccent,
                          ),
                          onPressed: () => _deleteStory(s.storyId),
                          tooltip: 'Delete',
                        ),
                      ],
                    ),
                    onTap: () {
                      final idx = my.indexOf(s);
                      _openStoryViewer(my, idx);
                    },
                  ),
                );
              }).toList(),
            ),
          ),
      ],
    );
  }

  Widget _addStoryTile(bool isDark) {
    return GestureDetector(
      onTap: _showCreateSheet,
      child: Column(
        children: [
          Stack(
            children: [
              Container(
                width: 68,
                height: 68,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: isDark
                      ? Colors.white10
                      : Colors.black.withValues(alpha: 0.05),
                  border: Border.all(color: Colors.white24, width: 2),
                ),
                child: const Icon(
                  Icons.add,
                  color: Color(0xFF00E5FF),
                  size: 28,
                ),
              ),
              Positioned(
                bottom: 0,
                right: 0,
                child: Container(
                  decoration: const BoxDecoration(
                    color: Color(0xFF00E5FF),
                    shape: BoxShape.circle,
                  ),
                  padding: const EdgeInsets.all(3),
                  child: const Icon(Icons.add, size: 12, color: Colors.black),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          SizedBox(
            width: 72,
            child: Text(
              'Add story',
              textAlign: TextAlign.center,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(
                fontSize: 11,
                color: isDark ? Colors.white : Colors.black,
              ),
            ),
          ),
          const Text(
            'tap to create',
            style: TextStyle(fontSize: 9, color: Colors.white38),
          ),
        ],
      ),
    );
  }

  Widget _buildCreatorGroupTile(
    String creatorId,
    List<StoryEntry> stories,
    bool isDark,
  ) {
    final isMuted = _mutedLocal.contains(creatorId);
    final total = stories.length;
    final unviewed = stories.where((s) {
      final v = _viewers[s.storyId] ?? [];
      final me = _myUserId ?? 'me';
      return !v.any((e) => e.viewerId == me);
    }).length;
    final hasUnviewed = unviewed > 0;
    final last = stories.last;
    final left = last.remaining;
    final viewersTotal = stories.fold<int>(
      0,
      (acc, s) => acc + (_viewers[s.storyId]?.length ?? 0),
    );
    final opacity = isMuted ? 0.45 : 1.0;
    return Opacity(
      opacity: opacity,
      child: Card(
        color: isDark ? const Color(0xFF121212) : Colors.white,
        margin: const EdgeInsets.symmetric(horizontal: 16, vertical: 6),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(16)),
        child: ListTile(
          contentPadding: const EdgeInsets.symmetric(
            horizontal: 12,
            vertical: 6,
          ),
          leading: Stack(
            children: [
              Container(
                width: 52,
                height: 52,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  border: Border.all(
                    color: hasUnviewed
                        ? const Color(0xFF00E5FF)
                        : Colors.white24,
                    width: 2.5,
                  ),
                  color: Colors.white10,
                ),
                child: Center(
                  child: Text(
                    _displayNameFor(creatorId).isNotEmpty
                        ? _displayNameFor(creatorId)[0].toUpperCase()
                        : '?',
                    style: const TextStyle(
                      fontWeight: FontWeight.bold,
                      color: Color(0xFF00E5FF),
                    ),
                  ),
                ),
              ),
              if (total > 1)
                Positioned(
                  bottom: -2,
                  right: -2,
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 5,
                      vertical: 2,
                    ),
                    decoration: BoxDecoration(
                      color: const Color(0xFF00E5FF),
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: Text(
                      '$total',
                      style: const TextStyle(
                        fontSize: 10,
                        color: Colors.black,
                        fontWeight: FontWeight.bold,
                      ),
                    ),
                  ),
                ),
              if (hasUnviewed)
                Positioned(
                  top: -2,
                  right: -2,
                  child: Container(
                    width: 12,
                    height: 12,
                    decoration: BoxDecoration(
                      color: Colors.greenAccent,
                      shape: BoxShape.circle,
                      border: Border.all(color: Colors.black, width: 1.5),
                    ),
                  ),
                ),
            ],
          ),
          title: Row(
            children: [
              Expanded(
                child: Text(
                  _displayNameFor(creatorId),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: 14,
                    fontWeight: FontWeight.w600,
                    color: isMuted ? Colors.white54 : null,
                  ),
                ),
              ),
              if (isMuted)
                const Icon(Icons.volume_off, size: 14, color: Colors.white38),
            ],
          ),
          subtitle: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                last.caption ??
                    (last.isImage
                        ? '📷 Photo'
                        : last.isVideo
                        ? '🎥 Video'
                        : 'Text story'),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontSize: 12, color: Colors.white70),
              ),
              const SizedBox(height: 2),
              Row(
                children: [
                  Container(
                    width: 80,
                    height: 4,
                    decoration: BoxDecoration(
                      color: Colors.white10,
                      borderRadius: BorderRadius.circular(4),
                    ),
                    child: FractionallySizedBox(
                      alignment: Alignment.centerLeft,
                      widthFactor: (left.inSeconds / (24 * 3600)).clamp(
                        0.05,
                        1.0,
                      ),
                      child: Container(
                        decoration: BoxDecoration(
                          color: hasUnviewed
                              ? const Color(0xFF00E5FF)
                              : Colors.white24,
                          borderRadius: BorderRadius.circular(4),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 6),
                  Text(
                    '${left.inHours}h ${left.inMinutes % 60}m left',
                    style: const TextStyle(fontSize: 10, color: Colors.white38),
                  ),
                  const SizedBox(width: 8),
                  const Icon(Icons.visibility, size: 12, color: Colors.white38),
                  const SizedBox(width: 2),
                  Text(
                    '$viewersTotal',
                    style: const TextStyle(fontSize: 10, color: Colors.white38),
                  ),
                ],
              ),
            ],
          ),
          trailing: PopupMenuButton<String>(
            onSelected: (v) {
              if (v == 'mute')
                _toggleMute(creatorId);
              else if (v == 'view')
                _openStoryViewer(stories, 0);
              else if (v == 'viewers' && creatorId == _myUserId)
                _showViewersSheet(last.storyId);
            },
            itemBuilder: (_) => [
              const PopupMenuItem(value: 'view', child: Text('View stories')),
              PopupMenuItem(
                value: 'mute',
                child: Text(isMuted ? 'Unmute' : 'Mute stories'),
              ),
              if (creatorId == _myUserId)
                const PopupMenuItem(value: 'viewers', child: Text('Viewers')),
            ],
          ),
          onTap: () => _openStoryViewer(stories, 0),
          onLongPress: () => _toggleMute(creatorId),
        ),
      ),
    );
  }

  void _showMyStoryActions(StoryEntry s) {
    showModalBottomSheet(
      context: context,
      builder: (ctx) => SafeArea(
        child: Wrap(
          children: [
            ListTile(
              leading: const Icon(Icons.visibility),
              title: Text('Viewers • ${_viewers[s.storyId]?.length ?? 0}'),
              onTap: () {
                Navigator.pop(ctx);
                _showViewersSheet(s.storyId);
              },
            ),
            ListTile(
              leading: const Icon(Icons.delete, color: Colors.redAccent),
              title: const Text(
                'Delete story',
                style: TextStyle(color: Colors.redAccent),
              ),
              onTap: () {
                Navigator.pop(ctx);
                _deleteStory(s.storyId);
              },
            ),
          ],
        ),
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// Caption / privacy dialog
// ---------------------------------------------------------------------------
class _CaptionDialog extends StatefulWidget {
  final TextEditingController controller;
  final StoryPrivacy initialPrivacy;
  final bool isTextStory;
  final Uint8List? preview;
  final String? mediaType;
  final ValueChanged<StoryPrivacy> onPrivacyChanged;
  const _CaptionDialog({
    required this.controller,
    required this.initialPrivacy,
    required this.isTextStory,
    this.preview,
    this.mediaType,
    required this.onPrivacyChanged,
  });
  @override
  State<_CaptionDialog> createState() => _CaptionDialogState();
}

class _CaptionDialogState extends State<_CaptionDialog> {
  late StoryPrivacy _privacy;
  @override
  void initState() {
    super.initState();
    _privacy = widget.initialPrivacy;
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      backgroundColor: const Color(0xFF121212),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
      title: Row(
        children: [
          Icon(
            widget.isTextStory ? Icons.text_fields : Icons.image,
            color: const Color(0xFF00E5FF),
          ),
          const SizedBox(width: 8),
          Text(
            widget.isTextStory
                ? 'Text story'
                : '${widget.mediaType ?? 'Media'} story',
            style: const TextStyle(color: Colors.white),
          ),
          const Spacer(),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
            decoration: BoxDecoration(
              color: const Color(0xFF00E5FF).withValues(alpha: 0.15),
              borderRadius: BorderRadius.circular(8),
            ),
            child: const Text(
              'encrypted at rest',
              style: TextStyle(
                fontSize: 10,
                color: Color(0xFF00E5FF),
                fontWeight: FontWeight.bold,
              ),
            ),
          ),
        ],
      ),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (widget.preview != null)
              ClipRRect(
                borderRadius: BorderRadius.circular(12),
                child: Image.memory(
                  widget.preview!,
                  height: 160,
                  width: double.infinity,
                  fit: BoxFit.cover,
                  errorBuilder: (_, __, ___) => Container(
                    height: 100,
                    color: Colors.white10,
                    child: const Icon(
                      Icons.broken_image,
                      color: Colors.white38,
                    ),
                  ),
                ),
              ),
            if (widget.preview != null) const SizedBox(height: 12),
            TextField(
              controller: widget.controller,
              maxLines: widget.isTextStory ? 4 : 2,
              maxLength: 280,
              style: const TextStyle(color: Colors.white),
              decoration: InputDecoration(
                hintText: widget.isTextStory
                    ? 'What\'s on your mind? • 24h'
                    : 'Add a caption… (optional)',
                hintStyle: const TextStyle(color: Colors.white38),
                filled: true,
                fillColor: Colors.white10,
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(12),
                  borderSide: BorderSide.none,
                ),
                counterStyle: const TextStyle(
                  color: Colors.white38,
                  fontSize: 10,
                ),
              ),
            ),
            const SizedBox(height: 12),
            const Text(
              'Audience',
              style: TextStyle(
                color: Colors.white70,
                fontSize: 12,
                fontWeight: FontWeight.bold,
              ),
            ),
            const SizedBox(height: 6),
            RadioGroup<StoryPrivacy>(
              groupValue: _privacy,
              onChanged: (value) {
                if (value != null) {
                  setState(() => _privacy = value);
                  widget.onPrivacyChanged(value);
                }
              },
              child: Column(
                children: StoryPrivacy.values
                    .map(
                      (privacy) => ListTile(
                        leading: Radio<StoryPrivacy>(value: privacy),
                        title: Row(
                          children: [
                            Icon(
                              privacy.icon,
                              size: 16,
                              color: const Color(0xFF00E5FF),
                            ),
                            const SizedBox(width: 6),
                            Text(
                              privacy.label,
                              style: const TextStyle(
                                color: Colors.white,
                                fontSize: 13,
                              ),
                            ),
                          ],
                        ),
                        subtitle: Text(
                          privacy == StoryPrivacy.contacts
                              ? 'All contacts'
                              : privacy == StoryPrivacy.closeFriends
                              ? 'Selected close friends only'
                              : 'Choose specific contacts',
                          style: const TextStyle(
                            color: Colors.white38,
                            fontSize: 11,
                          ),
                        ),
                      ),
                    )
                    .toList(),
              ),
            ),
            const SizedBox(height: 6),
            Container(
              padding: const EdgeInsets.all(8),
              decoration: BoxDecoration(
                color: Colors.white10,
                borderRadius: BorderRadius.circular(10),
              ),
              child: Row(
                children: [
                  const Icon(
                    Icons.info_outline,
                    size: 14,
                    color: Colors.white38,
                  ),
                  const SizedBox(width: 6),
                  const Expanded(
                    child: Text(
                      'Story expires in 24h • Tap viewer list to see who viewed • Long-press to mute',
                      style: TextStyle(fontSize: 10, color: Colors.white38),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context, false),
          child: Text(
            AppLocalizations.of(context)!.cancel,
            style: TextStyle(color: Colors.white70),
          ),
        ),
        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: const Color(0xFF00E5FF),
            foregroundColor: Colors.black,
          ),
          onPressed: () => Navigator.pop(context, true),
          child: const Text(
            'Share',
            style: TextStyle(fontWeight: FontWeight.bold),
          ),
        ),
      ],
    );
  }
}

// ---------------------------------------------------------------------------
// Story viewer (full-screen with progress, reply, viewers, delete/mute)
// ---------------------------------------------------------------------------
class StoryViewerPage extends StatefulWidget {
  final List<StoryEntry> stories;
  final int initialIndex;
  final String? myUserId;
  final Map<String, Uint8List> imageCache;
  final Map<String, String> videoPaths;
  final Map<String, List<ViewerRecord>> viewers;
  final ValueChanged<String> onViewed;
  final void Function(String, String) onReply;
  final ValueChanged<String> onDelete;
  final VoidCallback onMuteToggle;
  final bool isMuted;
  const StoryViewerPage({
    super.key,
    required this.stories,
    required this.initialIndex,
    required this.myUserId,
    required this.imageCache,
    this.videoPaths = const {},
    required this.viewers,
    required this.onViewed,
    required this.onReply,
    required this.onDelete,
    required this.onMuteToggle,
    required this.isMuted,
  });
  @override
  State<StoryViewerPage> createState() => _StoryViewerPageState();
}

class _StoryViewerPageState extends State<StoryViewerPage>
    with SingleTickerProviderStateMixin {
  late int _index;
  late AnimationController _progressController;
  final TextEditingController _replyCtrl = TextEditingController();
  Timer? _autoAdvance;
  @override
  void initState() {
    super.initState();
    _index = widget.initialIndex;
    _progressController = AnimationController(
      vsync: this,
      duration: const Duration(seconds: 5),
    );
    _startProgress();
    widget.onViewed(widget.stories[_index].storyId);
  }

  @override
  void dispose() {
    _progressController.dispose();
    _autoAdvance?.cancel();
    _replyCtrl.dispose();
    super.dispose();
  }

  void _startProgress() {
    _autoAdvance?.cancel();
    _progressController.forward(from: 0);
    _progressController.addStatusListener(_handleStatus);
    _autoAdvance = Timer(const Duration(seconds: 5), () {
      if (mounted) _next();
    });
  }

  void _handleStatus(AnimationStatus s) {
    if (s == AnimationStatus.completed && mounted) {}
  }

  void _next() {
    if (_index < widget.stories.length - 1) {
      setState(() => _index++);
      _restart();
      widget.onViewed(widget.stories[_index].storyId);
    } else {
      if (mounted) Navigator.pop(context);
    }
  }

  void _prev() {
    if (_index > 0) {
      setState(() => _index--);
      _restart();
      widget.onViewed(widget.stories[_index].storyId);
    }
  }

  void _restart() {
    _progressController.reset();
    _progressController.forward(from: 0);
    _autoAdvance?.cancel();
    _autoAdvance = Timer(const Duration(seconds: 5), () {
      if (mounted) _next();
    });
  }

  void _pause() {
    _progressController.stop();
    _autoAdvance?.cancel();
  }

  void _resume() {
    _progressController.forward();
    _autoAdvance = Timer(
      Duration(milliseconds: (5000 * (1 - _progressController.value)).toInt()),
      () {
        if (mounted) _next();
      },
    );
  }

  @override
  Widget build(BuildContext context) {
    final story = widget.stories[_index];
    final remaining = story.remaining;
    final expLabel = remaining.isNegative
        ? 'expired'
        : '${remaining.inHours}h ${remaining.inMinutes % 60}m left';
    final isMine = story.creatorId == widget.myUserId;
    final viewers = widget.viewers[story.storyId]?.length ?? 0;
    return Scaffold(
      backgroundColor: Colors.black,
      body: GestureDetector(
        onTapDown: (d) {
          final w = MediaQuery.of(context).size.width;
          if (d.globalPosition.dx < w / 3) {
            _prev();
          } else if (d.globalPosition.dx > w * 2 / 3) {
            _next();
          }
        },
        onLongPressStart: (_) => _pause(),
        onLongPressEnd: (_) => _resume(),
        child: Stack(
          children: [
            // Background media
            Positioned.fill(child: _buildMedia(story)),
            // Progress indicators
            SafeArea(
              child: Column(
                children: [
                  const SizedBox(height: 8),
                  Row(
                    children: List.generate(widget.stories.length, (i) {
                      if (i < _index) {
                        return Expanded(
                          child: Container(
                            margin: const EdgeInsets.symmetric(horizontal: 2),
                            height: 3,
                            decoration: BoxDecoration(
                              color: const Color(0xFF00E5FF),
                              borderRadius: BorderRadius.circular(2),
                            ),
                          ),
                        );
                      }
                      if (i == _index) {
                        return Expanded(
                          child: Container(
                            margin: const EdgeInsets.symmetric(horizontal: 2),
                            height: 3,
                            decoration: BoxDecoration(
                              color: Colors.white24,
                              borderRadius: BorderRadius.circular(2),
                            ),
                            child: AnimatedBuilder(
                              animation: _progressController,
                              builder: (_, __) => FractionallySizedBox(
                                alignment: Alignment.centerLeft,
                                widthFactor: _progressController.value,
                                child: Container(
                                  decoration: BoxDecoration(
                                    color: const Color(0xFF00E5FF),
                                    borderRadius: BorderRadius.circular(2),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        );
                      }
                      return Expanded(
                        child: Container(
                          margin: const EdgeInsets.symmetric(horizontal: 2),
                          height: 3,
                          decoration: BoxDecoration(
                            color: Colors.white24,
                            borderRadius: BorderRadius.circular(2),
                          ),
                        ),
                      );
                    }),
                  ),
                  const SizedBox(height: 8),
                  // Header
                  Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 12),
                    child: Row(
                      children: [
                        CircleAvatar(
                          backgroundColor: const Color(
                            0xFF00E5FF,
                          ).withValues(alpha: 0.2),
                          child: Text(
                            story.creatorId.isNotEmpty
                                ? story.creatorId[0].toUpperCase()
                                : '?',
                            style: const TextStyle(
                              color: Color(0xFF00E5FF),
                              fontWeight: FontWeight.bold,
                            ),
                          ),
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                story.creatorId == widget.myUserId
                                    ? 'My story'
                                    : story.creatorId.length > 16
                                    ? '${story.creatorId.substring(0, 8)}…'
                                    : story.creatorId,
                                style: const TextStyle(
                                  color: Colors.white,
                                  fontWeight: FontWeight.bold,
                                  fontSize: 13,
                                ),
                              ),
                              Row(
                                children: [
                                  const Icon(
                                    Icons.lock,
                                    size: 10,
                                    color: Colors.white54,
                                  ),
                                  const SizedBox(width: 4),
                                  Text(
                                    '$expLabel • ${story.privacy} • encrypted at rest',
                                    style: const TextStyle(
                                      color: Colors.white54,
                                      fontSize: 10,
                                    ),
                                  ),
                                ],
                              ),
                            ],
                          ),
                        ),
                        if (isMine)
                          IconButton(
                            icon: const Icon(
                              Icons.visibility,
                              color: Colors.white70,
                              size: 20,
                            ),
                            onPressed: () => _showViewers(story.storyId),
                          ),
                        PopupMenuButton<String>(
                          icon: const Icon(
                            Icons.more_vert,
                            color: Colors.white70,
                          ),
                          onSelected: (v) {
                            if (v == 'delete' && isMine) {
                              Navigator.pop(context);
                              widget.onDelete(story.storyId);
                            } else if (v == 'mute') {
                              widget.onMuteToggle();
                              ScaffoldMessenger.of(context).showSnackBar(
                                SnackBar(
                                  content: Text(
                                    widget.isMuted ? 'Unmuted' : 'Muted',
                                  ),
                                ),
                              );
                            } else if (v == 'viewers')
                              _showViewers(story.storyId);
                          },
                          itemBuilder: (_) => [
                            if (isMine)
                              const PopupMenuItem(
                                value: 'delete',
                                child: Text('Delete story'),
                              ),
                            PopupMenuItem(
                              value: 'mute',
                              child: Text(widget.isMuted ? 'Unmute' : 'Mute'),
                            ),
                            const PopupMenuItem(
                              value: 'viewers',
                              child: Text('Viewers'),
                            ),
                          ],
                        ),
                        IconButton(
                          icon: const Icon(Icons.close, color: Colors.white70),
                          onPressed: () => Navigator.pop(context),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
            // Bottom reply / viewers
            Positioned(
              bottom: 0,
              left: 0,
              right: 0,
              child: SafeArea(
                child: Container(
                  padding: const EdgeInsets.fromLTRB(12, 12, 12, 12),
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      colors: [
                        Colors.transparent,
                        Colors.black.withValues(alpha: 0.85),
                      ],
                    ),
                  ),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (isMine)
                        Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 12,
                            vertical: 8,
                          ),
                          decoration: BoxDecoration(
                            color: Colors.white10,
                            borderRadius: BorderRadius.circular(12),
                          ),
                          child: Row(
                            children: [
                              const Icon(
                                Icons.visibility,
                                size: 16,
                                color: Color(0xFF00E5FF),
                              ),
                              const SizedBox(width: 6),
                              Text(
                                '👁 $viewers viewers',
                                style: const TextStyle(
                                  color: Colors.white,
                                  fontSize: 12,
                                  fontWeight: FontWeight.w600,
                                ),
                              ),
                              const Spacer(),
                              Text(
                                expLabel,
                                style: const TextStyle(
                                  color: Colors.white54,
                                  fontSize: 11,
                                ),
                              ),
                              const SizedBox(width: 8),
                              GestureDetector(
                                onTap: () => _showViewers(story.storyId),
                                child: Container(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 10,
                                    vertical: 4,
                                  ),
                                  decoration: BoxDecoration(
                                    color: const Color(0xFF00E5FF),
                                    borderRadius: BorderRadius.circular(20),
                                  ),
                                  child: const Text(
                                    'Viewers',
                                    style: TextStyle(
                                      color: Colors.black,
                                      fontSize: 11,
                                      fontWeight: FontWeight.bold,
                                    ),
                                  ),
                                ),
                              ),
                            ],
                          ),
                        )
                      else
                        Row(
                          children: [
                            Expanded(
                              child: TextField(
                                controller: _replyCtrl,
                                style: const TextStyle(color: Colors.white),
                                decoration: InputDecoration(
                                  hintText:
                                      'Reply to story… (creates 1:1 E2EE message)',
                                  hintStyle: const TextStyle(
                                    color: Colors.white38,
                                    fontSize: 12,
                                  ),
                                  filled: true,
                                  fillColor: Colors.white10,
                                  border: OutlineInputBorder(
                                    borderRadius: BorderRadius.circular(24),
                                    borderSide: BorderSide.none,
                                  ),
                                  contentPadding: const EdgeInsets.symmetric(
                                    horizontal: 16,
                                    vertical: 10,
                                  ),
                                  isDense: true,
                                  suffixIcon: IconButton(
                                    icon: const Icon(
                                      Icons.send,
                                      color: Color(0xFF00E5FF),
                                      size: 18,
                                    ),
                                    onPressed: () {
                                      final t = _replyCtrl.text.trim();
                                      if (t.isEmpty) return;
                                      widget.onReply(story.storyId, t);
                                      _replyCtrl.clear();
                                      ScaffoldMessenger.of(
                                        context,
                                      ).showSnackBar(
                                        const SnackBar(
                                          content: Text('Reply sent'),
                                        ),
                                      );
                                    },
                                  ),
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            Container(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 8,
                                vertical: 4,
                              ),
                              decoration: BoxDecoration(
                                color: Colors.white10,
                                borderRadius: BorderRadius.circular(12),
                              ),
                              child: Text(
                                expLabel,
                                style: const TextStyle(
                                  color: Colors.white54,
                                  fontSize: 10,
                                ),
                              ),
                            ),
                          ],
                        ),
                      const SizedBox(height: 6),
                      Row(
                        mainAxisAlignment: MainAxisAlignment.center,
                        children: [
                          Container(
                            width: 6,
                            height: 6,
                            decoration: BoxDecoration(
                              color: Colors.greenAccent,
                              shape: BoxShape.circle,
                            ),
                          ),
                          const SizedBox(width: 4),
                          const Text(
                            'Encrypted at rest • 24h ephemeral • viewers with timestamp',
                            style: TextStyle(
                              color: Colors.white38,
                              fontSize: 9,
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
            ),
            // Tap zones hint (previous/next)
            Positioned(
              left: 0,
              top: 100,
              bottom: 100,
              width: 60,
              child: GestureDetector(
                onTap: _prev,
                child: Container(color: Colors.transparent),
              ),
            ),
            Positioned(
              right: 0,
              top: 100,
              bottom: 100,
              width: 60,
              child: GestureDetector(
                onTap: _next,
                child: Container(color: Colors.transparent),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildMedia(StoryEntry story) {
    final cached = widget.imageCache[story.storyId];
    if (story.isImage && cached != null) {
      return Image.memory(
        cached,
        fit: BoxFit.contain,
        errorBuilder: (_, __, ___) => _textStoryFallback(story),
      );
    }
    if (story.isVideo) {
      final path = widget.videoPaths[story.storyId];
      if (path != null && path.isNotEmpty) {
        // P0: real video playback (was placeholder icon).
        return _VideoStoryPlayer(path: path, caption: story.caption);
      }
      // No local file (e.g. after restart / peer story): honest fallback.
      return Container(
        color: Colors.black,
        child: Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Icon(
                Icons.videocam_off,
                size: 64,
                color: Colors.purpleAccent,
              ),
              const SizedBox(height: 12),
              Text(
                story.caption ?? 'Video story',
                style: const TextStyle(color: Colors.white, fontSize: 16),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 8),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 10,
                  vertical: 4,
                ),
                decoration: BoxDecoration(
                  color: Colors.purple.withValues(alpha: 0.2),
                  borderRadius: BorderRadius.circular(8),
                ),
                child: const Text(
                  'Video unavailable locally • encrypted at rest',
                  style: TextStyle(color: Colors.purpleAccent, fontSize: 11),
                ),
              ),
            ],
          ),
        ),
      );
    }
    return _textStoryFallback(story);
  }

  Widget _textStoryFallback(StoryEntry story) {
    final bgColors = [
      const Color(0xFF1a1a2e),
      const Color(0xFF16213e),
      const Color(0xFF0f3460),
      const Color(0xFF533483),
    ];
    final bg = bgColors[story.storyId.hashCode % bgColors.length];
    return Container(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topLeft,
          end: Alignment.bottomRight,
          colors: [bg, bg.withValues(alpha: 0.7), Colors.black],
        ),
      ),
      child: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Icon(
                Icons.auto_awesome,
                color: Color(0xFF00E5FF),
                size: 32,
              ),
              const SizedBox(height: 16),
              Text(
                story.caption ?? 'Story',
                style: const TextStyle(
                  color: Colors.white,
                  fontSize: 22,
                  fontWeight: FontWeight.w600,
                ),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 16),
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                decoration: BoxDecoration(
                  color: Colors.white10,
                  borderRadius: BorderRadius.circular(20),
                ),
                child: Text(
                  story.mediaType.toUpperCase(),
                  style: const TextStyle(
                    color: Colors.white54,
                    fontSize: 10,
                    letterSpacing: 1.2,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _showViewers(String storyId) async {
    final list = <ViewerRecord>[...(widget.viewers[storyId] ?? [])];
    try {
      final persisted = await rust_stories.getStoryViewersApi(storyId: storyId);
      list
        ..clear()
        ..addAll(
          persisted.map((entry) => ViewerRecord(entry.$1, entry.$2.toInt())),
        );
    } catch (_) {
      // Keep the local cache if the profile is locked or the story is gone.
    }
    if (!mounted) return;
    await showModalBottomSheet(
      context: context,
      backgroundColor: const Color(0xFF121212),
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(20)),
      ),
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SizedBox(height: 8),
            Container(
              width: 40,
              height: 4,
              decoration: BoxDecoration(
                color: Colors.white24,
                borderRadius: BorderRadius.circular(8),
              ),
            ),
            const SizedBox(height: 12),
            Text(
              'Viewers • ${list.length}',
              style: const TextStyle(
                color: Colors.white,
                fontWeight: FontWeight.bold,
              ),
            ),
            const SizedBox(height: 8),
            if (list.isEmpty)
              const Padding(
                padding: EdgeInsets.all(24),
                child: Text(
                  'No viewers yet • share to contacts to get views',
                  style: TextStyle(color: Colors.white38, fontSize: 12),
                ),
              )
            else
              Flexible(
                child: ListView.builder(
                  shrinkWrap: true,
                  itemCount: list.length,
                  itemBuilder: (_, i) {
                    final v = list[i];
                    final dt = DateTime.fromMillisecondsSinceEpoch(v.viewedAt);
                    return ListTile(
                      leading: CircleAvatar(
                        backgroundColor: const Color(
                          0xFF00E5FF,
                        ).withValues(alpha: 0.15),
                        child: Text(
                          v.viewerId.isNotEmpty
                              ? v.viewerId[0].toUpperCase()
                              : '?',
                          style: const TextStyle(color: Color(0xFF00E5FF)),
                        ),
                      ),
                      title: Text(
                        v.viewerId,
                        style: const TextStyle(
                          color: Colors.white,
                          fontSize: 13,
                        ),
                      ),
                      subtitle: Text(
                        '${dt.day}/${dt.month} ${dt.hour.toString().padLeft(2, '0')}:${dt.minute.toString().padLeft(2, '0')}:${dt.second.toString().padLeft(2, '0')}',
                        style: const TextStyle(
                          color: Colors.white38,
                          fontSize: 11,
                        ),
                      ),
                      trailing: const Icon(
                        Icons.check_circle,
                        size: 16,
                        color: Colors.greenAccent,
                      ),
                    );
                  },
                ),
              ),
            const SizedBox(height: 12),
          ],
        ),
      ),
    );
  }
}

/// P0: real video playback for stories (replaces placeholder icon).
class _VideoStoryPlayer extends StatefulWidget {
  final String path;
  final String? caption;
  const _VideoStoryPlayer({required this.path, this.caption});
  @override
  State<_VideoStoryPlayer> createState() => _VideoStoryPlayerState();
}

class _VideoStoryPlayerState extends State<_VideoStoryPlayer> {
  VideoPlayerController? _ctrl;
  String? _error;
  @override
  void initState() {
    super.initState();
    _ctrl = VideoPlayerController.file(File(widget.path))
      ..initialize()
          .then((_) {
            if (!mounted) return;
            setState(() {});
            _ctrl?.setLooping(true);
            _ctrl?.play();
          })
          .catchError((e) {
            if (mounted) setState(() => _error = e.toString());
          });
  }

  @override
  void dispose() {
    _ctrl?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (_error != null) {
      return Container(
        color: Colors.black,
        child: Center(
          child: Text(
            'Video failed: $_error',
            style: const TextStyle(color: Colors.white70),
          ),
        ),
      );
    }
    final c = _ctrl;
    if (c == null || !c.value.isInitialized) {
      return Container(
        color: Colors.black,
        child: Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const CircularProgressIndicator(),
              const SizedBox(height: 12),
              if (widget.caption != null)
                Text(
                  widget.caption!,
                  style: const TextStyle(color: Colors.white70),
                  textAlign: TextAlign.center,
                ),
            ],
          ),
        ),
      );
    }
    return GestureDetector(
      onTap: () => setState(() => c.value.isPlaying ? c.pause() : c.play()),
      child: Container(
        color: Colors.black,
        child: Stack(
          alignment: Alignment.center,
          children: [
            AspectRatio(
              aspectRatio: c.value.aspectRatio,
              child: VideoPlayer(c),
            ),
            if (!c.value.isPlaying)
              const Icon(
                Icons.play_circle_fill,
                size: 64,
                color: Colors.white70,
              ),
            if (widget.caption != null)
              Positioned(
                bottom: 16,
                left: 16,
                right: 16,
                child: Text(
                  widget.caption!,
                  style: const TextStyle(color: Colors.white, fontSize: 15),
                  textAlign: TextAlign.center,
                ),
              ),
          ],
        ),
      ),
    );
  }
}

extension _Cap on String {
  String capitalize() =>
      isEmpty ? this : '${this[0].toUpperCase()}${substring(1)}';
}
