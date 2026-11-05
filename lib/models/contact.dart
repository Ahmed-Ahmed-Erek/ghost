// lib/models/contact.dart
class Contact {
  final String peerId;
  final String displayName;
  final String? publicKey;
  final String? avatarUrl;
  final DateTime addedAt;
  final bool isOnline;
  final String? status;
  final String? localNickname;

  const Contact({
    required this.peerId,
    required this.displayName,
    this.publicKey,
    this.avatarUrl,
    required this.addedAt,
    this.isOnline = false,
    this.status,
    this.localNickname,
  });

  String get effectiveName => localNickname ?? displayName;
}
