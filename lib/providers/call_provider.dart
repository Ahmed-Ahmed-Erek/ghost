import 'dart:async';
import 'dart:convert';
import 'dart:io' show Platform;
import 'dart:typed_data';
import 'package:flutter/foundation.dart'
    show FlutterError, FlutterErrorDetails, kIsWeb;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart';
import 'package:permission_handler/permission_handler.dart';
import 'package:ghost_sovereign/services/rust_service.dart'
    show CallSignalType, CallSignalingMessage, rustServiceProvider;
import 'package:ghost_sovereign/services/group_calls_service.dart'
    show groupCallsServiceProvider;
import 'package:ghost_sovereign/services/turn_config_service.dart';
import 'package:ghost_sovereign/src/calls/webrtc_config.dart';
import 'package:ghost_sovereign/src/calls/call_limits.dart';
import 'package:ghost_sovereign/services/notification_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

enum CallState { idle, calling, ringing, connected, ended, failed }

class CallInfo {
  final String callId;
  final String peerId;
  final String peerName;
  final bool isVideo;
  final bool isIncoming;
  final CallState state;
  final RTCPeerConnection? peerConnection;
  final MediaStream? localStream;
  final MediaStream? remoteStream;
  final DateTime startedAt;
  final String? failureReason;
  final bool isSharingScreen;
  final bool remoteIsSharingScreen;
  final Map<String, MediaStream> remoteStreams;

  CallInfo({
    required this.callId,
    required this.peerId,
    required this.peerName,
    required this.isVideo,
    required this.isIncoming,
    required this.state,
    this.peerConnection,
    this.localStream,
    this.remoteStream,
    required this.startedAt,
    this.failureReason,
    this.isSharingScreen = false,
    this.remoteIsSharingScreen = false,
    this.remoteStreams = const {},
  });

  CallInfo copyWith({
    String? callId,
    String? peerId,
    String? peerName,
    bool? isVideo,
    bool? isIncoming,
    CallState? state,
    RTCPeerConnection? peerConnection,
    MediaStream? localStream,
    MediaStream? remoteStream,
    bool clearRemoteStream = false,
    DateTime? startedAt,
    String? failureReason,
    bool? isSharingScreen,
    bool? remoteIsSharingScreen,
    Map<String, MediaStream>? remoteStreams,
  }) {
    return CallInfo(
      callId: callId ?? this.callId,
      peerId: peerId ?? this.peerId,
      peerName: peerName ?? this.peerName,
      isVideo: isVideo ?? this.isVideo,
      isIncoming: isIncoming ?? this.isIncoming,
      state: state ?? this.state,
      peerConnection: peerConnection ?? this.peerConnection,
      localStream: localStream ?? this.localStream,
      remoteStream: clearRemoteStream ? null : remoteStream ?? this.remoteStream,
      startedAt: startedAt ?? this.startedAt,
      failureReason: failureReason ?? this.failureReason,
      isSharingScreen: isSharingScreen ?? this.isSharingScreen,
      remoteIsSharingScreen:
          remoteIsSharingScreen ?? this.remoteIsSharingScreen,
      remoteStreams: remoteStreams ?? this.remoteStreams,
    );
  }
}

class _GroupPeerLink {
  _GroupPeerLink(this.peerId, this.peerConnection);

  final String peerId;
  final RTCPeerConnection peerConnection;
  final List<RTCIceCandidate> pendingCandidates = [];
  final Set<String> cryptedReceiverIds = {};
  final List<FrameCryptor> frameCryptors = [];
  Timer? recoveryTimer;
  bool iceRestartAttempted = false;
  bool waitingForRemoteIceRestart = false;
  KeyProvider? keyProvider;
  MediaStream? remoteStream;
  bool remoteDescriptionSet = false;
  bool localTracksAdded = false;
}

final callProvider =
    NotifierProvider<CallNotifier, CallInfo?>(CallNotifier.new);
final activeCallProvider =
    Provider<CallInfo?>((ref) => ref.watch(callProvider));

class CallNotifier extends Notifier<CallInfo?> {
  StreamSubscription<CallSignalingMessage>? _signalingSub;
  String _myPeerId = '';
  RTCPeerConnection? _pc;
  MediaStream? _localStream;
  MediaStream? _remoteStream;
  final List<RTCIceCandidate> _pendingRemoteCandidates = [];
  String? _currentCallId;
  String? _pendingOfferSdp;
  Timer? _ringingTimeout;
  Timer? _connectionRecoveryTimer;
  bool _directIceRestartAttempted = false;
  bool _waitingForRemoteIceRestart = false;
  bool _isCleaning = false;
  bool _isGroupCall = false;
  bool _groupCallAccepted = false;
  final List<String> _groupRoster = [];
  final Map<String, _GroupPeerLink> _groupLinks = {};
  final Map<String, KeyProvider> _directKeyProviders = {};
  final Map<String, List<FrameCryptor>> _directFrameCryptors = {};
  final Map<String, Set<String>> _directCryptedReceiverIds = {};
  final Map<String, RTCRtpSender> _screenSenders = {};
  final Map<String, MediaStreamTrack> _originalVideoTracks = {};

  static const _ringingTimeoutDuration = Duration(seconds: 30);
  @override
  CallInfo? build() {
    _initSignaling();
    // Fetch our peer ID for signaling; retry if not yet available (profile just created).
    _fetchMyPeerId();
    ref.onDispose(_cleanup);
    return null;
  }

  CallInfo? get currentCall => state;

  void _initSignaling() {
    _signalingSub = ref.read(groupCallsServiceProvider).signalingStream.listen(
          _onSignalingMessage,
          onError: (Object error, StackTrace stackTrace) {
            FlutterError.reportError(
              FlutterErrorDetails(
                exception: StateError(
                  'Call signaling stream failed (${error.runtimeType})',
                ),
                stack: stackTrace,
                library: 'call signaling',
              ),
            );
          },
        );
  }

  Future<void> _fetchMyPeerId() async {
    try {
      final id = await ref.read(rustServiceProvider).getMyPeerId();
      if (id.isNotEmpty) {
        _myPeerId = id;
        // Ensure gossipsub subscription for ghost-call-{id} exists after we know our id.
        await ref.read(rustServiceProvider).ensureCallSubscription();
      } else {
        // Retry shortly — profile may be unlocking.
        unawaited(Future<void>.delayed(
          const Duration(seconds: 2),
          _fetchMyPeerId,
        ));
      }
    } catch (e) {
      unawaited(Future<void>.delayed(
        const Duration(seconds: 2),
        _fetchMyPeerId,
      ));
    }
  }

  Future<void> _onSignalingMessage(CallSignalingMessage msg) async {
    // Ignore messages not for us (defense in depth; Rust topics already filter)
    if (msg.toPeerId != _myPeerId && msg.toPeerId.isNotEmpty) return;
    switch (msg.type) {
      case CallSignalType.offer:
        await _handleOffer(msg);
        break;
      case CallSignalType.answer:
        await _handleAnswer(msg);
        break;
      case CallSignalType.iceCandidate:
        await _handleIceCandidate(msg);
        break;
      case CallSignalType.hangup:
        _handleHangup(msg);
        break;
      case CallSignalType.reject:
        _handleReject(msg);
        break;
      case CallSignalType.screenShareStart:
        await _handleScreenShareStart(msg);
        break;
      case CallSignalType.screenShareStop:
        await _handleScreenShareStop(msg);
        break;
    }
  }

  // ---------------------------------------------------------------------------
  // Public API
  // ---------------------------------------------------------------------------

  Future<void> startCall(String peerId, String peerName, bool isVideo) async {
    if (state != null) {
      throw StateError('Call already in progress: ${state!.state}');
    }
    if (peerId.trim().isEmpty) throw ArgumentError('peerId cannot be empty');
    if (_myPeerId.isEmpty) {
      _myPeerId = await ref.read(rustServiceProvider).getMyPeerId();
      if (_myPeerId.isEmpty) throw StateError('Local peer ID not available');
      await ref.read(rustServiceProvider).ensureCallSubscription();
    }

    final hasPerm = await _ensurePermissions(isVideo);
    if (!hasPerm) {
      throw Exception(
          'Microphone${isVideo ? "/Camera" : ""} permission denied');
    }

    _directIceRestartAttempted = false;
    _waitingForRemoteIceRestart = false;
    _currentCallId =
        'call_${DateTime.now().millisecondsSinceEpoch}_${_myPeerId.hashCode}';
    final callId = _currentCallId!;
    _isGroupCall = false;
    _groupCallAccepted = false;

    try {
      _pc = await _createPeerConnection();
      final keyProvider = await _createMediaKeyProvider(peerId);
      _directKeyProviders[peerId] = keyProvider;
      _localStream = await _getUserMedia(isVideo);

      for (final track in _localStream!.getTracks()) {
        await _pc!.addTrack(track, _localStream!);
      }
      await _enableSenderFrameCryptors(
        peerId,
        _pc!,
        keyProvider,
        _directFrameCryptors.putIfAbsent(peerId, () => []),
      );

      _setupPeerConnectionCallbacks(peerId);

      final offer = await _pc!.createOffer(isVideo
          ? {'offerToReceiveVideo': 1, 'offerToReceiveAudio': 1}
          : {'offerToReceiveVideo': 0, 'offerToReceiveAudio': 1});
      await _pc!.setLocalDescription(offer);

      final callInfo = CallInfo(
        callId: callId,
        peerId: peerId,
        peerName: peerName,
        isVideo: isVideo,
        isIncoming: false,
        state: CallState.calling,
        peerConnection: _pc,
        localStream: _localStream,
        startedAt: DateTime.now(),
        isSharingScreen: false,
        remoteIsSharingScreen: false,
      );
      _updateState(callInfo);
      await _sendOffer(peerId, offer);
      _startRingingTimeout();
    } catch (e) {
      await _cleanupInternal(sendHangup: false);
      rethrow;
    }
  }

  Future<void> answerCall(bool accept) async {
    final current = state;
    if (current == null || !current.isIncoming) return;
    if (current.state != CallState.ringing) return;

    _cancelRingingTimeout();

    if (!accept) {
      if (_isGroupCall) {
        for (final peerId in _groupLinks.keys.toList()) {
          await ref.read(groupCallsServiceProvider).sendSignaling(
                CallSignalingMessage(
                  type: CallSignalType.reject,
                  callId: current.callId,
                  fromPeerId: _myPeerId,
                  toPeerId: peerId,
                  payload: '',
                ),
              );
        }
      } else {
        await _sendReject(current.peerId);
      }
      await _cleanupInternal();
      return;
    }

    final isVideo = current.isVideo;
    final hasPerm = await _ensurePermissions(isVideo);
    if (!hasPerm) {
      if (_isGroupCall) {
        for (final peerId in _groupLinks.keys.toList()) {
          await ref.read(groupCallsServiceProvider).sendSignaling(
                CallSignalingMessage(
                  type: CallSignalType.reject,
                  callId: current.callId,
                  fromPeerId: _myPeerId,
                  toPeerId: peerId,
                  payload: 'permission_denied',
                ),
              );
        }
      } else {
        await _sendReject(current.peerId);
      }
      await _handleCallFailure('Permission denied');
      return;
    }

    if (_isGroupCall) {
      try {
        await _answerGroupCall();
      } catch (error) {
        await _handleCallFailure('Encrypted group call setup failed: $error');
      }
      return;
    }

    if (_pendingOfferSdp == null) {
      await _handleCallFailure('Missing offer');
      return;
    }

    try {
      // If _handleOffer already created PC and setRemoteDescription, reuse it.
      // Otherwise create PC now (fallback).
      if (_pc == null) {
        _pc = await _createPeerConnection();
        _directKeyProviders[current.peerId] =
            await _createMediaKeyProvider(current.peerId);
        _setupPeerConnectionCallbacks(current.peerId);
        await _pc!.setRemoteDescription(
            RTCSessionDescription(_pendingOfferSdp!, 'offer'));
      }
      // Now we have remote offer set; add local media before creating answer.
      _localStream = await _getUserMedia(isVideo);
      final keyProvider = _directKeyProviders[current.peerId] ??
          await _createMediaKeyProvider(current.peerId);
      _directKeyProviders[current.peerId] = keyProvider;
      for (final track in _localStream!.getTracks()) {
        await _pc!.addTrack(track, _localStream!);
      }
      await _enableSenderFrameCryptors(
        current.peerId,
        _pc!,
        keyProvider,
        _directFrameCryptors.putIfAbsent(current.peerId, () => []),
      );

      final answer = await _pc!.createAnswer();
      await _pc!.setLocalDescription(answer);
      await _sendAnswer(current.peerId, answer);

      // Drain any ICE candidates that arrived before we set remote description
      for (final c in List<RTCIceCandidate>.from(_pendingRemoteCandidates)) {
        try {
          await _pc!.addCandidate(c);
        } catch (e) {
          final _ = e;
        }
      }
      _pendingRemoteCandidates.clear();
      _pendingOfferSdp = null;

      _updateState(current.copyWith(
        state: CallState.connected,
        peerConnection: _pc,
        localStream: _localStream,
        remoteStream: _remoteStream,
      ));
    } catch (e) {
      await _handleCallFailure('Answer failed: $e');
    }
  }

  Future<void> hangup() async {
    final current = state;
    if (current == null) return;
    _cancelRingingTimeout();
    try {
      if (_isGroupCall) {
        for (final peerId in _groupLinks.keys.toList()) {
          await ref.read(groupCallsServiceProvider).sendSignaling(
                CallSignalingMessage(
                  type: CallSignalType.hangup,
                  callId: current.callId,
                  fromPeerId: _myPeerId,
                  toPeerId: peerId,
                  payload: '',
                ),
              );
        }
      } else {
        await _sendHangup(current.peerId);
      }
    } catch (e) {
      final _ = e;
    }
    await _cleanupInternal(sendHangup: false);
  }

  Future<void> toggleMute() async {
    final tracks = _localStream?.getAudioTracks() ?? [];
    for (final t in tracks) {
      t.enabled = !t.enabled;
    }
    // UI can read track.enabled; no state copy needed but trigger rebuild
    if (state != null) _updateState(state!.copyWith());
  }

  Future<void> toggleCamera() async {
    final tracks = _localStream?.getVideoTracks() ?? [];
    for (final t in tracks) {
      t.enabled = !t.enabled;
    }
    if (state != null) _updateState(state!.copyWith());
  }

  Future<void> switchCamera() async {
    final videoTracks = _localStream?.getVideoTracks() ?? [];
    for (final t in videoTracks) {
      try {
        await Helper.switchCamera(t);
      } catch (e) {
        final _ = e;
      }
    }
  }

  Future<void> setSpeakerphone(bool on) async {
    try {
      await Helper.setSpeakerphoneOn(on);
    } catch (e) {
      final _ = e;
    }
  }

  // ---------------------------------------------------------------------------
  // Internal helpers
  // ---------------------------------------------------------------------------

  void _cancelConnectionRecoveryTimer() {
    _connectionRecoveryTimer?.cancel();
    _connectionRecoveryTimer = null;
  }

  void _scheduleConnectionRecoveryFailure(
    RTCPeerConnection peerConnection,
    String reason, {
    Duration delay = const Duration(seconds: 8),
  }) {
    _connectionRecoveryTimer?.cancel();
    _connectionRecoveryTimer = Timer(delay, () {
      if (!identical(_pc, peerConnection)) return;

      final connectionState = peerConnection.connectionState;
      final iceState = peerConnection.iceConnectionState;
      final iceConnected =
          iceState == RTCIceConnectionState.RTCIceConnectionStateConnected ||
          iceState == RTCIceConnectionState.RTCIceConnectionStateCompleted;
      final stillUnhealthy =
          connectionState !=
                  RTCPeerConnectionState.RTCPeerConnectionStateConnected ||
              !iceConnected;
      if (!stillUnhealthy) return;

      final current = state;
      if (current?.state == CallState.connected &&
          _myPeerId.compareTo(current!.peerId) < 0 &&
          !_directIceRestartAttempted) {
        _directIceRestartAttempted = true;
        unawaited(_restartDirectIce(peerConnection, current.peerId));
        return;
      }

      // The non-elected peer waits for the deterministic offerer to restart ICE.
      if (current?.state == CallState.connected &&
          _myPeerId.compareTo(current!.peerId) > 0 &&
          !_waitingForRemoteIceRestart) {
        _waitingForRemoteIceRestart = true;
        _scheduleConnectionRecoveryFailure(
          peerConnection,
          reason,
          delay: const Duration(seconds: 20),
        );
        return;
      }

      unawaited(_handleCallFailure(reason));
    });
  }

  Future<void> _restartDirectIce(
    RTCPeerConnection peerConnection,
    String peerId,
  ) async {
    try {
      await peerConnection.restartIce();
      if (!identical(_pc, peerConnection)) return;

      final current = state;
      if (current == null || current.state != CallState.connected) return;

      final offer = await peerConnection.createOffer({
        'iceRestart': true,
        'offerToReceiveVideo': current.isVideo ? 1 : 0,
        'offerToReceiveAudio': 1,
      });
      await peerConnection.setLocalDescription(offer);
      await _sendOffer(peerId, offer);
      _scheduleConnectionRecoveryFailure(
        peerConnection,
        'ICE restart did not restore the call.',
        delay: const Duration(seconds: 15),
      );
    } catch (_) {
      if (identical(_pc, peerConnection)) {
        _scheduleConnectionRecoveryFailure(
          peerConnection,
          'ICE restart failed; check network access or TURN configuration.',
          delay: const Duration(seconds: 10),
        );
      }
    }
  }

  void _setupPeerConnectionCallbacks(String peerId) {
    final peerConnection = _pc;
    if (peerConnection == null) return;

    peerConnection.onIceCandidate = (candidate) {
      if (candidate.candidate != null && candidate.candidate!.isNotEmpty) {
        _sendIceCandidate(peerId, candidate);
      }
    };
    peerConnection.onTrack = (event) {
      unawaited(_enableDirectReceiverFrameCryptor(peerId, event).catchError(
        (Object error, StackTrace stackTrace) {
          unawaited(_handleCallFailure('Media frame decryption unavailable'));
        },
      ));
      if (event.streams.isNotEmpty) {
        _remoteStream = event.streams.first;
        if (state != null) {
          _updateState(state!.copyWith(
            remoteStream: _remoteStream,
            remoteStreams: {peerId: _remoteStream!},
          ));
        }
      } else if (event.track.kind == 'audio' || event.track.kind == 'video') {
        // A track without a stream cannot be rendered as a remote stream safely.
      }
    };
    peerConnection.onConnectionState = (rtcState) {
      if (rtcState == RTCPeerConnectionState.RTCPeerConnectionStateConnected) {
        _cancelConnectionRecoveryTimer();
        _directIceRestartAttempted = false;
        _waitingForRemoteIceRestart = false;
        _cancelRingingTimeout();
        if (state != null && state!.state != CallState.connected) {
          _updateState(state!.copyWith(state: CallState.connected));
        }
      } else if (rtcState ==
              RTCPeerConnectionState.RTCPeerConnectionStateFailed ||
          rtcState ==
              RTCPeerConnectionState.RTCPeerConnectionStateDisconnected) {
        _scheduleConnectionRecoveryFailure(
          peerConnection,
          rtcState ==
                  RTCPeerConnectionState.RTCPeerConnectionStateDisconnected
              ? 'Disconnected'
              : 'Connection failed',
        );
      } else if (rtcState ==
          RTCPeerConnectionState.RTCPeerConnectionStateClosed) {
        _cancelConnectionRecoveryTimer();
        unawaited(_cleanupInternal());
      }
    };
    peerConnection.onIceConnectionState = (iceState) {
      if (iceState == RTCIceConnectionState.RTCIceConnectionStateFailed ||
          iceState ==
              RTCIceConnectionState.RTCIceConnectionStateDisconnected) {
        _scheduleConnectionRecoveryFailure(
          peerConnection,
          'ICE connection failed — check network access or TURN configuration.',
        );
      } else if (iceState ==
              RTCIceConnectionState.RTCIceConnectionStateConnected ||
          iceState == RTCIceConnectionState.RTCIceConnectionStateCompleted) {
        _cancelConnectionRecoveryTimer();
        _directIceRestartAttempted = false;
        _waitingForRemoteIceRestart = false;
      }
    };
  }

  Future<bool> _ensurePermissions(bool isVideo) async {
    final mic = await Permission.microphone.request();
    if (!mic.isGranted) return false;
    if (isVideo) {
      final cam = await Permission.camera.request();
      if (!cam.isGranted) return false;
    }
    return true;
  }

  Future<RTCPeerConnection> _createPeerConnection() async {
    final iceServers =
        await TurnConfigService.buildIceServers(userId: _myPeerId);
    final config = buildWebRtcConfiguration(iceServers: iceServers);
    final constraints = <String, dynamic>{
      'mandatory': {},
      'optional': [
        {'DtlsSrtpKeyAgreement': true},
      ],
    };
    return await createPeerConnection(config, constraints);
  }

  Future<KeyProvider> _createMediaKeyProvider(String peerId) async {
    final sessions = await rust_api.getSessionKeys(peerId: peerId);
    final session = sessions.whereType<Map<String, dynamic>>().firstWhere(
          (entry) => entry['sessionKeyId'] is String,
          orElse: () => <String, dynamic>{},
        );
    final sessionKeyId = session['sessionKeyId'] as String?;
    if (sessionKeyId == null || sessionKeyId.isEmpty) {
      throw StateError(
        'Cannot start encrypted media with $peerId: no authenticated session key exists',
      );
    }
    final encodedKey = await rust_api.getSessionKeyBase64(
      sessionKeyId: sessionKeyId,
      peerId: peerId,
    );
    if (encodedKey == null) {
      throw StateError(
        'Cannot start encrypted media with $peerId: session key is unavailable',
      );
    }
    final key = base64.decode(encodedKey);
    if (key.length != 32) {
      throw StateError(
        'Cannot start encrypted media with $peerId: session key is invalid',
      );
    }

    final keyProvider = await frameCryptorFactory.createDefaultKeyProvider(
      KeyProviderOptions(
        sharedKey: true,
        ratchetSalt: Uint8List.fromList(utf8.encode('ghost-call-frame-v1')),
        ratchetWindowSize: 16,
        failureTolerance: 0,
        discardFrameWhenCryptorNotReady: true,
      ),
    );
    try {
      await keyProvider.setSharedKey(key: Uint8List.fromList(key));
      return keyProvider;
    } catch (_) {
      await keyProvider.dispose();
      rethrow;
    }
  }

  Future<void> _enableSenderFrameCryptors(
    String peerId,
    RTCPeerConnection peerConnection,
    KeyProvider keyProvider,
    List<FrameCryptor> ownedCryptors, {
    void Function()? onEncryptionFailure,
  }) async {
    final senders = await peerConnection.getSenders();
    for (final sender in senders) {
      final track = sender.track;
      if (track == null) continue;
      final cryptor = await frameCryptorFactory
          .createFrameCryptorForRtpSender(
        participantId: 'ghost:$peerId:${track.id}:sender',
        sender: sender,
        algorithm: Algorithm.kAesGcm,
        keyProvider: keyProvider,
      );
      final keySelected = await cryptor.setKeyIndex(0);
      final enabled = keySelected && await cryptor.setEnabled(true);
      if (!enabled || !await cryptor.enabled) {
        await cryptor.dispose();
        throw StateError('WebRTC did not enable media frame encryption');
      }
      cryptor.onFrameCryptorStateChanged = (participantId, cryptoState) {
        if (cryptoState == FrameCryptorState.FrameCryptorStateEncryptionFailed ||
            cryptoState == FrameCryptorState.FrameCryptorStateInternalError) {
          if (onEncryptionFailure != null) {
            onEncryptionFailure();
          } else {
            unawaited(_handleCallFailure('Media frame encryption failed'));
          }
        }
      };
      ownedCryptors.add(cryptor);
    }
  }

  Future<void> _enableDirectReceiverFrameCryptor(
    String peerId,
    RTCTrackEvent event,
  ) async {
    final receiver = event.receiver;
    if (receiver == null) {
      throw StateError('WebRTC receiver missing; refusing unencrypted media');
    }
    await _enableDirectReceiverCryptor(peerId, receiver, event.track);
  }

  Future<void> _enableDirectReceiverCryptors(
    String peerId,
    RTCPeerConnection peerConnection,
  ) async {
    for (final receiver in await peerConnection.getReceivers()) {
      final track = receiver.track;
      if (track != null) {
        await _enableDirectReceiverCryptor(peerId, receiver, track);
      }
    }
  }

  Future<void> _enableDirectReceiverCryptor(
    String peerId,
    RTCRtpReceiver receiver,
    MediaStreamTrack track,
  ) async {
    final receiverId = receiver.receiverId;
    final receiverIds =
        _directCryptedReceiverIds.putIfAbsent(peerId, () => <String>{});
    if (!receiverIds.add(receiverId)) return;
    final keyProvider = _directKeyProviders[peerId];
    if (keyProvider == null) {
      receiverIds.remove(receiverId);
      throw StateError('Media encryption key is not initialized');
    }
    try {
      track.enabled = false;
      final cryptor =
          await frameCryptorFactory.createFrameCryptorForRtpReceiver(
        participantId: 'ghost:$peerId:$receiverId:receiver',
        receiver: receiver,
        algorithm: Algorithm.kAesGcm,
        keyProvider: keyProvider,
      );
      final keySelected = await cryptor.setKeyIndex(0);
      final enabled = keySelected && await cryptor.setEnabled(true);
      if (!enabled || !await cryptor.enabled) {
        await cryptor.dispose();
        throw StateError('WebRTC did not enable media frame decryption');
      }
      cryptor.onFrameCryptorStateChanged = (participantId, cryptoState) {
        if (cryptoState ==
                FrameCryptorState.FrameCryptorStateDecryptionFailed ||
            cryptoState == FrameCryptorState.FrameCryptorStateMissingKey ||
            cryptoState == FrameCryptorState.FrameCryptorStateInternalError) {
          unawaited(_handleCallFailure('Media frame decryption failed'));
        }
      };
      _directFrameCryptors.putIfAbsent(peerId, () => []).add(cryptor);
      track.enabled = true;
    } catch (_) {
      receiverIds.remove(receiverId);
      rethrow;
    }
  }

  Future<MediaStream> _getUserMedia(bool isVideo) async {
    final constraints = <String, dynamic>{
      'audio': {
        'echoCancellation': true,
        'noiseSuppression': true,
        'autoGainControl': true,
      },
      'video': isVideo
          ? {
              'facingMode': 'user',
              'width': {'ideal': 1280},
              'height': {'ideal': 720},
              'frameRate': {'ideal': 30},
            }
          : false,
    };
    return await navigator.mediaDevices.getUserMedia(constraints);
  }

  void _updateState(CallInfo newState) {
    state = newState;
  }

  void _startRingingTimeout() {
    _cancelRingingTimeout();
    _ringingTimeout = Timer(_ringingTimeoutDuration, () {
      if (state?.state == CallState.calling ||
          state?.state == CallState.ringing) {
        _handleCallFailure('Ringing timeout');
        unawaited(_sendHangup(state!.peerId).catchError((_) {}));
      }
    });
  }

  void _cancelRingingTimeout() {
    _ringingTimeout?.cancel();
    _ringingTimeout = null;
  }

  // -- Signaling send helpers (unified via rustService) --

  Future<void> _sendOffer(String peerId, RTCSessionDescription offer) async {
    await ref.read(groupCallsServiceProvider).sendSignaling(
          CallSignalingMessage(
            type: CallSignalType.offer,
            callId: _currentCallId!,
            fromPeerId: _myPeerId,
            toPeerId: peerId,
            payload: _isGroupCall ? _encodeGroupOffer(offer) : offer.sdp ?? '',
          ),
        );
  }

  Future<void> _sendAnswer(String peerId, RTCSessionDescription answer) async {
    await ref.read(groupCallsServiceProvider).sendSignaling(
          CallSignalingMessage(
            type: CallSignalType.answer,
            callId: _currentCallId!,
            fromPeerId: _myPeerId,
            toPeerId: peerId,
            payload: answer.sdp ?? '',
          ),
        );
  }

  Future<void> _sendIceCandidate(
      String peerId, RTCIceCandidate candidate) async {
    // candidate.candidate can be null for end-of-candidates; skip
    if (candidate.candidate == null) return;
    try {
      await ref.read(groupCallsServiceProvider).sendSignaling(
            CallSignalingMessage(
              type: CallSignalType.iceCandidate,
              callId: _currentCallId ?? state?.callId ?? 'unknown',
              fromPeerId: _myPeerId,
              toPeerId: peerId,
              payload: candidate.candidate!,
              sdpMid: candidate.sdpMid,
              sdpMLineIndex: candidate.sdpMLineIndex,
            ),
          );
    } catch (e) {
      final _ = e;
    }
  }

  Future<void> _sendHangup(String peerId) async {
    if (_currentCallId == null && state?.callId == null) return;
    await ref.read(groupCallsServiceProvider).sendSignaling(
          CallSignalingMessage(
            type: CallSignalType.hangup,
            callId: _currentCallId ?? state!.callId,
            fromPeerId: _myPeerId,
            toPeerId: peerId,
            payload: '',
          ),
        );
  }

  Future<void> _sendReject(String peerId) async {
    if (_currentCallId == null && state?.callId == null) return;
    await ref.read(groupCallsServiceProvider).sendSignaling(
          CallSignalingMessage(
            type: CallSignalType.reject,
            callId: _currentCallId ?? state!.callId,
            fromPeerId: _myPeerId,
            toPeerId: peerId,
            payload: '',
          ),
        );
  }

  Future<void> _sendScreenShareStart(String peerId) async {
    if (_currentCallId == null && state?.callId == null) return;
    await ref.read(groupCallsServiceProvider).sendSignaling(
          CallSignalingMessage(
            type: CallSignalType.screenShareStart,
            callId: _currentCallId ?? state!.callId,
            fromPeerId: _myPeerId,
            toPeerId: peerId,
            payload: '',
          ),
        );
  }

  Future<void> _sendScreenShareStop(String peerId) async {
    if (_currentCallId == null && state?.callId == null) return;
    await ref.read(groupCallsServiceProvider).sendSignaling(
          CallSignalingMessage(
            type: CallSignalType.screenShareStop,
            callId: _currentCallId ?? state!.callId,
            fromPeerId: _myPeerId,
            toPeerId: peerId,
            payload: '',
          ),
        );
  }

  // -- Signaling receive handlers --

  Future<void> _handleOffer(CallSignalingMessage msg) async {
    final groupEnvelope = _decodeGroupOffer(msg.payload);
    if (groupEnvelope != null) {
      try {
        await _handleGroupOffer(msg, groupEnvelope);
      } catch (error) {
        await ref.read(groupCallsServiceProvider).sendSignaling(
              CallSignalingMessage(
                type: CallSignalType.reject,
                callId: msg.callId,
                fromPeerId: _myPeerId,
                toPeerId: msg.fromPeerId,
                payload: 'invalid_or_unsupported_group_offer',
              ),
            );
      }
      return;
    }
    final activeCall = state;
    if (!_isGroupCall &&
        activeCall != null &&
        activeCall.callId == msg.callId &&
        activeCall.peerId == msg.fromPeerId &&
        _pc != null &&
        activeCall.state == CallState.connected) {
      try {
        await _pc!.setRemoteDescription(
            RTCSessionDescription(msg.payload, 'offer'));
        _cancelConnectionRecoveryTimer();
        for (final candidate
            in List<RTCIceCandidate>.from(_pendingRemoteCandidates)) {
          try {
            await _pc!.addCandidate(candidate);
          } catch (_) {
            // A candidate from the previous ICE generation may be stale.
          }
        }
        _pendingRemoteCandidates.clear();
        final answer = await _pc!.createAnswer();
        await _pc!.setLocalDescription(answer);
        await _sendAnswer(msg.fromPeerId, answer);
      } catch (error) {
        await _handleCallFailure('Call renegotiation failed');
      }
      return;
    }
    if (state != null) {
      // Busy — politely reject
      try {
        await ref.read(groupCallsServiceProvider).sendSignaling(
              CallSignalingMessage(
                type: CallSignalType.reject,
                callId: msg.callId,
                fromPeerId: _myPeerId,
                toPeerId: msg.fromPeerId,
                payload: 'busy',
              ),
            );
      } catch (e) {
        final _ = e;
      }
      return;
    }

    _currentCallId = msg.callId;
    _pendingOfferSdp = msg.payload;
    _pendingRemoteCandidates.clear();

    // Infer isVideo from SDP: if offer contains m=video, it's a video call.
    final isVideo = msg.payload.contains('m=video');

    try {
      _pc = await _createPeerConnection();
      _directKeyProviders[msg.fromPeerId] =
          await _createMediaKeyProvider(msg.fromPeerId);
      _setupPeerConnectionCallbacks(msg.fromPeerId);

      // Critical: setRemoteDescription BEFORE creating answer (and before adding local tracks,
      // but we defer local tracks until answerCall() to avoid prompting camera prematurely).
      await _pc!
          .setRemoteDescription(RTCSessionDescription(msg.payload, 'offer'));
      await _enableDirectReceiverCryptors(msg.fromPeerId, _pc!);

      // Drain any ICE that arrived early (before remoteDescription)
      for (final c in List<RTCIceCandidate>.from(_pendingRemoteCandidates)) {
        try {
          await _pc!.addCandidate(c);
        } catch (e) {
          final _ = e;
        }
      }
      _pendingRemoteCandidates.clear();

      final callInfo = CallInfo(
        callId: msg.callId,
        peerId: msg.fromPeerId,
        peerName: msg
            .fromPeerId, // resolver: contacts_provider can map to display name via UI
        isVideo: isVideo,
        isIncoming: true,
        state: CallState.ringing,
        peerConnection: _pc,
        startedAt: DateTime.now(),
        isSharingScreen: false,
        remoteIsSharingScreen: false,
      );
      _updateState(callInfo);
      _startRingingTimeout();
      _showIncomingCallNotification(callInfo);
    } catch (e) {
      await _handleCallFailure('Offer handling failed');
    }
  }

  Future<void> _handleAnswer(CallSignalingMessage msg) async {
    if (_isGroupCall) {
      if (msg.callId != _currentCallId) return;
      final link = _groupLinks[msg.fromPeerId];
      if (link == null) return;
      try {
        await link.peerConnection
            .setRemoteDescription(RTCSessionDescription(msg.payload, 'answer'));
        link.remoteDescriptionSet = true;
        await _enableGroupReceiverCryptors(link);
        await _drainGroupPendingCandidates(link);
        _cancelRingingTimeout();
        if (state != null && state!.state != CallState.connected) {
          _updateState(state!.copyWith(state: CallState.connected));
        }
      } catch (error) {
        await _removeGroupPeer(msg.fromPeerId);
      }
      return;
    }
    final current = state;
    if (current == null || current.callId != msg.callId) return;
    if (_pc == null) return;

    try {
      // Must set remote description to answer SDP
      await _pc!
          .setRemoteDescription(RTCSessionDescription(msg.payload, 'answer'));
      _cancelConnectionRecoveryTimer();
      await _enableDirectReceiverCryptors(current.peerId, _pc!);

      // Drain queued remote ICE candidates
      for (final c in List<RTCIceCandidate>.from(_pendingRemoteCandidates)) {
        try {
          await _pc!.addCandidate(c);
        } catch (e) {
          final _ = e;
        }
      }
      _pendingRemoteCandidates.clear();

      _cancelRingingTimeout();
      _updateState(current.copyWith(state: CallState.connected));
    } catch (e) {
      await _handleCallFailure('Failed to handle answer');
    }
  }

  Future<void> _handleIceCandidate(CallSignalingMessage msg) async {
    if (_isGroupCall) {
      if (msg.callId != _currentCallId || msg.payload.isEmpty) return;
      final link = _groupLinks[msg.fromPeerId];
      if (link == null) return;
      final candidate = RTCIceCandidate(
        msg.payload,
        msg.sdpMid,
        msg.sdpMLineIndex,
      );
      if (!link.remoteDescriptionSet) {
        link.pendingCandidates.add(candidate);
      } else {
        try {
          await link.peerConnection.addCandidate(candidate);
        } catch (error) {
          link.pendingCandidates.add(candidate);
        }
      }
      return;
    }
    final current = state;
    // Allow ICE for both our callId and pending incoming offer (before state created)
    if (msg.callId != _currentCallId && current?.callId != msg.callId) return;
    if (msg.payload.isEmpty) return;

    final candidate = RTCIceCandidate(
      msg.payload,
      msg.sdpMid,
      msg.sdpMLineIndex,
    );

    // If PC not ready or remote description not yet set, queue
    if (_pc == null) {
      _pendingRemoteCandidates.add(candidate);
      return;
    }
    final remoteDesc = await _pc!.getRemoteDescription();
    if (remoteDesc == null) {
      _pendingRemoteCandidates.add(candidate);
      return;
    }

    try {
      await _pc!.addCandidate(candidate);
    } catch (e) {
      // Queue for retry if state not stable yet
      _pendingRemoteCandidates.add(candidate);
    }
  }

  void _handleHangup(CallSignalingMessage msg) {
    if (_isGroupCall && msg.callId == _currentCallId) {
      unawaited(_removeGroupPeer(msg.fromPeerId));
      return;
    }
    if (state != null && state!.callId == msg.callId) {
      _cancelRingingTimeout();
      _cleanupInternal();
    } else if (_currentCallId == msg.callId) {
      _cleanupInternal();
    }
  }

  void _handleReject(CallSignalingMessage msg) {
    if (_isGroupCall && msg.callId == _currentCallId) {
      unawaited(_removeGroupPeer(msg.fromPeerId));
      return;
    }
    if (state != null && state!.callId == msg.callId) {
      _cancelRingingTimeout();
      _handleCallFailure('Call rejected');
    }
  }

  Future<void> _handleScreenShareStart(CallSignalingMessage msg) async {
    final current = state;
    if (current == null || current.callId != msg.callId) return;
    if (_pc == null) return;

    // Remote added a screen share track — we need to handle the new track
    // The remote peer will send an updated offer or we'll receive the track via onTrack
    _updateState(current.copyWith(remoteIsSharingScreen: true));
  }

  Future<void> _handleScreenShareStop(CallSignalingMessage msg) async {
    final current = state;
    if (current == null || current.callId != msg.callId) return;
    // Remote stopped screen share — their video track will be replaced back to camera
    // Our onTrack handler will receive the new camera track
    _updateState(current.copyWith(remoteIsSharingScreen: false));
  }

  Future<void> _handleCallFailure(String reason) async {
    final current = state;
    if (current != null) {
      _updateState(
          current.copyWith(state: CallState.failed, failureReason: reason));
      // Brief show failure before cleaning
      await Future.delayed(const Duration(seconds: 2));
    }
    await _cleanupInternal();
  }

  void _showIncomingCallNotification(CallInfo call) {
    // Fire-and-forget: UI ring + CallIncomingScreen remain authoritative.
    // ignore: unawaited_futures
    NotificationService.showIncomingCall(
      callerName: call.peerName,
      callId: call.callId,
      isVideo: call.isVideo,
      payload: 'call:${call.callId}:${call.peerId}',
    );
  }

  Future<void> startGroupCall(
    List<String> peerIds,
    String groupName,
    bool isVideo, {
    String? sessionCallId,
  }) async {
    if (state != null) {
      throw StateError('Call already in progress: ${state!.state}');
    }
    if (_myPeerId.isEmpty) {
      _myPeerId = await ref.read(rustServiceProvider).getMyPeerId();
      if (_myPeerId.isEmpty) throw StateError('Local peer ID not available');
      await ref.read(rustServiceProvider).ensureCallSubscription();
    }
    final peers = peerIds
        .map((id) => id.trim())
        .where((id) => id.isNotEmpty && id != _myPeerId)
        .toSet()
        .toList()
      ..sort();
    if (peers.isEmpty) throw ArgumentError('At least one remote peer is required');
    if (peers.length + 1 > maxGroupCallParticipants) {
      throw ArgumentError(
        'Group calls support up to $maxGroupCallParticipants participants total',
      );
    }
    if (peers.length == 1 && sessionCallId == null) {
      return startCall(peers.single, groupName, isVideo);
    }
    if (!await _ensurePermissions(isVideo)) {
      throw Exception(
          'Microphone${isVideo ? "/Camera" : ""} permission denied');
    }

    _isGroupCall = true;
    _groupCallAccepted = true;
    _groupRoster
      ..clear()
      ..addAll([_myPeerId, ...peers]..sort());
    _currentCallId = sessionCallId != null && sessionCallId.trim().isNotEmpty
        ? sessionCallId
        : 'group_${DateTime.now().millisecondsSinceEpoch}_${_myPeerId.hashCode}';
    final callId = _currentCallId!;

    try {
      _localStream = await _getUserMedia(isVideo);
      final firstPeer = peers.first;
      _updateState(CallInfo(
        callId: callId,
        peerId: firstPeer,
        peerName: groupName,
        isVideo: isVideo,
        isIncoming: false,
        state: CallState.calling,
        startedAt: DateTime.now(),
        localStream: _localStream,
      ));

      for (final peerId in peers) {
        await _createGroupOffer(peerId);
      }
      _pc = _groupLinks[firstPeer]?.peerConnection;
      if (_pc != null) {
        state = state!.copyWith(peerConnection: _pc);
      }
      _startRingingTimeout();
    } catch (error) {
      await _cleanupInternal(sendHangup: false);
      rethrow;
    }
  }

  static const _groupOfferPrefix = 'GHOST_GROUP_OFFER_V1:';

  String _encodeGroupOffer(RTCSessionDescription offer) {
    final envelope = jsonEncode({
      'sdp': offer.sdp ?? '',
      'roster': _groupRoster,
    });
    return '$_groupOfferPrefix${base64.encode(utf8.encode(envelope))}';
  }

  ({String sdp, List<String> roster})? _decodeGroupOffer(String payload) {
    if (!payload.startsWith(_groupOfferPrefix)) return null;
    try {
      final decoded = jsonDecode(
        utf8.decode(base64.decode(payload.substring(_groupOfferPrefix.length))),
      );
      if (decoded is! Map ||
          decoded['sdp'] is! String ||
          decoded['roster'] is! List) {
        throw const FormatException('Invalid group offer envelope');
      }
      final roster = (decoded['roster'] as List).cast<String>();
      if (roster.isEmpty ||
          roster.length > 8 ||
          roster.toSet().length != roster.length ||
          roster.any((id) => id.trim().isEmpty)) {
        throw const FormatException('Invalid group participant roster');
      }
      return (sdp: decoded['sdp'] as String, roster: roster);
    } on FormatException {
      rethrow;
    } catch (error) {
      throw FormatException('Invalid group offer envelope: $error');
    }
  }

  Future<void> _createGroupOffer(String peerId) async {
    if (_groupLinks.containsKey(peerId)) return;
    final peerConnection = await _createPeerConnection();
    final link = _GroupPeerLink(peerId, peerConnection);
    _groupLinks[peerId] = link;
    try {
      link.keyProvider = await _createMediaKeyProvider(peerId);
      _setupGroupPeerCallbacks(link);
      final stream = _localStream;
      if (stream == null) throw StateError('Local call stream is unavailable');
      for (final track in stream.getTracks()) {
        await peerConnection.addTrack(track, stream);
      }
      link.localTracksAdded = true;
      await _enableSenderFrameCryptors(
        peerId,
        peerConnection,
        link.keyProvider!,
        link.frameCryptors,
        onEncryptionFailure: () => unawaited(_removeGroupPeer(peerId)),
      );
      final isVideo = state?.isVideo ?? false;
      final offer = await peerConnection.createOffer({
        'offerToReceiveVideo': isVideo ? 1 : 0,
        'offerToReceiveAudio': 1,
      });
      await peerConnection.setLocalDescription(offer);
      await ref.read(groupCallsServiceProvider).sendSignaling(
            CallSignalingMessage(
              type: CallSignalType.offer,
              callId: _currentCallId!,
              fromPeerId: _myPeerId,
              toPeerId: peerId,
              payload: _encodeGroupOffer(offer),
            ),
          );
    } catch (_) {
      await _removeGroupPeer(peerId);
      rethrow;
    }
  }

  Future<void> _handleGroupOffer(
    CallSignalingMessage msg,
    ({String sdp, List<String> roster}) envelope,
  ) async {
    final roster = envelope.roster;
    if (!roster.contains(_myPeerId) || !roster.contains(msg.fromPeerId)) {
      throw const FormatException('Group offer roster does not include sender/receiver');
    }
    if (state != null &&
        (!_isGroupCall ||
            state!.callId != msg.callId ||
            !_sameRoster(roster, _groupRoster))) {
      await _sendReject(msg.fromPeerId);
      return;
    }
    if (state == null) {
      _isGroupCall = true;
      _groupCallAccepted = false;
      _groupRoster
        ..clear()
        ..addAll(roster);
      _currentCallId = msg.callId;
    }
    final existingLink = _groupLinks[msg.fromPeerId];
    if (existingLink != null) {
      if (!_groupCallAccepted) return;
      await existingLink.peerConnection
          .setRemoteDescription(RTCSessionDescription(envelope.sdp, 'offer'));
      existingLink.remoteDescriptionSet = true;
      await _drainGroupPendingCandidates(existingLink);
      final answer = await existingLink.peerConnection.createAnswer();
      await existingLink.peerConnection.setLocalDescription(answer);
      await ref.read(groupCallsServiceProvider).sendSignaling(
            CallSignalingMessage(
              type: CallSignalType.answer,
              callId: _currentCallId!,
              fromPeerId: _myPeerId,
              toPeerId: msg.fromPeerId,
              payload: answer.sdp ?? '',
            ),
          );
      _cancelGroupPeerRecoveryTimer(existingLink);
      return;
    }

    final peerConnection = await _createPeerConnection();
    final link = _GroupPeerLink(msg.fromPeerId, peerConnection);
    _groupLinks[msg.fromPeerId] = link;
    try {
      link.keyProvider = await _createMediaKeyProvider(msg.fromPeerId);
      _setupGroupPeerCallbacks(link);
      await peerConnection
          .setRemoteDescription(RTCSessionDescription(envelope.sdp, 'offer'));
      link.remoteDescriptionSet = true;
      await _enableGroupReceiverCryptors(link);
      await _drainGroupPendingCandidates(link);
      if (state == null) {
        _pc = peerConnection;
        final isVideo = envelope.sdp.contains('m=video');
        final incoming = CallInfo(
          callId: msg.callId,
          peerId: msg.fromPeerId,
          peerName: msg.fromPeerId,
          isVideo: isVideo,
          isIncoming: true,
          state: CallState.ringing,
          peerConnection: peerConnection,
          startedAt: DateTime.now(),
        );
        _updateState(incoming);
        _startRingingTimeout();
        _showIncomingCallNotification(incoming);
      } else if (_groupCallAccepted) {
        await _answerGroupLink(link);
      }
    } catch (_) {
      await _removeGroupPeer(msg.fromPeerId);
      rethrow;
    }
  }

  bool _sameRoster(List<String> left, List<String> right) {
    if (left.length != right.length) return false;
    final a = [...left]..sort();
    final b = [...right]..sort();
    for (var i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }

  Future<void> _drainGroupPendingCandidates(_GroupPeerLink link) async {
    for (final candidate in List<RTCIceCandidate>.from(link.pendingCandidates)) {
      try {
        await link.peerConnection.addCandidate(candidate);
      } catch (_) {
        // Candidates from a superseded ICE generation can be safely discarded.
      }
    }
    link.pendingCandidates.clear();
  }

  void _cancelGroupPeerRecoveryTimer(_GroupPeerLink link) {
    link.recoveryTimer?.cancel();
    link.recoveryTimer = null;
  }

  void _scheduleGroupPeerRecovery(
    _GroupPeerLink link, {
    Duration delay = const Duration(seconds: 8),
  }) {
    link.recoveryTimer?.cancel();
    link.recoveryTimer = Timer(delay, () {
      if (!identical(_groupLinks[link.peerId], link)) return;

      final connectionState = link.peerConnection.connectionState;
      final iceState = link.peerConnection.iceConnectionState;
      final stillUnhealthy =
          connectionState ==
              RTCPeerConnectionState.RTCPeerConnectionStateFailed ||
          connectionState ==
              RTCPeerConnectionState.RTCPeerConnectionStateDisconnected ||
          iceState == RTCIceConnectionState.RTCIceConnectionStateFailed ||
          iceState ==
              RTCIceConnectionState.RTCIceConnectionStateDisconnected;
      if (!stillUnhealthy) return;

      if (state?.state == CallState.connected &&
          _myPeerId.compareTo(link.peerId) < 0 &&
          !link.iceRestartAttempted) {
        link.iceRestartAttempted = true;
        unawaited(_restartGroupPeerIce(link));
        return;
      }

      // Exactly one side is allowed to originate an ICE-restart offer.
      if (state?.state == CallState.connected &&
          _myPeerId.compareTo(link.peerId) > 0 &&
          !link.waitingForRemoteIceRestart) {
        link.waitingForRemoteIceRestart = true;
        _scheduleGroupPeerRecovery(
          link,
          delay: const Duration(seconds: 20),
        );
        return;
      }

      unawaited(_removeGroupPeer(link.peerId));
    });
  }

  Future<void> _restartGroupPeerIce(_GroupPeerLink link) async {
    try {
      await link.peerConnection.restartIce();
      if (!identical(_groupLinks[link.peerId], link)) return;

      final isVideo = state?.isVideo ?? false;
      final offer = await link.peerConnection.createOffer({
        'iceRestart': true,
        'offerToReceiveVideo': isVideo ? 1 : 0,
        'offerToReceiveAudio': 1,
      });
      await link.peerConnection.setLocalDescription(offer);
      await _sendOffer(link.peerId, offer);
      _scheduleGroupPeerRecovery(
        link,
        delay: const Duration(seconds: 15),
      );
    } catch (_) {
      if (identical(_groupLinks[link.peerId], link)) {
        _scheduleGroupPeerRecovery(
          link,
          delay: const Duration(seconds: 10),
        );
      }
    }
  }

  void _setupGroupPeerCallbacks(_GroupPeerLink link) {
    final peerConnection = link.peerConnection;
    peerConnection.onIceCandidate = (candidate) {
      if (candidate.candidate != null && candidate.candidate!.isNotEmpty) {
        unawaited(_sendIceCandidate(link.peerId, candidate));
      }
    };
    peerConnection.onTrack = (event) {
      unawaited(_enableGroupReceiverFrameCryptor(link, event).catchError(
        (Object error, StackTrace stackTrace) {
          unawaited(_removeGroupPeer(link.peerId));
        },
      ));
      if (event.streams.isNotEmpty) {
        link.remoteStream = event.streams.first;
        final current = state;
        if (current != null) {
          final remoteStreams = Map<String, MediaStream>.from(
            current.remoteStreams,
          )..[link.peerId] = link.remoteStream!;
          _updateState(current.copyWith(
            remoteStream: current.remoteStream ?? link.remoteStream,
            remoteStreams: remoteStreams,
          ));
        }
      }
    };
    peerConnection.onConnectionState = (rtcState) {
      if (rtcState ==
          RTCPeerConnectionState.RTCPeerConnectionStateConnected) {
        _cancelGroupPeerRecoveryTimer(link);
        link.iceRestartAttempted = false;
        link.waitingForRemoteIceRestart = false;
        _cancelRingingTimeout();
        if (state != null && state!.state != CallState.connected) {
          _updateState(state!.copyWith(state: CallState.connected));
        }
      } else if (rtcState ==
              RTCPeerConnectionState.RTCPeerConnectionStateFailed ||
          rtcState ==
              RTCPeerConnectionState.RTCPeerConnectionStateDisconnected) {
        _scheduleGroupPeerRecovery(link);
      }
    };
    peerConnection.onIceConnectionState = (iceState) {
      if (iceState == RTCIceConnectionState.RTCIceConnectionStateFailed ||
          iceState ==
              RTCIceConnectionState.RTCIceConnectionStateDisconnected) {
        _scheduleGroupPeerRecovery(link);
      } else if (iceState ==
              RTCIceConnectionState.RTCIceConnectionStateConnected ||
          iceState == RTCIceConnectionState.RTCIceConnectionStateCompleted) {
        _cancelGroupPeerRecoveryTimer(link);
        link.iceRestartAttempted = false;
        link.waitingForRemoteIceRestart = false;
      }
    };
  }

  Future<void> _enableGroupReceiverFrameCryptor(
    _GroupPeerLink link,
    RTCTrackEvent event,
  ) async {
    final receiver = event.receiver;
    final keyProvider = link.keyProvider;
    if (receiver == null || keyProvider == null) {
      throw StateError('Group receiver has no key context; refusing media');
    }
    await _enableGroupReceiverCryptor(link, receiver, event.track);
  }

  Future<void> _enableGroupReceiverCryptors(_GroupPeerLink link) async {
    for (final receiver in await link.peerConnection.getReceivers()) {
      final track = receiver.track;
      if (track != null) {
        await _enableGroupReceiverCryptor(link, receiver, track);
      }
    }
  }

  Future<void> _enableGroupReceiverCryptor(
    _GroupPeerLink link,
    RTCRtpReceiver receiver,
    MediaStreamTrack track,
  ) async {
    final keyProvider = link.keyProvider;
    if (keyProvider == null) {
      throw StateError('Group receiver has no key context; refusing media');
    }
    if (!link.cryptedReceiverIds.add(receiver.receiverId)) return;
    try {
      track.enabled = false;
      final cryptor =
          await frameCryptorFactory.createFrameCryptorForRtpReceiver(
        participantId: 'ghost:${link.peerId}:${receiver.receiverId}:receiver',
        receiver: receiver,
        algorithm: Algorithm.kAesGcm,
        keyProvider: keyProvider,
      );
      final selected = await cryptor.setKeyIndex(0);
      final enabled = selected && await cryptor.setEnabled(true);
      if (!enabled || !await cryptor.enabled) {
        await cryptor.dispose();
        throw StateError('WebRTC did not enable group frame decryption');
      }
      cryptor.onFrameCryptorStateChanged = (participantId, cryptoState) {
        if (cryptoState ==
                FrameCryptorState.FrameCryptorStateDecryptionFailed ||
            cryptoState == FrameCryptorState.FrameCryptorStateMissingKey ||
            cryptoState == FrameCryptorState.FrameCryptorStateInternalError) {
          unawaited(_removeGroupPeer(link.peerId));
        }
      };
      link.frameCryptors.add(cryptor);
      track.enabled = true;
    } catch (_) {
      link.cryptedReceiverIds.remove(receiver.receiverId);
      rethrow;
    }
  }

  Future<void> _answerGroupLink(_GroupPeerLink link) async {
    if (!link.remoteDescriptionSet) return;
    final stream = _localStream ?? await _getUserMedia(state?.isVideo ?? false);
    _localStream = stream;
    if (!link.localTracksAdded) {
      for (final track in stream.getTracks()) {
        await link.peerConnection.addTrack(track, stream);
      }
      link.localTracksAdded = true;
      final keyProvider = link.keyProvider;
      if (keyProvider == null) throw StateError('Group media key unavailable');
      await _enableSenderFrameCryptors(
        link.peerId,
        link.peerConnection,
        keyProvider,
        link.frameCryptors,
        onEncryptionFailure: () => unawaited(_removeGroupPeer(link.peerId)),
      );
    }
    final answer = await link.peerConnection.createAnswer();
    await link.peerConnection.setLocalDescription(answer);
    await ref.read(groupCallsServiceProvider).sendSignaling(
          CallSignalingMessage(
            type: CallSignalType.answer,
            callId: _currentCallId!,
            fromPeerId: _myPeerId,
            toPeerId: link.peerId,
            payload: answer.sdp ?? '',
          ),
        );
  }

  Future<void> _answerGroupCall() async {
    _groupCallAccepted = true;
    _localStream = await _getUserMedia(state!.isVideo);
    for (final link in _groupLinks.values.toList()) {
      await _answerGroupLink(link);
    }
    final current = state!;
    _updateState(current.copyWith(
      state: CallState.connected,
      localStream: _localStream,
      peerConnection: _pc,
    ));
    await _connectGroupMeshPeers();
  }

  Future<void> _connectGroupMeshPeers() async {
    for (final peerId in _groupRoster) {
      if (peerId == _myPeerId ||
          _groupLinks.containsKey(peerId) ||
          _myPeerId.compareTo(peerId) >= 0) {
        continue;
      }
      await _createGroupOffer(peerId);
    }
  }

  Future<void> _removeGroupPeer(String peerId) async {
    final link = _groupLinks.remove(peerId);
    if (link == null) return;
    _cancelGroupPeerRecoveryTimer(link);
    link.recoveryTimer?.cancel();
    link.recoveryTimer = null;
    _screenSenders.remove(peerId);
    _originalVideoTracks.remove(peerId);
    for (final cryptor in link.frameCryptors) {
      await cryptor.dispose();
    }
    await link.keyProvider?.dispose();
    await link.peerConnection.close();
    await link.remoteStream?.dispose();
    final current = state;
    if (current == null) return;
    final remoteStreams = Map<String, MediaStream>.from(current.remoteStreams)
      ..remove(peerId);
    if (_groupLinks.isEmpty) {
      await _cleanupInternal(sendHangup: false);
    } else {
      _updateState(current.copyWith(
        remoteStream:
            remoteStreams.isEmpty ? null : remoteStreams.values.first,
        clearRemoteStream: remoteStreams.isEmpty,
        remoteStreams: remoteStreams,
      ));
    }
  }

  bool _isSharingScreen = false;
  MediaStream? _screenShareStream;

  bool get isSharingScreen => _isSharingScreen;

  /// Start or stop screen sharing with proper WebRTC renegotiation.
  ///
  /// Desktop/Web and Android use flutter_webrtc's native display capturer.
  ///
  /// When starting: captures screen, replaces video track, sends offer.
  /// When stopping: restores camera track, sends offer.
  Future<void> toggleScreenShare(bool enable) async {
    final current = state;
    if (current == null || _pc == null) throw StateError('No active call');
    if (!current.isVideo) {
      throw StateError('Screen sharing requires a video call');
    }
    if (enable == _isSharingScreen) return;

    if (!enable) {
      await _stopScreenShare();
      return;
    }

    await _startScreenShare();
  }

  Future<void> _startScreenShare() async {
    final current = state;
    if (current == null || _pc == null) throw StateError('No active call');

    try {
      // Capture screen — platform-specific
      MediaStream? displayStream;
      if (kIsWeb ||
          Platform.isWindows ||
          Platform.isLinux ||
          Platform.isMacOS) {
        // Desktop/Web: standard getDisplayMedia
        final Map<String, dynamic> constraints = {
          'audio': true, // Include system audio if available
          'video': {
            'width': {'ideal': 1920},
            'height': {'ideal': 1080},
            'frameRate': {'ideal': 30},
            'cursor': 'always',
            'displaySurface': 'monitor', // 'window' | 'browser' | 'monitor'
          },
        };
        displayStream =
            await navigator.mediaDevices.getDisplayMedia(constraints);
      } else if (Platform.isAndroid) {
        // flutter_webrtc owns the Android MediaProjection capturer. Its native
        // getDisplayMedia path wires ScreenCapturerAndroid into a VideoSource
        // CapturerObserver and a Dart-visible VideoTrack.
        displayStream = await navigator.mediaDevices.getDisplayMedia({
          'audio': false,
          'video': {
            'width': {'ideal': 1920},
            'height': {'ideal': 1080},
            'frameRate': {'ideal': 30},
          },
        });
      } else if (Platform.isIOS) {
        throw UnsupportedError(
          'iOS screen sharing requires a ReplayKit broadcast extension; '
          'no native track source is configured.',
        );
      } else {
        throw UnsupportedError('Screen share not supported on this platform');
      }

      final videoTracks = displayStream.getVideoTracks();
      if (videoTracks.isEmpty) {
        throw Exception('No display video track captured');
      }

      final screenTrack = videoTracks.first;

      // Listen for track end (user clicks "Stop Sharing" in browser/chrome)
      screenTrack.onEnded = () {
        unawaited(_stopScreenShare());
      };

      final connections = _isGroupCall
          ? _groupLinks.values
              .map((link) => (link.peerId, link.peerConnection))
              .toList()
          : <(String, RTCPeerConnection)>[
              (current.peerId, _pc!),
            ];
      for (final (peerId, peerConnection) in connections) {
        final senders = await peerConnection.getSenders();
        RTCRtpSender? sender;
        for (final candidate in senders) {
          if (candidate.track?.kind == 'video') {
            sender = candidate;
            break;
          }
        }
        if (sender == null) {
          throw StateError(
            'No video sender for $peerId; screen sharing requires a video call',
          );
        }
        _screenSenders[peerId] = sender;
        final originalTrack = sender.track;
        if (originalTrack != null) {
          _originalVideoTracks[peerId] = originalTrack;
        }
        await sender.replaceTrack(screenTrack);
      }
      // Store the stream for cleanup
      _screenShareStream = displayStream;

      // Renegotiate: create offer with new track
      for (final (peerId, peerConnection) in connections) {
        final offer = await peerConnection.createOffer({
          'offerToReceiveVideo': 1,
          'offerToReceiveAudio': 1,
        });
        await peerConnection.setLocalDescription(offer);
        await _sendOffer(peerId, offer);
        await _sendScreenShareStart(peerId);
      }

      _isSharingScreen = true;
      _updateState(current.copyWith(isSharingScreen: true));
    } catch (e) {
      // Cleanup on failure
      for (final entry in _screenSenders.entries) {
        final original = _originalVideoTracks[entry.key];
        if (original != null) {
          try {
            await entry.value.replaceTrack(original);
          } catch (rollbackError) {
            final _ = rollbackError;
          }
        }
      }
      await _cleanupScreenShare();
      _screenSenders.clear();
      _originalVideoTracks.clear();
      if (e is UnsupportedError) rethrow;
      throw Exception('Screen-share failed: $e');
    }
  }

  Future<void> _stopScreenShare() async {
    final current = state;
    if (current == null || _pc == null) return;

    try {
      // Stop screen share stream
      await _cleanupScreenShare();

      // Restore original camera track if we have one
      for (final entry in _screenSenders.entries) {
        final original = _originalVideoTracks[entry.key];
        if (original != null) await entry.value.replaceTrack(original);
      }

      final connections = _isGroupCall
          ? _groupLinks.values
              .map((link) => (link.peerId, link.peerConnection))
              .toList()
          : <(String, RTCPeerConnection)>[
              (current.peerId, _pc!),
            ];
      for (final (peerId, peerConnection) in connections) {
        final offer = await peerConnection.createOffer({
          'offerToReceiveVideo': 1,
          'offerToReceiveAudio': 1,
        });
        await peerConnection.setLocalDescription(offer);
        await _sendOffer(peerId, offer);
        await _sendScreenShareStop(peerId);
      }

      _isSharingScreen = false;
      _screenSenders.clear();
      _originalVideoTracks.clear();
      _updateState(current.copyWith(isSharingScreen: false));
    } catch (e) {
      // Force cleanup even on error
      await _cleanupScreenShare();
      _isSharingScreen = false;
      _screenSenders.clear();
      _originalVideoTracks.clear();
      _updateState(current.copyWith());
    }
  }

  Future<void> _cleanupScreenShare() async {
    if (_screenShareStream != null) {
      for (final track in _screenShareStream!.getTracks()) {
        try {
          await track.stop();
        } catch (e) {
          final _ = e;
        }
      }
      await _screenShareStream!.dispose();
      _screenShareStream = null;
    }
  }

  // ---------------------------------------------------------------------------
  // Cleanup
  // ---------------------------------------------------------------------------

  Future<void> _cleanup() async {
    await _signalingSub?.cancel();
    _signalingSub = null;
    await _cleanupInternal();
  }

  Future<void> _cleanupInternal({bool sendHangup = false}) async {
    if (_isCleaning) return;
    _isCleaning = true;
    _cancelRingingTimeout();
    _cancelConnectionRecoveryTimer();
    _pendingRemoteCandidates.clear();
    _pendingOfferSdp = null;
    for (final link in _groupLinks.values.toList()) {
      _cancelGroupPeerRecoveryTimer(link);
      for (final cryptor in link.frameCryptors) {
        try {
          await cryptor.dispose();
        } catch (error) {
          final _ = error;
        }
      }
      try {
        await link.keyProvider?.dispose();
      } catch (error) {
        final _ = error;
      }
      try {
        await link.peerConnection.close();
      } catch (error) {
        final _ = error;
      }
      try {
        await link.remoteStream?.dispose();
      } catch (error) {
        final _ = error;
      }
    }
    _groupLinks.clear();
    for (final cryptors in _directFrameCryptors.values) {
      for (final cryptor in cryptors) {
        try {
          await cryptor.dispose();
        } catch (error) {
          final _ = error;
        }
      }
    }
    _directFrameCryptors.clear();
    for (final keyProvider in _directKeyProviders.values) {
      try {
        await keyProvider.dispose();
      } catch (error) {
        final _ = error;
      }
    }
    _directKeyProviders.clear();
    _directCryptedReceiverIds.clear();
    await _cleanupScreenShare();
    _screenSenders.clear();
    _originalVideoTracks.clear();
    _isSharingScreen = false;
    try {
      // Stop all tracks before disposing streams (required on some platforms)
      for (final track in _localStream?.getTracks() ?? <MediaStreamTrack>[]) {
        try {
          await track.stop();
        } catch (e) {
          final _ = e;
        }
      }
      for (final track in _remoteStream?.getTracks() ?? <MediaStreamTrack>[]) {
        try {
          await track.stop();
        } catch (e) {
          final _ = e;
        }
      }
      await _localStream?.dispose();
      await _remoteStream?.dispose();
    } catch (e) {
      final _ = e;
    }
    _localStream = null;
    _remoteStream = null;
    try {
      await _pc?.close();
    } catch (e) {
      final _ = e;
    }
    _pc = null;
    _currentCallId = null;
    _directIceRestartAttempted = false;
    _waitingForRemoteIceRestart = false;
    _isGroupCall = false;
    _groupCallAccepted = false;
    _groupRoster.clear();
    _remoteStream = null;
    _isCleaning = false;
    // Defer state nulling to avoid re-entrancy during _handle* callbacks
    state = null;
  }
}
