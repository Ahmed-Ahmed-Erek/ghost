import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart' as service;

class GroupInfo {
  final String groupId;
  final String groupName;
  final int memberCount;

  GroupInfo({
    required this.groupId,
    required this.groupName,
    required this.memberCount,
  });
}

class GroupsService {
  final service.RustService _rust;

  GroupsService(this._rust);

  Future<List<GroupInfo>> getGroups() async {
    final groups = await _rust.getGroups();
    return groups
        .map((group) => GroupInfo(
              groupId: group.id,
              groupName: group.name,
              memberCount: group.members.length,
            ))
        .toList();
  }

  Future<String> createGroup(String name, List<String> memberIds) async {
    final group = await _rust.createGroup(name, memberIds);
    return group.id;
  }

  Future<void> addMember(
      String groupId, String memberId, String displayName) async {
    await _rust.addMemberToGroup(groupId, memberId);
  }

  Future<void> removeMember(String groupId, String memberId) async {
    await _rust.removeMemberFromGroup(groupId, memberId);
  }

  Future<void> leaveGroup(String groupId) async {
    await _rust.leaveGroup(groupId);
  }

  Future<void> sendGroupMessage(String groupId, String text) async {
    await _rust.sendGroupMessage(groupId, text);
  }
}

final groupsServiceProvider = Provider<GroupsService>((ref) {
  return GroupsService(ref.read(service.rustServiceProvider));
});

final groupsProvider = FutureProvider<List<GroupInfo>>((ref) async {
  return await ref.read(groupsServiceProvider).getGroups();
});

class GroupsNotifier extends StateNotifier<AsyncValue<List<GroupInfo>>> {
  final GroupsService _service;

  GroupsNotifier(this._service) : super(const AsyncValue.loading()) {
    _loadGroups();
  }

  Future<void> _loadGroups() async {
    state = const AsyncValue.loading();
    try {
      final groups = await _service.getGroups();
      state = AsyncValue.data(groups);
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<String> createGroup(String name, List<String> memberIds) async {
    state = const AsyncValue.loading();
    try {
      final groupId = await _service.createGroup(name, memberIds);
      await _loadGroups();
      return groupId;
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
      rethrow;
    }
  }

  Future<void> addMember(
      String groupId, String memberId, String displayName) async {
    try {
      await _service.addMember(groupId, memberId, displayName);
      await _loadGroups();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> removeMember(String groupId, String memberId) async {
    try {
      await _service.removeMember(groupId, memberId);
      await _loadGroups();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> leaveGroup(String groupId) async {
    try {
      await _service.leaveGroup(groupId);
      await _loadGroups();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }
}

final groupsNotifierProvider =
    StateNotifierProvider<GroupsNotifier, AsyncValue<List<GroupInfo>>>((ref) {
  return GroupsNotifier(ref.read(groupsServiceProvider));
});
