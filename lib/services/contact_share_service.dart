
/// Transport: vCard 3.0 text inside the E2EE payload with `BEGIN:VCARD` marker.
/// UI detects the marker and renders a contact card (no new deps).
class SharedContact {
  final String displayName;
  final String peerId;
  final String publicKey;
  const SharedContact({
    required this.displayName,
    required this.peerId,
    required this.publicKey,
  });
}

class ContactShareService {
  static const marker = 'BEGIN:VCARD';

  /// Builds a minimal vCard 3.0. peerId is the Ed25519 base64url identity.
  static String buildVCard({
    required String displayName,
    required String peerId,
    String publicKey = '',
  }) {
    final name = displayName.trim().isEmpty ? 'Ghost Contact' : displayName.trim();
    final pid = peerId.trim();
    final key = publicKey.trim().isEmpty ? pid : publicKey.trim();
    return 'BEGIN:VCARD\n'
        'VERSION:3.0\n'
        'FN:$name\n'
        'NICKNAME:$name\n'
        'NOTE:ghost-peer-id:$pid\n'
        'KEY;TYPE=Ed25519:$key\n'
        'END:VCARD';
  }

  /// Parses a vCard produced by [buildVCard]. Returns null if not a vCard.
  static SharedContact? parseVCard(String text) {
    try {
      if (!text.contains(marker)) return null;
      String? fn;
      String? peerId;
      String? key;
      for (final raw in text.split('\n')) {
        final line = raw.trim();
        if (line.startsWith('FN:')) fn = line.substring(3).trim();
        if (line.startsWith('NOTE:ghost-peer-id:')) {
          peerId = line.substring('NOTE:ghost-peer-id:'.length).trim();
        }
        if (line.startsWith('KEY;')) {
          final idx = line.indexOf(':');
          if (idx != -1) key = line.substring(idx + 1).trim();
        }
      }
      if (peerId == null || peerId.isEmpty) return null;
      return SharedContact(
        displayName: (fn == null || fn.isEmpty) ? 'Ghost Contact' : fn,
        peerId: peerId,
        publicKey: (key == null || key.isEmpty) ? peerId : key,
      );
    } catch (e) {
      return null;
    }
  }

  static bool isVCard(String? text) =>
      text != null && text.contains(marker) && text.contains('END:VCARD');
}
