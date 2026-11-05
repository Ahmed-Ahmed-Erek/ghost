import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/src/calls/webrtc_config.dart';

void main() {
  test('WebRTC configuration falls back to Google STUN', () {
    final configuration = buildWebRtcConfiguration();
    final iceServers = configuration['iceServers'] as List<dynamic>;

    expect(
      iceServers,
      contains(
        containsPair('urls', 'stun:stun.l.google.com:19302'),
      ),
    );
  });
}
