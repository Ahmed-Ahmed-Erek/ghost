class ChannelInfo {
  final String id;
  final String name;
  final String description;
  final String ownerId;
  final bool isPublic;
  final bool isBroadcast;
  final String inviteLink;
  final int subscriberCount;
  final int createdAt;
  final List<String> members;
  ChannelInfo({
    required this.id,
    required this.name,
    this.description = '',
    this.ownerId = '',
    this.isPublic = false,
    this.isBroadcast = false,
    this.inviteLink = '',
    this.subscriberCount = 1,
    this.createdAt = 0,
    this.members = const [],
  });
}
