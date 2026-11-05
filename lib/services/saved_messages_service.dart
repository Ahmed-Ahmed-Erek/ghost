import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    as frb;
import 'package:ghost_sovereign/services/rust_service.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust_api;

class SavedMessageFolder {
  final String folderId;
  final String name;
  final String? icon;
  final String? color;
  final bool isDefault;
  final DateTime createdAt;
  final DateTime updatedAt;

  SavedMessageFolder({
    required this.folderId,
    required this.name,
    this.icon,
    this.color,
    required this.isDefault,
    required this.createdAt,
    required this.updatedAt,
  });

  factory SavedMessageFolder.fromRust(
    String folderId,
    String name,
    String? icon,
    String? color,
    frb.PlatformInt64 isDefault,
    frb.PlatformInt64 createdAt,
    frb.PlatformInt64 updatedAt,
  ) {
    return SavedMessageFolder(
      folderId: folderId,
      name: name,
      icon: icon,
      color: color,
      isDefault: isDefault.toInt() == 1,
      createdAt: DateTime.fromMillisecondsSinceEpoch(createdAt.toInt()),
      updatedAt: DateTime.fromMillisecondsSinceEpoch(updatedAt.toInt()),
    );
  }
}

class SavedMessageItem {
  final String savedId;
  final String messageId;
  final DateTime savedAt;
  final String? folderId;
  final String? tags;
  final String? notes;

  SavedMessageItem({
    required this.savedId,
    required this.messageId,
    required this.savedAt,
    this.folderId,
    this.tags,
    this.notes,
  });

  factory SavedMessageItem.fromRust(
    String savedId,
    String messageId,
    frb.PlatformInt64 savedAt,
    String? folderId,
    String? tags,
    String? notes,
  ) {
    return SavedMessageItem(
      savedId: savedId,
      messageId: messageId,
      savedAt: DateTime.fromMillisecondsSinceEpoch(savedAt.toInt()),
      folderId: folderId,
      tags: tags,
      notes: notes,
    );
  }
}

class SavedMessagesService {
  SavedMessagesService(this._rustService);

  final RustService _rustService;

  Future<void> saveMessage({
    required String messageId,
    String? folderId,
    String? tags,
    String? notes,
  }) async {
    await _rustService.saveMessageBookmark(
      messageId,
      folderId,
      null,
      tags,
      notes,
    );
  }

  Future<void> unsaveMessage(String messageId) async {
    await _rustService.unsaveMessageBookmark(messageId);
  }

  Future<bool> isMessageSaved(String messageId) async {
    return await rust_api.isMessageSaved(messageId: messageId);
  }

  Future<List<SavedMessageItem>> getSavedMessages({
    String? folderId,
    int limit = 50,
    int offset = 0,
  }) async {
    final results = await rust_api.getSavedMessages(
      folderId: folderId,
      limit: frb.PlatformInt64Util.from(limit),
      offset: frb.PlatformInt64Util.from(offset),
    );
    return results
        .map(
          (r) => SavedMessageItem.fromRust(r.$1, r.$2, r.$3, r.$4, r.$5, r.$6),
        )
        .toList();
  }

  Future<String> createFolder({
    required String name,
    String? icon,
    String? color,
    bool isDefault = false,
  }) async {
    return await rust_api.createSavedMessageFolder(
      name: name,
      icon: icon,
      color: color,
      isDefault: isDefault,
    );
  }

  Future<List<SavedMessageFolder>> getFolders() async {
    final results = await rust_api.getSavedMessageFolders();
    return results
        .map(
          (r) => SavedMessageFolder.fromRust(
            r.$1,
            r.$2,
            r.$3,
            r.$4,
            r.$5,
            r.$6,
            r.$7,
          ),
        )
        .toList();
  }

  Future<void> updateFolder({
    required String folderId,
    String? name,
    String? icon,
    String? color,
  }) async {
    await rust_api.updateSavedMessageFolder(
      folderId: folderId,
      name: name,
      icon: icon,
      color: color,
    );
  }

  Future<void> deleteFolder(String folderId) async {
    await rust_api.deleteSavedMessageFolder(folderId: folderId);
  }

  Future<void> moveMessageToFolder({
    required String messageId,
    required String folderId,
  }) async {
    await saveMessage(messageId: messageId, folderId: folderId);
  }

  Future<void> addTagsToMessage({
    required String messageId,
    required List<String> tags,
  }) async {
    final isSaved = await isMessageSaved(messageId);
    if (!isSaved) {
      await saveMessage(messageId: messageId, tags: tags.join(','));
    } else {
      // Update existing - would need a separate update function
      await saveMessage(messageId: messageId, tags: tags.join(','));
    }
  }
}

final savedMessagesServiceProvider = Provider<SavedMessagesService>((ref) {
  return SavedMessagesService(ref.read(rustServiceProvider));
});

final savedMessagesFoldersProvider = FutureProvider<List<SavedMessageFolder>>((
  ref,
) async {
  return await ref.read(savedMessagesServiceProvider).getFolders();
});

final savedMessagesProvider =
    FutureProvider.family<List<SavedMessageItem>, String?>((
      ref,
      folderId,
    ) async {
      return await ref
          .read(savedMessagesServiceProvider)
          .getSavedMessages(folderId: folderId);
    });

class SavedMessagesNotifier
    extends StateNotifier<AsyncValue<List<SavedMessageItem>>> {
  final SavedMessagesService _service;
  String? _currentFolderId;

  SavedMessagesNotifier(this._service) : super(const AsyncValue.loading()) {
    _loadMessages();
  }

  Future<void> _loadMessages() async {
    state = const AsyncValue.loading();
    try {
      final messages = await _service.getSavedMessages(
        folderId: _currentFolderId,
      );
      state = AsyncValue.data(messages);
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  void setFolder(String? folderId) {
    _currentFolderId = folderId;
    _loadMessages();
  }

  Future<void> saveMessage({
    required String messageId,
    String? folderId,
    String? tags,
    String? notes,
  }) async {
    try {
      await _service.saveMessage(
        messageId: messageId,
        folderId: folderId ?? _currentFolderId,
        tags: tags,
        notes: notes,
      );
      await _loadMessages();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<void> unsaveMessage(String messageId) async {
    try {
      await _service.unsaveMessage(messageId);
      await _loadMessages();
    } catch (e, stack) {
      state = AsyncValue.error(e, stack);
    }
  }

  Future<bool> isSaved(String messageId) async {
    return await _service.isMessageSaved(messageId);
  }
}

final savedMessagesNotifierProvider =
    StateNotifierProvider<
      SavedMessagesNotifier,
      AsyncValue<List<SavedMessageItem>>
    >((ref) {
      return SavedMessagesNotifier(ref.read(savedMessagesServiceProvider));
    });
