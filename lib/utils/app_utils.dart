// lib/utils/app_utils.dart
String formatPeerLabel(String peerId) {
  if (peerId.length <= 12) return peerId;
  return '${peerId.substring(0, 6)}...${peerId.substring(peerId.length - 4)}';
}

String formatTimestamp(int ts) {
  if (ts <= 0) return '';
  final dt = DateTime.fromMillisecondsSinceEpoch(ts, isUtc: true).toLocal();
  final now = DateTime.now();
  if (now.day == dt.day && now.month == dt.month && now.year == dt.year) {
    return '${dt.hour.toString().padLeft(2, '0')}:${dt.minute.toString().padLeft(2, '0')}';
  }
  return '${dt.day}/${dt.month}/${dt.year}';
}
