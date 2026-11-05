class Poll {
  final String pollId;
  final String conversationId;
  final String creatorId;
  final String question;
  final List<String> options;
  final bool allowMultiple;
  final bool isAnonymous;
  final bool isClosed;
  final int createdAt;
  final Map<int,int> votes; // optionIndex -> count
  final Set<int> myVotes;
  Poll({required this.pollId, required this.conversationId, required this.creatorId, required this.question, required this.options, this.allowMultiple=false, this.isAnonymous=false, this.isClosed=false, required this.createdAt, this.votes=const {}, this.myVotes=const {}});
  int totalVotes() => votes.values.fold(0, (a,b)=>a+b);
  factory Poll.fromRust((String,String,String,String,int,int,int) r, {Map<int,int> tally=const {}, Set<int> mine=const {}}) {
    List<String> parsed = [];
    try { final dec = r.$4; if(dec.startsWith('[')) { parsed = List<String>.from((const <String>[])); } } catch(_) {
      final _ = null;
    }
    return Poll(pollId: r.$1, creatorId: r.$2, question: r.$3, options: parsed, allowMultiple: r.$5==1, isClosed: r.$6==1, conversationId: '', createdAt: r.$7, votes: tally, myVotes: mine);
  }
}
