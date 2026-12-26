import 'dart:io';
import 'package:material_ui/material_ui.dart';
import '../models/message.dart';
import '../services/contact_share_service.dart';
import '../services/link_preview_service.dart';
import 'link_preview_card.dart';
import 'location_picker.dart';
import 'video_message_player.dart';
import 'voice_message_player.dart';

class MessageBubble extends StatelessWidget {
  final ChatMessage message;
  final VoidCallback? onReply;
  final VoidCallback? onReaction;
  final Map<String, List<String>>? reactionGroups;
  final String? replyPreview;
  const MessageBubble({super.key, required this.message, this.onReply, this.onReaction, this.reactionGroups, this.replyPreview});

  @override
  Widget build(BuildContext context) {
    if (message.isDeleted) {
      return Align(alignment: message.isMine? Alignment.centerRight: Alignment.centerLeft, child: Container(margin: const EdgeInsets.symmetric(horizontal:12, vertical:4), padding: const EdgeInsets.all(10), decoration: BoxDecoration(color: Colors.white10, borderRadius: BorderRadius.circular(16)), child: const Row(mainAxisSize: MainAxisSize.min, children:[Icon(Icons.block, size:14, color: Colors.grey), SizedBox(width:6), Text('Message deleted', style: TextStyle(fontStyle: FontStyle.italic, color: Colors.grey))])) );
    }
    final isMine = message.isMine;
    final bgColor = isMine
        ? const Color(0xFF00E5FF).withValues(alpha: 0.2)
        : Theme.of(context).colorScheme.surfaceContainerHighest;
    final rad = BorderRadius.only(
      topLeft: const Radius.circular(20),
      topRight: const Radius.circular(20),
      bottomLeft: isMine ? const Radius.circular(20) : Radius.zero,
      bottomRight: isMine ? Radius.zero : const Radius.circular(20),
    );

    final hasReactions = reactionGroups != null && reactionGroups!.isNotEmpty;
    final isDisappearing = message.selfDestructSeconds != null && message.selfDestructSeconds! > 0;
    return Semantics(
      label: _semanticLabel(message),
      button: onReaction != null,
      onLongPress: onReaction != null ? () => onReaction!.call() : null,
      child: Align(
        alignment: isMine ? Alignment.centerRight : Alignment.centerLeft,
        child: GestureDetector(
          onDoubleTap: onReply,
          onLongPress: onReaction,
          child: Container(
            margin: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
            padding: const EdgeInsets.all(12),
            decoration: BoxDecoration(color: bgColor, borderRadius: rad),
            constraints: BoxConstraints(maxWidth: MediaQuery.of(context).size.width * 0.8),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (isDisappearing)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 4),
                    child: Row(mainAxisSize: MainAxisSize.min, children: [
                      Icon(Icons.timer_outlined, size: 12, color: isMine ? Colors.black54 : Colors.white54),
                      const SizedBox(width: 4),
                      Text('${message.selfDestructSeconds}s', style: TextStyle(fontSize: 10, color: isMine ? Colors.black54 : Colors.white54)),
                    ]),
                  ),
                if (replyPreview != null || message.replyToId != null)
                  Container(
                    margin: const EdgeInsets.only(bottom: 6),
                    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                    decoration: BoxDecoration(
                      color: isMine ? Colors.black12 : Colors.white10,
                      borderRadius: BorderRadius.circular(8),
                      border: Border(left: BorderSide(color: isMine ? Colors.black45 : Colors.white54, width: 3)),
                    ),
                    child: Text(
                      replyPreview ?? 'Replying to #${message.replyToId}',
                      style: TextStyle(fontSize: 12, color: isMine ? Colors.black87 : Colors.white70, fontStyle: FontStyle.italic),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                if (message.mediaType == MediaType.location && message.latitude != null)
                  LocationBubble(lat: message.latitude!, lng: message.longitude ?? 0),
                if (message.mediaType == MediaType.image && message.mediaPath != null)
                  ClipRRect(
                    borderRadius: BorderRadius.circular(12),
                    child: Image.file(
                      File(message.mediaPath!),
                      fit: BoxFit.cover,
                      width: 200,
                      height: 200,
                      errorBuilder: (_, __, ___) => const SizedBox(
                        width: 200,
                        height: 200,
                        child: Center(child: Icon(Icons.broken_image, color: Colors.grey)),
                      ),
                    ),
                  ),
                if (message.mediaType == MediaType.video && message.mediaPath != null)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 6),
                    child: VideoMessagePlayer(path: message.mediaPath!),
                  ),
                if (message.mediaType == MediaType.sticker && message.mediaPath != null)
                  ClipRRect(
                    borderRadius: BorderRadius.circular(12),
                    child: _StickerRender(url: message.mediaPath!),
                  ),
                if (message.mediaType == MediaType.gif && message.mediaPath != null)
                  ClipRRect(
                    borderRadius: BorderRadius.circular(12),
                    child: Stack(
                      children: [
                        Image.network(
                          message.mediaPath!,
                          fit: BoxFit.cover,
                          width: 200,
                          height: 200,
                          errorBuilder: (_, __, ___) => Container(width: 200, height: 200, color: Colors.white10, child: const Center(child: Icon(Icons.gif, color: Colors.white54, size: 40))),
                        ),
                        Positioned(right: 6, bottom: 6, child: Container(padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2), decoration: BoxDecoration(color: Colors.black54, borderRadius: BorderRadius.circular(8)), child: const Text('GIF', style: TextStyle(fontSize: 10, color: Colors.white)))),
                      ],
                    ),
                  ),
                if (message.mediaType == MediaType.file && message.mediaPath != null)
                  Row(
                    children: [
                      const Icon(Icons.insert_drive_file, color: Colors.white70),
                      const SizedBox(width: 8),
                      Expanded(child: Text(message.mediaName ?? 'File', style: const TextStyle(color: Colors.white), overflow: TextOverflow.ellipsis)),
                    ],
                  ),
                if (message.mediaType == MediaType.contact ||
                    ContactShareService.isVCard(message.textContent))
                  _ContactCard(message: message, isMine: isMine),
                if (message.mediaType == MediaType.voice && message.mediaPath != null)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 4),
                    child: VoiceMessagePlayer(path: message.mediaPath!, isMine: isMine),
                  ),
                if (message.isForwarded)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 4),
                    child: Row(mainAxisSize: MainAxisSize.min, children: [
                      Icon(Icons.forward, size: 12, color: isMine ? Colors.black54 : Colors.white54),
                      const SizedBox(width: 4),
                      Text('Forwarded', style: TextStyle(fontSize: 10, fontStyle: FontStyle.italic, color: isMine ? Colors.black54 : Colors.white54)),
                    ]),
                  ),
                if (message.textContent != null && message.textContent!.isNotEmpty)
                  Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (!ContactShareService.isVCard(message.textContent) &&
                          LinkPreviewService.extractFirstUrl(message.textContent!) != null)
                        LinkPreviewCard(text: message.textContent!, isMine: isMine),
                      // For vCard, show human name instead of raw vCard text.
                      if (ContactShareService.isVCard(message.textContent))
                        const SizedBox.shrink()
                      else
                        _buildTextWithMentionsAndLinks(message.textContent!, isMine),
                    ],
                  ),
                if (message.isEdited)
                  Padding(
                    padding: const EdgeInsets.only(top: 2),
                    child: Text('(edited)', style: TextStyle(fontSize: 10, fontStyle: FontStyle.italic, color: isMine ? Colors.black54 : Colors.white54)),
                  ),
                const SizedBox(height: 4),
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      _time(message.timestamp),
                      style: TextStyle(fontSize: 11, color: isMine ? Colors.black54 : Colors.white54),
                    ),
                    if (isMine) ...[
                      const SizedBox(width: 4),
                      Icon(
                        message.status == MessageStatus.sending
                            ? Icons.access_time
                            : message.status == MessageStatus.sent
                                ? Icons.check
                                : message.status == MessageStatus.delivered
                                    ? Icons.done_all
                                    : message.status == MessageStatus.seen
                                        ? Icons.done_all
                                        : Icons.error,
                        size: 16,
                        color: message.status == MessageStatus.seen
                            ? Colors.blue
                            : message.status == MessageStatus.delivered
                                ? Colors.white70
                                : Colors.white54,
                      ),
                    ],
                    if (message.status == MessageStatus.failed)
                      Padding(padding: EdgeInsets.only(left: 4), child: Icon(Icons.error_outline, size: 14, color: Colors.redAccent)),
                  ],
                ),
                if (hasReactions)
                  Padding(
                    padding: const EdgeInsets.only(top: 6),
                    child: Wrap(
                      spacing: 4,
                      runSpacing: 4,
                      children: [
                        for (final entry in reactionGroups!.entries)
                          Container(
                            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                            decoration: BoxDecoration(color: isMine ? Colors.black12 : Colors.white12, borderRadius: BorderRadius.circular(12), border: Border.all(color: Colors.white24)),
                            child: Text('${entry.key} ${entry.value.length}', style: TextStyle(fontSize: 12, color: isMine ? Colors.black87 : Colors.white)),
                          ),
                      ],
                    ),
                  ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  String _time(int ts) {
    if (ts <= 0) return '';
    final dt = DateTime.fromMillisecondsSinceEpoch(ts);
    return '${dt.hour}:${dt.minute.toString().padLeft(2, '0')}';
  }

  /// Taps are handled by the link preview card; spans are visual parity.
  Widget _buildTextWithMentionsAndLinks(String text, bool isMine) {
    final combined = RegExp(r'(@\w+)|(https?:\/\/[^\s<>"{}|\\^`\[\]]+)');
    final spans = <TextSpan>[];
    int last = 0;
    for (final m in combined.allMatches(text)) {
      if (m.start > last) {
        spans.add(TextSpan(text: text.substring(last, m.start), style: TextStyle(color: isMine ? Colors.black : Colors.white)));
      }
      final token = m.group(0)!;
      if (token.startsWith('@')) {
        spans.add(TextSpan(text: token, style: TextStyle(color: isMine ? Colors.blue.shade800 : Colors.lightBlueAccent, fontWeight: FontWeight.bold, backgroundColor: isMine ? Colors.white24 : Colors.white10)));
      } else {
        spans.add(TextSpan(text: token, style: TextStyle(color: isMine ? Colors.blue.shade800 : Colors.lightBlueAccent, decoration: TextDecoration.underline)));
      }
      last = m.end;
    }
    if (last < text.length) {
      spans.add(TextSpan(text: text.substring(last), style: TextStyle(color: isMine ? Colors.black : Colors.white)));
    }
    if (spans.isEmpty) return Text(text, style: TextStyle(color: isMine ? Colors.black : Colors.white));
    return SelectableText.rich(TextSpan(children: spans));
  }

  String _semanticLabel(ChatMessage msg) {
    if (ContactShareService.isVCard(msg.textContent)) {
      final c = ContactShareService.parseVCard(msg.textContent!);
      return 'Contact: ${c?.displayName ?? 'shared contact'}';
    }
    if (msg.textContent != null && msg.textContent!.isNotEmpty) {
      return 'Message: ${msg.textContent}';
    }
    if (msg.mediaType == MediaType.image) return 'Image message';
    if (msg.mediaType == MediaType.video) return 'Video message';
    if (msg.mediaType == MediaType.voice) return 'Voice message';
    if (msg.mediaType == MediaType.file) return 'File: ${msg.mediaName ?? 'attachment'}';
    if (msg.mediaType == MediaType.location) return 'Location message';
    if (msg.mediaType == MediaType.sticker) return 'Sticker message';
    if (msg.mediaType == MediaType.gif) return 'GIF message';
    if (msg.mediaType == MediaType.contact) return 'Contact message';
    return 'Message';
  }
}

class _ContactCard extends StatelessWidget {
  final ChatMessage message;
  final bool isMine;
  const _ContactCard({required this.message, required this.isMine});

  @override
  Widget build(BuildContext context) {
    final contact = ContactShareService.parseVCard(message.textContent ?? '');
    final name = contact?.displayName ?? 'Ghost Contact';
    final pid = contact?.peerId ?? '';
    final short = pid.length > 16 ? '${pid.substring(0, 8)}…' : pid;
    return Container(
      width: 220,
      margin: const EdgeInsets.only(bottom: 6),
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: isMine ? Colors.black12 : Colors.white10,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: Colors.white12),
      ),
      child: Row(
        children: [
          CircleAvatar(
            radius: 20,
            backgroundColor: isMine ? Colors.black26 : Colors.white24,
            child: Text(name.isEmpty ? '?' : name[0].toUpperCase(),
                style: const TextStyle(fontWeight: FontWeight.bold)),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(name,
                    style: TextStyle(
                        fontWeight: FontWeight.bold,
                        color: isMine ? Colors.black87 : Colors.white)),
                const SizedBox(height: 2),
                SelectableText(short,
                    style: TextStyle(
                        fontSize: 11,
                        fontFamily: 'monospace',
                        color: isMine ? Colors.black54 : Colors.white54)),
              ],
            ),
          ),
          const Icon(Icons.person_add_alt, size: 20, color: Colors.grey),
        ],
      ),
    );
  }
}

class _StickerRender extends StatelessWidget {
  final String url;
  const _StickerRender({required this.url});
  @override
  Widget build(BuildContext context) {
    final isRemote = url.startsWith('http');
    if (isRemote) {
      return Image.network(
        url,
        fit: BoxFit.contain,
        width: 160,
        height: 160,
        errorBuilder: (_, __, ___) => const SizedBox(width: 120, height: 120, child: Center(child: Text('🙂', style: TextStyle(fontSize: 48)))),
      );
    }
    if (url.startsWith('/')) {
      return Image.file(
        File(url),
        fit: BoxFit.contain,
        width: 160,
        height: 160,
        errorBuilder: (_, __, ___) => const SizedBox(width: 120, height: 120, child: Center(child: Text('🙂', style: TextStyle(fontSize: 48)))),
      );
    }
    return SizedBox(width: 120, height: 120, child: Center(child: Text(url, style: const TextStyle(fontSize: 32))));
  }
}
