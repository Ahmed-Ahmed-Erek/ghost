import 'package:ghost_sovereign/providers/call_provider.dart';

enum ManagedCallState { idle, dialing, ringing, connected, ended }

/// Entry point for 1:1 call commands.
///
/// The [CallNotifier] remains the owner of peer connections, ICE candidates,
/// signaling subscriptions, and encrypted media frame cryptors.
/// Rust authenticates each incoming signed SDP with the contact's Ed25519 key;
/// WebRTC verifies the negotiated DTLS certificate against the SDP fingerprint.
/// These are distinct keys and must not be compared byte-for-byte.
class CallManager {
  CallManager(this._notifier);

  final CallNotifier _notifier;
  bool _ended = false;

  ManagedCallState get state {
    final call = _notifier.currentCall;
    if (call == null) {
      return _ended ? ManagedCallState.ended : ManagedCallState.idle;
    }
    switch (call.state) {
      case CallState.calling:
        return ManagedCallState.dialing;
      case CallState.ringing:
        return ManagedCallState.ringing;
      case CallState.connected:
        return ManagedCallState.connected;
      case CallState.ended:
      case CallState.failed:
        return ManagedCallState.ended;
      case CallState.idle:
        return ManagedCallState.idle;
    }
  }

  Future<void> startCall(String peerId, String peerName, bool isVideo) {
    _ended = false;
    return _notifier.startCall(peerId, peerName, isVideo);
  }

  Future<void> answerCall({required bool accept}) async {
    await _notifier.answerCall(accept);
    if (!accept) _ended = true;
  }

  Future<void> endCall() async {
    try {
      await _notifier.hangup();
    } finally {
      _ended = true;
    }
  }
}
