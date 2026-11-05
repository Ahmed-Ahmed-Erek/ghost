import 'dart:convert';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    as frb;
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/src/rust/api.dart' as rust;

class PollNotifier extends Notifier<Map<String, List<Map<String,dynamic>>>> {
  @override
  Map<String, List<Map<String,dynamic>>> build() => {};

  Future<String> createPoll({required String conversationId, String? groupId, required String question, required List<String> options, bool allowMultiple=false, bool isAnonymous=false}) async {
    final id = await rust.createPoll(conversationId: conversationId, groupId: groupId, question: question, options: options, allowMultiple: allowMultiple, isAnonymous: isAnonymous);
    await refresh(conversationId);
    return id;
  }
  Future<void> vote(String pollId, int idx, String conversationId) async {
    await rust.votePollApi(
        pollId: pollId, optionIndex: frb.PlatformInt64Util.from(idx));
    await refresh(conversationId);
  }
  Future<void> refresh(String convId) async {
    try {
      final rows = await rust.getPolls(conversationId: convId);
      final votesPerPoll = <String, Map<int,int>>{};
      for (final r in rows) {
        final vs = await rust.getPollResults(pollId: r.$1);
        final m = <int,int>{};
        for (final v in vs) { m[v.$3.toInt()] = (m[v.$3.toInt()]??0)+1; }
        votesPerPoll[r.$1]=m;
      }
      state = {...state, convId: rows.map((r){
        final optsStr = r.$4;
        List<String> parsed=[]; try{ parsed = List<String>.from(jsonDecode(optsStr) as List); } catch(_) {
          final _ = null;
        }
        return {'pollId':r.$1,'creatorId':r.$2,'question':r.$3,'options':parsed,'allowMultiple':r.$5!=0,'isClosed':r.$6!=0,'createdAt':r.$7,'votes': votesPerPoll[r.$1]??{}};
      }).toList()};
    } catch(_) {
      final _ = null;
    }
  }
}
final pollProvider = NotifierProvider<PollNotifier, Map<String, List<Map<String,dynamic>>>>(PollNotifier.new);
