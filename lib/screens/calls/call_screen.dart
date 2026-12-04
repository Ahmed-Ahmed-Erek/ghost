import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart';
import 'package:ghost_sovereign/src/generated/l10n/app_localizations.dart';
import 'package:ghost_sovereign/providers/call_provider.dart';
import 'package:ghost_sovereign/src/calls/call_manager.dart';
import 'package:ghost_sovereign/src/calls/group_call_manager.dart';

/// Production call screen — single source of truth is [CallNotifier].
/// No duplicate getUserMedia; all media/peer-connection lifecycle lives in provider.
/// Supports incoming (ringing) and outgoing (calling) flows, respects audio-only,
/// and handles permission denial without black screen.
class CallScreen extends ConsumerStatefulWidget {
  final String peerId;
  final String peerName;
  final String? groupId;
  final String? groupCallId;
  final List<String> groupPeerIds;
  final bool isVideo;
  final bool isIncoming; // if true, screen is opened for incoming ring

  const CallScreen({
    super.key,
    required this.peerId,
    required this.peerName,
    this.groupId,
    this.groupCallId,
    this.groupPeerIds = const [],
    this.isVideo = false,
    this.isIncoming = false,
  });

  @override
  ConsumerState<CallScreen> createState() => _CallScreenState();
}

class _CallScreenState extends ConsumerState<CallScreen> {
  final RTCVideoRenderer _localRenderer = RTCVideoRenderer();
  final RTCVideoRenderer _remoteRenderer = RTCVideoRenderer();
  bool _renderersInitialized = false;
  bool _isMuted = false;
  bool _isSpeakerOn = false;
  bool _cameraOff = false;
  bool _isSharing = false;
  bool _remoteIsSharing = false;
  late final CallManager _callManager;
  late final GroupCallManager _groupCallManager;

  @override
  void initState() {
    super.initState();
    _callManager = CallManager(ref.read(callProvider.notifier));
    _groupCallManager = GroupCallManager(ref.read(callProvider.notifier));
    _initRenderers();
    // Start or attach to call after first frame so provider is ready.
    WidgetsBinding.instance.addPostFrameCallback((_) => _attachCall());
  }

  Future<void> _initRenderers() async {
    await _localRenderer.initialize();
    await _remoteRenderer.initialize();
    if (mounted) setState(() => _renderersInitialized = true);
  }

  Future<void> _attachCall() async {
    final strings = AppLocalizations.of(context)!;
    final existing = ref.read(callProvider);
    // Attach to an existing direct call or the matching group session rather
    // than creating a second mesh when its incoming WebRTC offer arrived first.
    final matchesGroupSession =
        widget.groupCallId != null && existing?.callId == widget.groupCallId;
    if (existing != null &&
        (existing.peerId == widget.peerId || matchesGroupSession)) {
      await _applyDefaultAudioRoute(existing.isVideo);
      _bindStreams(existing);
      return;
    }
    if (widget.groupId != null) {
      try {
        await _groupCallManager.startCall(
          widget.groupPeerIds,
          widget.peerName,
          widget.isVideo,
          sessionCallId: widget.groupCallId,
        );
        final activeCall = ref.read(callProvider);
        if (activeCall != null) {
          await _applyDefaultAudioRoute(activeCall.isVideo);
        }
      } catch (e) {
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(strings.groupCallFailed(e.toString())), backgroundColor: Colors.red),
        );
        Navigator.of(context).pop();
      }
      return;
    }
    // Outgoing: initiate call via provider. Incoming view without existing state is error.
    if (!widget.isIncoming) {
      try {
        await _callManager.startCall(
          widget.peerId,
          widget.peerName,
          widget.isVideo,
        );
        final activeCall = ref.read(callProvider);
        if (activeCall != null) {
          await _applyDefaultAudioRoute(activeCall.isVideo);
        }
      } catch (e) {
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(strings.callFailedDetails(e.toString())), backgroundColor: Colors.red),
        );
        Navigator.of(context).pop();
      }
    }
  }

  Future<void> _applyDefaultAudioRoute(bool isVideo) async {
    final useSpeakerphone = isVideo;
    await ref.read(callProvider.notifier).setSpeakerphone(useSpeakerphone);
    if (mounted) {
      setState(() => _isSpeakerOn = useSpeakerphone);
    }
  }

  void _bindStreams(CallInfo? call) {
    if (!_renderersInitialized) return;
    // Local: only assign if isVideo (audio-only calls keep renderer empty)
    final local = call?.localStream;
    if (local != null && call!.isVideo) {
      if (_localRenderer.srcObject != local) {
        _localRenderer.srcObject = local;
      }
    } else {
      if (_localRenderer.srcObject != null) _localRenderer.srcObject = null;
    }
    final remote = call?.remoteStream;
    if (remote != null) {
      if (_remoteRenderer.srcObject != remote) {
        _remoteRenderer.srcObject = remote;
      }
    } else {
      if (_remoteRenderer.srcObject != null) _remoteRenderer.srcObject = null;
    }
  }

  Future<void> _handleHangup() async {
    try {
      await _callManager.endCall();
    } finally {
      if (mounted) Navigator.of(context).pop();
    }
  }

  @override
  void dispose() {
    // Do not dispose streams/pc here — provider owns lifecycle. Just detach renderers.
    _localRenderer.srcObject = null;
    _remoteRenderer.srcObject = null;
    _localRenderer.dispose();
    _remoteRenderer.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final call = ref.watch(callProvider);
    final strings = AppLocalizations.of(context)!;

    // Listen for stream updates to bind renderers
    ref.listen<CallInfo?>(callProvider, (_, next) {
      _bindStreams(next);
      // Auto-pop when call ended/failed/rejected and no longer active
      if (next == null && mounted) {
        // Small delay so user sees failure reason if any
        Future.delayed(const Duration(milliseconds: 300), () {
          if (context.mounted && ref.read(callProvider) == null) {
            Navigator.of(context).maybePop();
          }
        });
      }
    });

    // Bind immediately if already have stream (first build after provider change)
    if (_renderersInitialized) _bindStreams(call);

    final isVideo = call?.isVideo ?? widget.isVideo;
    final stateLabel = _stateLabel(call);
    final showRemoteVideo = isVideo && call?.remoteStream != null && _renderersInitialized;
    final remoteStreams = call?.remoteStreams ?? const <String, MediaStream>{};
    final showGroupVideo = showRemoteVideo && remoteStreams.length > 1;
    final showLocalPreview = isVideo && call?.localStream != null && _renderersInitialized && call?.state != CallState.failed;

    // Listen for screen share state changes
    ref.listen<bool>(callProvider.select((c) => c?.isSharingScreen ?? false), (_, isSharing) {
      if (mounted) setState(() => _isSharing = isSharing);
    });
    ref.listen<bool>(callProvider.select((c) => c?.remoteIsSharingScreen ?? false), (_, isSharing) {
      if (mounted) setState(() => _remoteIsSharing = isSharing);
    });

    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, result) async {
        if (didPop) return;
        await _callManager.endCall();
        if (context.mounted) Navigator.of(context).pop();
      },
      child: Scaffold(
        backgroundColor: Colors.black,
        body: Stack(
          children: [
            // Remote video fills background if present
            if (showRemoteVideo)
              Positioned.fill(
                child: showGroupVideo
                    ? _groupCallManager.buildVideoGrid(
                        remoteStreams: remoteStreams,
                        isVideo: isVideo,
                      )
                    : RTCVideoView(
                        _remoteRenderer,
                        objectFit:
                            RTCVideoViewObjectFit.RTCVideoViewObjectFitCover,
                      ),
              )
            else
              Positioned.fill(
                child: Container(
                  decoration: const BoxDecoration(
                    gradient: LinearGradient(begin: Alignment.topCenter, end: Alignment.bottomCenter, colors: [Color(0xFF0f172a), Colors.black]),
                  ),
                ),
              ),

            // Local preview PiP
            if (showLocalPreview)
              Positioned(
                right: 16,
                top: 60,
                width: 110,
                height: 160,
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(12),
                  child: RTCVideoView(_localRenderer, mirror: true, objectFit: RTCVideoViewObjectFit.RTCVideoViewObjectFitCover),
                ),
              ),

            // Center info + controls
            Center(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  CircleAvatar(
                    radius: 44,
                    backgroundColor: Colors.white12,
                    child: Text(
                      (call?.peerName ?? widget.peerName).isNotEmpty ? (call?.peerName ?? widget.peerName)[0].toUpperCase() : '?',
                      style: const TextStyle(fontSize: 32, color: Colors.white),
                    ),
                  ),
                  const SizedBox(height: 18),
                  Text(
                    call?.peerName ?? widget.peerName,
                    style: const TextStyle(color: Colors.white, fontSize: 26, fontWeight: FontWeight.w600),
                  ),
                  const SizedBox(height: 8),
                  Text(
                    stateLabel,
                    style: TextStyle(color: call?.state == CallState.failed ? Colors.redAccent : Colors.white70, fontSize: 16),
                  ),
if (call?.failureReason != null) ...[
                      const SizedBox(height: 6),
                      Text(call!.failureReason!, style: const TextStyle(color: Colors.redAccent, fontSize: 12)),
                    ],
                    // Remote screen share indicator
                    if (_remoteIsSharing) ...[
                      const SizedBox(height: 12),
                      Container(
                        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
                        decoration: BoxDecoration(
                          color: Colors.blue.withValues(alpha: 0.2),
                          borderRadius: BorderRadius.circular(20),
                          border: Border.all(color: Colors.blue, width: 1),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            const Icon(Icons.screen_share, color: Colors.blue, size: 18),
                            const SizedBox(width: 8),
                            Text(
                              strings.peerSharingScreen(call?.peerName ?? strings.peer),
                              style: const TextStyle(color: Colors.white, fontSize: 14, fontWeight: FontWeight.w500),
                            ),
                          ],
                        ),
                      ),
                    ],
                    const SizedBox(height: 36),

                  // Incoming ringing: show Accept/Reject
                  if (call?.isIncoming == true && call?.state == CallState.ringing)
                    Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        _buildCallButton(
                          Icons.call,
                          Colors.green.shade900,
                          strings.acceptCall,
                          () => _callManager.answerCall(accept: true),
                        ),
                        const SizedBox(width: 32),
                        _buildCallButton(
                          Icons.call_end,
                          Colors.red.shade900,
                          strings.rejectCall,
                          () => _callManager.answerCall(accept: false),
                        ),
                      ],
                    )
                  else
                    Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        _buildCallButton(Icons.mic, _isMuted ? Colors.red.shade900 : Colors.white24, _isMuted ? strings.unmuteMicrophone : strings.muteMicrophone, () async {
                          await ref.read(callProvider.notifier).toggleMute();
                          setState(() => _isMuted = !_isMuted);
                        }),
                        const SizedBox(width: 16),
                        if (isVideo) ...[
                          _buildCallButton(Icons.videocam, _cameraOff ? Colors.red.shade900 : Colors.white24, _cameraOff ? strings.turnCameraOn : strings.turnCameraOff, () async {
                            await ref.read(callProvider.notifier).toggleCamera();
                            setState(() => _cameraOff = !_cameraOff);
                          }),
                          const SizedBox(width: 16),
                          _buildCallButton(Icons.cameraswitch, Colors.white24, strings.switchCamera, () => ref.read(callProvider.notifier).switchCamera()),
                          const SizedBox(width: 16),
                        ],
                        _buildCallButton(Icons.volume_up, _isSpeakerOn ? Colors.blue.shade900 : Colors.white24, strings.speakerphone, () async {
                          final next = !_isSpeakerOn;
                          await ref.read(callProvider.notifier).setSpeakerphone(next);
                          setState(() => _isSpeakerOn = next);
                        }),
                        const SizedBox(width: 16),
                        if (isVideo) ...[
                          // Screen sharing is only available when the call has a video track.
                          _buildCallButton(
                            _isSharing ? Icons.screen_share_outlined : Icons.screen_share,
                            _isSharing ? Colors.blue.shade900 : Colors.white24,
                            _isSharing ? strings.stopScreenShare : strings.shareScreen,
                            () async {
                              try {
                                final next = !_isSharing;
                                await ref.read(callProvider.notifier).toggleScreenShare(next);
                              } catch (e) {
                                if (context.mounted) {
                                  ScaffoldMessenger.of(context).showSnackBar(
                                    SnackBar(content: Text(strings.callFailedDetails(e.toString()))),
                                  );
                                }
                              }
                            },
                          ),
                          const SizedBox(width: 16),
                        ],
                        _buildCallButton(Icons.call_end, Colors.red.shade900, strings.endCall, _handleHangup),
                      ],
                    ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  String _stateLabel(CallInfo? call) {
    final strings = AppLocalizations.of(context)!;
    if (call == null) {
      return widget.isIncoming ? strings.callIncoming : strings.callOutgoing;
    }
    switch (call.state) {
      case CallState.calling:
        return strings.callOutgoing;
      case CallState.ringing:
        return call.isIncoming ? strings.callIncoming : strings.callRinging;
      case CallState.connected:
        return strings.callConnected;
      case CallState.ended:
        return strings.callEnded;
      case CallState.failed:
        return strings.callFailed;
      case CallState.idle:
        return strings.callEnded;
    }
  }

  Widget _buildCallButton(
    IconData icon,
    Color color,
    String label,
    VoidCallback onTap,
  ) {
    return Semantics(
      label: label,
      button: true,
      child: GestureDetector(
        onTap: onTap,
        child: SizedBox(
          width: 60,
          height: 60,
          child: CircleAvatar(
            backgroundColor: color,
            child: Icon(icon, color: Colors.white),
          ),
        ),
      ),
    );
  }
}
