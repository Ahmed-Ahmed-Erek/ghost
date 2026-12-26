import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../providers/poll_provider.dart';

class PollCard extends ConsumerWidget {
  final String conversationId;
  final Map<String,dynamic> poll;
  const PollCard({super.key, required this.conversationId, required this.poll});
  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final opts = (poll['options'] as List).cast<String>();
    final votes = (poll['votes'] as Map<int,int>);
    final total = votes.values.fold<int>(0, (a,b)=>a+b);
    final question = poll['question'] is String ? poll['question'] as String : '';
    final pollId = poll['pollId'] is String ? poll['pollId'] as String : '';
    final isClosed = poll['isClosed'] == true;
    return Card(margin: const EdgeInsets.symmetric(horizontal:12, vertical:6), child: Padding(padding: const EdgeInsets.all(12), child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Text(question, style: const TextStyle(fontWeight: FontWeight.bold)),
      const SizedBox(height:8),
      for(int i=0;i<opts.length;i++) ...[
        InkWell(onTap: isClosed || pollId.isEmpty ? null : ()=>ref.read(pollProvider.notifier).vote(pollId, i, conversationId), child: Container(padding: const EdgeInsets.symmetric(horizontal:8, vertical:6), decoration: BoxDecoration(border: Border.all(color: Colors.white12), borderRadius: BorderRadius.circular(8)), child: Row(children:[
          Expanded(child:Text(opts[i])),
          Text('${votes[i]??0} ${total>0?'(${(100*(votes[i]??0)/total).toStringAsFixed(0)}%)':''}', style: const TextStyle(fontSize:12, color: Colors.grey)),
        ]))),
        if(total>0) Padding(padding: const EdgeInsets.only(top:2,bottom:6), child: LinearProgressIndicator(value: total>0? (votes[i]??0)/total :0)),
      ],
      Text('$total votes • ${isClosed?'closed':'tap to vote'}', style: const TextStyle(fontSize:11, color: Colors.grey)),
    ])));
  }
}
