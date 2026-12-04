import 'package:flutter/material.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart';
import 'package:ghost_sovereign/providers/call_provider.dart';

/// Starts the existing encrypted peer-to-peer mesh and renders its remote
/// streams. CallNotifier creates one peer connection per remote participant.
class GroupCallManager {
  GroupCallManager(this._notifier);

  final CallNotifier _notifier;

  Future<void> startCall(
    List<String> peerIds,
    String groupName,
    bool isVideo, {
    String? sessionCallId,
  }) => _notifier.startGroupCall(
    peerIds,
    groupName,
    isVideo,
    sessionCallId: sessionCallId,
  );

  Future<void> endCall() => _notifier.hangup();

  Widget buildVideoGrid({
    required Map<String, MediaStream> remoteStreams,
    required bool isVideo,
  }) => GroupCallVideoGrid(
    remoteStreams: remoteStreams,
    isVideo: isVideo,
  );
}

class GroupCallVideoGrid extends StatefulWidget {
  const GroupCallVideoGrid({
    super.key,
    required this.remoteStreams,
    required this.isVideo,
  });

  final Map<String, MediaStream> remoteStreams;
  final bool isVideo;

  @override
  State<GroupCallVideoGrid> createState() => _GroupCallVideoGridState();
}

class _GroupCallVideoGridState extends State<GroupCallVideoGrid> {
  final Map<String, RTCVideoRenderer> _renderers = {};
  late Future<void> _initialization;

  @override
  void initState() {
    super.initState();
    _initialization = _initializeRenderers();
  }

  @override
  void didUpdateWidget(covariant GroupCallVideoGrid oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!_sameKeys(oldWidget.remoteStreams, widget.remoteStreams)) {
      _initialization = _replaceRenderers();
    } else {
      _bindStreams();
    }
  }

  bool _sameKeys(Map<String, MediaStream> left, Map<String, MediaStream> right) {
    if (left.length != right.length) return false;
    return left.keys.every(right.containsKey);
  }

  Future<void> _replaceRenderers() async {
    await _disposeRenderers();
    await _initializeRenderers();
    if (mounted) setState(() {});
  }

  Future<void> _initializeRenderers() async {
    for (final peerId in widget.remoteStreams.keys) {
      final renderer = RTCVideoRenderer();
      _renderers[peerId] = renderer;
      await renderer.initialize();
      renderer.srcObject = widget.remoteStreams[peerId];
    }
  }

  void _bindStreams() {
    for (final entry in _renderers.entries) {
      entry.value.srcObject = widget.remoteStreams[entry.key];
    }
  }

  Future<void> _disposeRenderers() async {
    for (final renderer in _renderers.values) {
      renderer.srcObject = null;
      await renderer.dispose();
    }
    _renderers.clear();
  }

  @override
  void dispose() {
    for (final renderer in _renderers.values) {
      renderer.srcObject = null;
      renderer.dispose();
    }
    _renderers.clear();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FutureBuilder<void>(
    future: _initialization,
    builder: (context, snapshot) {
      if (snapshot.hasError) {
        return Center(
          child: Text('Unable to initialize call video: ${snapshot.error}'),
        );
      }
      if (snapshot.connectionState != ConnectionState.done) {
        return const Center(child: CircularProgressIndicator());
      }
      if (_renderers.isEmpty) {
        return const Center(child: Text('Waiting for participants'));
      }
      return GridView.builder(
        itemCount: _renderers.length,
        gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
          crossAxisCount: _renderers.length < 3 ? 1 : 2,
          childAspectRatio: 1,
        ),
        itemBuilder: (context, index) {
          final peerId = _renderers.keys.elementAt(index);
          final renderer = _renderers[peerId]!;
          return Semantics(
            label: 'Video from participant $peerId',
            child: ColoredBox(
              color: Colors.black,
              child: widget.isVideo
                  ? RTCVideoView(
                      renderer,
                      objectFit:
                          RTCVideoViewObjectFit.RTCVideoViewObjectFitCover,
                    )
                  : Center(child: Text(peerId)),
            ),
          );
        },
      );
    },
  );
}
