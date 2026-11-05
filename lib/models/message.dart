import 'package:ghost_sovereign/services/rust_service.dart';

enum MessageStatus { sending, sent, delivered, seen, failed }
enum MediaType { text, image, video, file, voice, location, sticker, gif, contact }

class ChatMessage {
  final int id;
  final String conversationId;
  final String? groupId;
  final String senderId;
  final MessageStatus status;
  final bool isMine;
  final String? textContent;
  final String? mediaPath;
  final String? mediaName;
  final MediaType mediaType;
  final int timestamp;
  final String? replyToId;
  final int? selfDestructSeconds;
  final double? latitude;
  final double? longitude;
  final List<String> attachments;
  final Map<String, List<String>> reactions;
  final bool isEdited;
  final bool isDeleted;
  final bool isForwarded;

  const ChatMessage({
    required this.id,
    required this.conversationId,
    this.groupId,
    required this.senderId,
    required this.timestamp,
    this.status = MessageStatus.sent,
    this.isMine = false,
    this.textContent,
    this.mediaPath,
    this.mediaName,
    this.mediaType = MediaType.text,
    this.replyToId,
    this.selfDestructSeconds,
    this.latitude,
    this.longitude,
    this.attachments = const [],
    this.reactions = const {},
    this.isEdited = false,
    this.isDeleted = false,
    this.isForwarded = false,
  });

  factory ChatMessage.fromSimMessage(SimMessage msg, String myId) {
    MediaType type;
    final text = msg.text ?? '';
    final isVCard = text.contains('BEGIN:VCARD') && text.contains('END:VCARD');
    if (isVCard) {
      type = MediaType.contact;
    } else if (msg.voicePath != null) {
      type = MediaType.voice;
    } else if (msg.latitude != null) {
      type = MediaType.location;
    } else if (msg.filePath != null) {
      final name = msg.fileName?.toLowerCase() ?? msg.filePath!.toLowerCase();
      if (name.contains('sticker:')) {
        type = MediaType.sticker;
      } else if (name.contains('gif:') || name.endsWith('.gif')) {
        // gif via sticker picker still rendered as gif (not plain image)
        type = name.contains('sticker:') ? MediaType.sticker : MediaType.gif;
      } else if (name.endsWith('.jpg') || name.endsWith('.jpeg') || name.endsWith('.png') || name.endsWith('.webp')) {
        type = MediaType.image;
      } else {
        type = MediaType.file;
      }
    } else {
      type = MediaType.text;
    }
    return ChatMessage(
      id: msg.id,
      conversationId: msg.peerId,
      groupId: msg.groupId,
      senderId: msg.senderId,
      timestamp: msg.timestamp,
      status: msg.isRead ? MessageStatus.seen : MessageStatus.delivered,
      isMine: msg.senderId == myId,
      textContent: msg.text,
      mediaPath: msg.filePath ?? msg.voicePath,
      mediaName: msg.fileName ?? (msg.voicePath != null ? 'Voice message' : null),
      mediaType: type,
      selfDestructSeconds: msg.selfDestructSeconds,
      latitude: msg.latitude,
      longitude: msg.longitude,
    );
  }

  ChatMessage copyWith({
    int? id,
    String? conversationId,
    String? groupId,
    String? senderId,
    MessageStatus? status,
    bool? isMine,
    String? textContent,
    String? mediaPath,
    String? mediaName,
    MediaType? mediaType,
    int? timestamp,
    String? replyToId,
    int? selfDestructSeconds,
    double? latitude,
    double? longitude,
    bool? isEdited,
    bool? isDeleted,
    bool? isForwarded,
    Map<String, List<String>>? reactions,
  }) {
    return ChatMessage(
      id: id ?? this.id,
      conversationId: conversationId ?? this.conversationId,
      groupId: groupId ?? this.groupId,
      senderId: senderId ?? this.senderId,
      timestamp: timestamp ?? this.timestamp,
      status: status ?? this.status,
      isMine: isMine ?? this.isMine,
      textContent: textContent ?? this.textContent,
      mediaPath: mediaPath ?? this.mediaPath,
      mediaName: mediaName ?? this.mediaName,
      mediaType: mediaType ?? this.mediaType,
      replyToId: replyToId ?? this.replyToId,
      selfDestructSeconds: selfDestructSeconds ?? this.selfDestructSeconds,
      latitude: latitude ?? this.latitude,
      longitude: longitude ?? this.longitude,
      isEdited: isEdited ?? this.isEdited,
      isDeleted: isDeleted ?? this.isDeleted,
      isForwarded: isForwarded ?? this.isForwarded,
      reactions: reactions ?? this.reactions,
    );
  }

  String get textContentOrEmpty => textContent ?? '';
}
