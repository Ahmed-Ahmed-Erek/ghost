const String _turnUrl = String.fromEnvironment('TURN_URL');
const String _turnUser = String.fromEnvironment('TURN_USER');
const String _turnCredential = String.fromEnvironment('TURN_CREDENTIAL');

const Map<String, dynamic> webrtcConfiguration = {
  'iceServers': [
    {'urls': 'stun:stun.l.google.com:19302'},
    if (_turnUrl != '')
      {
        'urls': _turnUrl,
        if (_turnUser != '') 'username': _turnUser,
        if (_turnCredential != '') 'credential': _turnCredential,
      },
  ],
  'iceTransportPolicy': 'all',
  'bundlePolicy': 'max-bundle',
  'rtcpMuxPolicy': 'require',
  'iceCandidatePoolSize': 10,
  'sdpSemantics': 'unified-plan',
  'encodedInsertableStreams': true,
};

Map<String, dynamic> buildWebRtcConfiguration({
  List<dynamic>? iceServers,
}) {
  final configuredIceServers =
      iceServers ?? webrtcConfiguration['iceServers'] as List<dynamic>;
  final effectiveIceServers = List<dynamic>.from(configuredIceServers);

  if (_turnUrl.isNotEmpty &&
      !effectiveIceServers.any(
        (server) =>
            server is Map<String, dynamic> && server['urls'] == _turnUrl,
      )) {
    effectiveIceServers.add({
      'urls': _turnUrl,
      if (_turnUser.isNotEmpty) 'username': _turnUser,
      if (_turnCredential.isNotEmpty) 'credential': _turnCredential,
    });
  }
  if (effectiveIceServers.isEmpty && iceServers == null) {
    effectiveIceServers.add(const {'urls': 'stun:stun.l.google.com:19302'});
  }

  return {
    ...webrtcConfiguration,
    'iceServers': effectiveIceServers,
  };
}
