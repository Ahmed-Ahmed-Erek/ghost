import 'dart:async';
import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../providers/chat_provider.dart';
import '../services/rust_service.dart';
import '../models/message.dart';
import '../models/channel.dart';

final channelsProvider = NotifierProvider<ChannelsNotifier, List<ChannelInfo>>(
  ChannelsNotifier.new,
);
final channelsLoadStateProvider = StateProvider<AsyncValue<void>>(
  (ref) => const AsyncValue.loading(),
);

final messagesForChannelProvider = Provider.autoDispose
    .family<List<ChatMessage>, String>((ref, channelId) {
      final all = ref.watch(chatProvider);
      return all
          .where((m) => m.conversationId == channelId || m.groupId == channelId)
          .toList();
    });

class ChannelsNotifier extends Notifier<List<ChannelInfo>> {
  StreamSubscription<SimMessage>? _sub;
  Timer? _pollTimer;

  @override
  List<ChannelInfo> build() {
    final rust = ref.read(rustServiceProvider);
    _sub = rust.stream.listen(
      _onInbox,
      onError: (Object error, StackTrace stackTrace) {
        FlutterError.reportError(
          FlutterErrorDetails(
            exception: StateError(
              'Channel message stream failed (${error.runtimeType})',
            ),
            stack: stackTrace,
            library: 'channel messages',
          ),
        );
      },
    );
    _pollTimer = Timer.periodic(
      const Duration(seconds: 8),
      (_) => unawaited(refresh()),
    );
    ref.onDispose(() {
      if (_sub != null) unawaited(_sub!.cancel());
      _pollTimer?.cancel();
    });
    unawaited(Future<void>.microtask(refresh));
    return [];
  }

  void _onInbox(SimMessage msg) {
    // channel_message arrives via rust service as group-like; already in chatProvider
    // trigger refresh for subscriber count changes
  }

  Future<void> refresh() async {
    ref.read(channelsLoadStateProvider.notifier).state =
        const AsyncValue.loading();
    try {
      final rust = ref.read(rustServiceProvider);
      final chans = await rust.getChannels();
      state = chans;
      ref.read(channelsLoadStateProvider.notifier).state =
          const AsyncValue.data(null);
    } catch (e, stackTrace) {
      ref.read(channelsLoadStateProvider.notifier).state = AsyncValue.error(
        e,
        stackTrace,
      );
    }
  }

  Future<String> createChannel(
    String name, {
    String? description,
    bool isPublic = false,
    bool isBroadcast = false,
  }) async {
    final rust = ref.read(rustServiceProvider);
    final id = await rust.createChannel(
      name,
      description: description,
      isPublic: isPublic,
      isBroadcast: isBroadcast,
    );
    await refresh();
    return id;
  }

  Future<void> subscribe(String channelId) async {
    await ref.read(rustServiceProvider).subscribeChannel(channelId);
    await refresh();
  }

  Future<void> unsubscribe(String channelId) async {
    await ref.read(rustServiceProvider).unsubscribeChannel(channelId);
    state = state.where((c) => c.id != channelId).toList();
  }

  Future<void> send(String channelId, String text) async {
    await ref.read(rustServiceProvider).sendChannelMessage(channelId, text);
  }

  Future<void> addAdmin(String channelId, String userId) async {
    await ref.read(rustServiceProvider).addChannelAdmin(channelId, userId);
    await refresh();
  }

  Future<void> removeAdmin(String channelId, String userId) async {
    await ref.read(rustServiceProvider).removeChannelAdmin(channelId, userId);
    await refresh();
  }

  Future<void> delete(String channelId) async {
    await ref.read(rustServiceProvider).deleteChannel(channelId);
    state = state.where((c) => c.id != channelId).toList();
  }
}
