import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_webrtc/flutter_webrtc.dart';
import 'package:integration_test/integration_test.dart';
import 'package:ghost_sovereign/src/calls/webrtc_config.dart';

class _LocalSignaling {
  final List<RTCIceCandidate> _leftCandidates = [];
  final List<RTCIceCandidate> _rightCandidates = [];
  RTCPeerConnection? left;
  RTCPeerConnection? right;
  bool leftRemoteDescriptionReady = false;
  bool rightRemoteDescriptionReady = false;
  int leftToRightCandidates = 0;
  int rightToLeftCandidates = 0;

  Future<void> sendCandidateToRight(RTCIceCandidate candidate) async {
    leftToRightCandidates++;
    final peer = right;
    if (peer == null || !rightRemoteDescriptionReady) {
      _leftCandidates.add(candidate);
      return;
    }
    await peer.addCandidate(candidate);
  }

  Future<void> sendCandidateToLeft(RTCIceCandidate candidate) async {
    rightToLeftCandidates++;
    final peer = left;
    if (peer == null || !leftRemoteDescriptionReady) {
      _rightCandidates.add(candidate);
      return;
    }
    await peer.addCandidate(candidate);
  }

  Future<void> setRightRemoteDescriptionReady() async {
    final peer = right;
    if (peer == null) {
      throw StateError('Receiver peer connection is not initialized');
    }
    rightRemoteDescriptionReady = true;
    for (final candidate in _leftCandidates) {
      await peer.addCandidate(candidate);
    }
    _leftCandidates.clear();
  }

  Future<void> setLeftRemoteDescriptionReady() async {
    final peer = left;
    if (peer == null) {
      throw StateError('Initiator peer connection is not initialized');
    }
    leftRemoteDescriptionReady = true;
    for (final candidate in _rightCandidates) {
      await peer.addCandidate(candidate);
    }
    _rightCandidates.clear();
  }
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets(
    'emulator audio/video call exchanges SDP and ICE and receives both tracks',
    (_) async {
      await WebRTC.initialize();
      final configuration = buildWebRtcConfiguration(iceServers: const []);
      final signaling = _LocalSignaling();
      // flutter_webrtc 1.6.x exposes MediaStreamTrack as an abstract type,
      // so the emulator's virtual camera and microphone provide fake sources.
      final localMedia = await navigator.mediaDevices.getUserMedia({
        'audio': true,
        'video': true,
      });
      final localKinds = localMedia
          .getTracks()
          .map((track) => track.kind)
          .whereType<String>()
          .toSet();
      expect(localKinds, containsAll(<String>{'audio', 'video'}));

      final receivedKinds = <String>{};
      final receivedMedia = Completer<void>();
      final initiatorConnected = Completer<void>();
      final receiverConnected = Completer<void>();
      final candidateFailure = Completer<Object>();
      RTCPeerConnection? initiator;
      RTCPeerConnection? receiver;

      void recordConnection(
        RTCPeerConnectionState? state,
        Completer<void> connected,
      ) {
        if (state == RTCPeerConnectionState.RTCPeerConnectionStateConnected &&
            !connected.isCompleted) {
          connected.complete();
        }
      }

      void observeCandidate(
        RTCIceCandidate candidate,
        Future<void> Function(RTCIceCandidate) send,
      ) {
        final value = candidate.candidate;
        if (value == null || value.isEmpty) return;
        unawaited(
          send(candidate).catchError((Object error, StackTrace stackTrace) {
            if (!candidateFailure.isCompleted) {
              candidateFailure.complete(error);
            }
          }),
        );
      }

      try {
        final initiatorPeer = await createPeerConnection(configuration);
        final receiverPeer = await createPeerConnection(configuration);
        initiator = initiatorPeer;
        receiver = receiverPeer;
        signaling
          ..left = initiatorPeer
          ..right = receiverPeer;

        initiatorPeer.onIceCandidate = (candidate) {
          observeCandidate(candidate, signaling.sendCandidateToRight);
        };
        receiverPeer.onIceCandidate = (candidate) {
          observeCandidate(candidate, signaling.sendCandidateToLeft);
        };
        initiatorPeer.onConnectionState = (state) {
          recordConnection(state, initiatorConnected);
        };
        receiverPeer.onConnectionState = (state) {
          recordConnection(state, receiverConnected);
        };
        receiverPeer.onTrack = (event) {
          final kind = event.track.kind;
          if (kind != null) receivedKinds.add(kind);
          if (receivedKinds.containsAll(<String>{'audio', 'video'}) &&
              !receivedMedia.isCompleted) {
            receivedMedia.complete();
          }
        };

        for (final track in localMedia.getTracks()) {
          await initiatorPeer.addTrack(track, localMedia);
        }

        final offer = await initiatorPeer.createOffer();
        await initiatorPeer.setLocalDescription(offer);
        await receiverPeer.setRemoteDescription(offer);
        await signaling.setRightRemoteDescriptionReady();

        final answer = await receiverPeer.createAnswer();
        await receiverPeer.setLocalDescription(answer);
        await initiatorPeer.setRemoteDescription(answer);
        await signaling.setLeftRemoteDescriptionReady();

        await Future.any([
          Future.wait([
            initiatorConnected.future,
            receiverConnected.future,
            receivedMedia.future,
          ]),
          candidateFailure.future.then<void>(
            (error) => throw StateError('ICE candidate exchange failed: $error'),
          ),
        ]).timeout(const Duration(seconds: 60));

        expect(
          initiatorPeer.connectionState,
          RTCPeerConnectionState.RTCPeerConnectionStateConnected,
        );
        expect(
          receiverPeer.connectionState,
          RTCPeerConnectionState.RTCPeerConnectionStateConnected,
        );
        expect(receivedKinds, containsAll(<String>{'audio', 'video'}));
        expect(signaling.leftToRightCandidates, greaterThan(0));
        expect(signaling.rightToLeftCandidates, greaterThan(0));
        // Printed values are included in the Android emulator job logs.
        // ignore: avoid_print
        print(
          'WEBRTC_SIGNAL offer=sent answer=sent '
          'iceLeftToRight=${signaling.leftToRightCandidates} '
          'iceRightToLeft=${signaling.rightToLeftCandidates}',
        );
        // Printed values are included in the Android emulator job logs.
        // ignore: avoid_print
        print(
          'WEBRTC_MEDIA_TRACKS audio=true video=true '
          'onTrack=${receivedKinds.join(",")}',
        );
        // ignore: avoid_print
        print(
          'WEBRTC_CONNECTION_STATE '
          'initiatorConnected='
          '${initiatorPeer.connectionState == RTCPeerConnectionState.RTCPeerConnectionStateConnected} '
          'receiverConnected='
          '${receiverPeer.connectionState == RTCPeerConnectionState.RTCPeerConnectionStateConnected}',
        );
      } finally {
        for (final track in localMedia.getTracks()) {
          await track.stop();
        }
        await localMedia.dispose();
        await initiator?.close();
        await receiver?.close();
      }
    },
    timeout: const Timeout(Duration(seconds: 90)),
  );
}
