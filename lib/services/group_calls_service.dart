import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;
import 'package:ghost_sovereign/src/calls/call_limits.dart';

class GroupCallParticipant {
  final String participantId;
  final String callId;
  final String userId;
  final String displayName;
  final DateTime joinedAt;
  final DateTime? leftAt;
  final bool isMuted;
  final bool isVideoEnabled;
  final bool isScreenSharing;
  final int audioLevel;
  final String? connectionQuality;
  final String? mediaSessionJson;

  GroupCallParticipant({
    required this.participantId,
    required this.callId,
    required this.userId,
    required this.displayName,
    required this.joinedAt,
    this.leftAt,
    required this.isMuted,
    required this.isVideoEnabled,
    required this.isScreenSharing,
    required this.audioLevel,
    this.connectionQuality,
    this.mediaSessionJson,
  });

  factory GroupCallParticipant.fromRust(
    rust_api.ParticipantMediaState participant,
    String callId,
  ) {
    final audio = participant.tracks
        .where((track) => track.trackType == rust_api.MediaTrackType.audio)
        .any((track) => track.enabled);
    final video = participant.tracks
        .where((track) => track.trackType == rust_api.MediaTrackType.video)
        .any((track) => track.enabled);
    final screen = participant.tracks
        .where((track) => track.trackType == rust_api.MediaTrackType.screen)
        .any((track) => track.enabled);
    return GroupCallParticipant(
      participantId: participant.participantId,
      callId: callId,
      userId: participant.participantId,
      displayName: participant.displayName,
      joinedAt: DateTime.fromMillisecondsSinceEpoch(
        participant.joinedAt.toInt(),
      ),
      isMuted: !audio,
      isVideoEnabled: video,
      isScreenSharing: screen,
      audioLevel: 0,
    );
  }
}

class GroupCallSession {
  final String callId;
  final String groupId;
  final String hostId;
  final DateTime createdAt;
  final List<GroupCallParticipant> participants;
  final int maxParticipants;
  final bool recordingEnabled;
  final bool screenShareEnabled;

  GroupCallSession({
    required this.callId,
    required this.groupId,
    required this.hostId,
    required this.createdAt,
    required this.participants,
    required this.maxParticipants,
    required this.recordingEnabled,
    required this.screenShareEnabled,
  });

  factory GroupCallSession.fromRust(rust_api.GroupCallSession session) {
    return GroupCallSession(
      callId: session.callId,
      groupId: session.groupId,
      hostId: session.hostId,
      createdAt: DateTime.fromMillisecondsSinceEpoch(session.createdAt.toInt()),
      participants: session.participants
          .map(
            (participant) =>
                GroupCallParticipant.fromRust(participant, session.callId),
          )
          .toList(),
      maxParticipants: session.maxParticipants,
      recordingEnabled: session.recordingEnabled,
      screenShareEnabled: session.screenShareEnabled,
    );
  }
}

class ScreenShareSession {
  final String sessionId;
  final String callId;
  final String participantId;
  final DateTime startedAt;
  final DateTime? endedAt;
  final bool isActive;

  ScreenShareSession({
    required this.sessionId,
    required this.callId,
    required this.participantId,
    required this.startedAt,
    this.endedAt,
    required this.isActive,
  });

  factory ScreenShareSession.fromRust(
    String sessionId,
    String callId,
    String participantId,
    int startedAt,
    int? endedAt,
    int isActive,
  ) {
    return ScreenShareSession(
      sessionId: sessionId,
      callId: callId,
      participantId: participantId,
      startedAt: DateTime.fromMillisecondsSinceEpoch(startedAt),
      endedAt: endedAt != null
          ? DateTime.fromMillisecondsSinceEpoch(endedAt)
          : null,
      isActive: isActive == 1,
    );
  }
}

class GroupCallsService {
  GroupCallsService(this._rustService);

  final RustService _rustService;

  Stream<CallSignalingMessage> get signalingStream =>
      _rustService.callSignalingStream;

  Future<void> sendSignaling(CallSignalingMessage message) =>
      _rustService.sendCallSignaling(message);

  Future<String> createGroupCall({
    required String groupId,
    int maxParticipants = maxGroupCallParticipants,
    bool recordingEnabled = false,
    bool screenShareEnabled = true,
  }) async {
    return _rustService.createGroupCallSession(
      '',
      groupId,
      null,
      maxParticipants,
      recordingEnabled,
      screenShareEnabled,
    );
  }

  Future<void> addParticipant({
    required String callId,
    required String userId,
    required String displayName,
    String? mediaSession,
  }) async {
    await rust_api.joinGroupCall(callId: callId);
    await rust_api.updateGroupCallMedia(
      callId: callId,
      tracks: [
        rust_api.MediaTrack(
          trackType: rust_api.MediaTrackType.audio,
          enabled: true,
          participantId: userId,
          trackId: mediaSession ?? 'audio-$userId',
        ),
      ],
    );
  }

  Future<void> removeParticipant({
    required String callId,
    required String userId,
  }) async {
    await rust_api.leaveGroupCall(callId: callId);
  }

  Future<void> updateParticipantMedia({
    required String callId,
    required String userId,
    bool? isMuted,
    bool? isVideoEnabled,
    bool? isScreenSharing,
    int? audioLevel,
    String? connectionQuality,
  }) async {
    final tracks = <rust_api.MediaTrack>[
      if (isMuted != null || audioLevel != null)
        rust_api.MediaTrack(
          trackType: rust_api.MediaTrackType.audio,
          enabled: isMuted != true,
          participantId: userId,
          trackId: 'audio-$userId',
        ),
      if (isVideoEnabled != null)
        rust_api.MediaTrack(
          trackType: rust_api.MediaTrackType.video,
          enabled: isVideoEnabled,
          participantId: userId,
          trackId: 'video-$userId',
        ),
      if (isScreenSharing != null)
        rust_api.MediaTrack(
          trackType: rust_api.MediaTrackType.screen,
          enabled: isScreenSharing,
          participantId: userId,
          trackId: 'screen-$userId',
        ),
    ];
    await rust_api.updateGroupCallMedia(callId: callId, tracks: tracks);
  }

  Future<GroupCallSession?> getCallSession(String callId) async {
    final session = await rust_api.getGroupCallSession(callId: callId);
    if (session == null) return null;
    return GroupCallSession.fromRust(session);
  }

  Future<List<GroupCallParticipant>> getParticipants(String callId) async {
    final session = await rust_api.getGroupCallSession(callId: callId);
    return session?.participants
            .map(
              (participant) =>
                  GroupCallParticipant.fromRust(participant, callId),
            )
            .toList() ??
        const [];
  }

  Future<void> endCall(String callId) async {
    await rust_api.endGroupCall(callId: callId);
  }

  Future<GroupCallSession> joinCall(String callId) async {
    final session = await rust_api.joinGroupCall(callId: callId);
    return GroupCallSession.fromRust(session);
  }

  Future<void> startScreenShare({
    required String callId,
    required String participantId,
  }) async {
    await rust_api.startScreenShare(callId: callId, trackId: participantId);
  }

  Future<void> endScreenShare({
    required String callId,
    required String participantId,
  }) async {
    await rust_api.stopScreenShare(callId: callId);
  }
}

final groupCallsServiceProvider = Provider<GroupCallsService>((ref) {
  return GroupCallsService(ref.read(rustServiceProvider));
});

final groupCallSessionProvider =
    FutureProvider.family<GroupCallSession?, String>((ref, callId) async {
      return await ref.read(groupCallsServiceProvider).getCallSession(callId);
    });

final groupCallParticipantsProvider =
    FutureProvider.family<List<GroupCallParticipant>, String>((
      ref,
      callId,
    ) async {
      return await ref.read(groupCallsServiceProvider).getParticipants(callId);
    });

class GroupCallNotifier extends StateNotifier<AsyncValue<GroupCallSession?>> {
  final GroupCallsService _service;
  String? _currentCallId;

  GroupCallNotifier(this._service) : super(const AsyncValue.loading());

  void setCall(String callId) {
    _currentCallId = callId;
    _loadCall();
  }

  Future<void> _loadCall() async {
    if (_currentCallId == null) {
      state = AsyncValue.data(null);
      return;
    }
    state = const AsyncValue.loading();
    try {
      final session = await _service.getCallSession(_currentCallId!);
      state = AsyncValue.data(session);
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<String> createCall({
    required String groupId,
    int maxParticipants = maxGroupCallParticipants,
    bool recordingEnabled = false,
    bool screenShareEnabled = true,
  }) async {
    try {
      final callId = await _service.createGroupCall(
        groupId: groupId,
        maxParticipants: maxParticipants,
        recordingEnabled: recordingEnabled,
        screenShareEnabled: screenShareEnabled,
      );
      _currentCallId = callId;
      await _loadCall();
      return callId;
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
      rethrow;
    }
  }

  Future<void> addParticipant({
    required String userId,
    required String displayName,
    String? mediaSession,
  }) async {
    if (_currentCallId == null) throw StateError('No active call');
    try {
      await _service.addParticipant(
        callId: _currentCallId!,
        userId: userId,
        displayName: displayName,
        mediaSession: mediaSession,
      );
      await _loadCall();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> removeParticipant(String userId) async {
    if (_currentCallId == null) return;
    try {
      await _service.removeParticipant(callId: _currentCallId!, userId: userId);
      await _loadCall();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> updateParticipantMedia({
    required String userId,
    bool? isMuted,
    bool? isVideoEnabled,
    bool? isScreenSharing,
    int? audioLevel,
    String? connectionQuality,
  }) async {
    if (_currentCallId == null) return;
    try {
      await _service.updateParticipantMedia(
        callId: _currentCallId!,
        userId: userId,
        isMuted: isMuted,
        isVideoEnabled: isVideoEnabled,
        isScreenSharing: isScreenSharing,
        audioLevel: audioLevel,
        connectionQuality: connectionQuality,
      );
      await _loadCall();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> endCall() async {
    if (_currentCallId == null) return;
    try {
      await _service.endCall(_currentCallId!);
      state = AsyncValue.data(null);
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<GroupCallSession> joinCall(String callId) async {
    try {
      final session = await _service.joinCall(callId);
      _currentCallId = callId;
      state = AsyncValue.data(session);
      return session;
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
      rethrow;
    }
  }

  Future<void> startScreenShare({required String participantId}) async {
    if (_currentCallId == null) return;
    try {
      await _service.startScreenShare(
        callId: _currentCallId!,
        participantId: participantId,
      );
      await _loadCall();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> endScreenShare(String participantId) async {
    if (_currentCallId == null) return;
    try {
      await _service.endScreenShare(
        callId: _currentCallId!,
        participantId: participantId,
      );
      await _loadCall();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }
}

final groupCallNotifierProvider =
    StateNotifierProvider<GroupCallNotifier, AsyncValue<GroupCallSession?>>((
      ref,
    ) {
      return GroupCallNotifier(ref.read(groupCallsServiceProvider));
    });
