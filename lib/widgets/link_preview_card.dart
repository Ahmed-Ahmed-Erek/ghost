import 'package:material_ui/material_ui.dart';
import '../services/link_preview_service.dart';

class LinkPreviewCard extends StatefulWidget {
  final String text;
  final bool isMine;
  const LinkPreviewCard({super.key, required this.text, required this.isMine});

  @override
  State<LinkPreviewCard> createState() => _LinkPreviewCardState();
}

class _LinkPreviewCardState extends State<LinkPreviewCard> {
  LinkPreviewData? _preview;
  bool _loading = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(LinkPreviewCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.text != widget.text) _load();
  }

  Future<void> _load() async {
    final url = LinkPreviewService.extractFirstUrl(widget.text);
    if (url == null) {
      if (mounted) setState(() => _preview = null);
      return;
    }
    if (mounted) setState(() => _loading = true);
    final data = await LinkPreviewService.fetchPreview(url);
    if (mounted) setState(() { _preview = data; _loading = false; });
  }

  @override
  Widget build(BuildContext context) {
    final url = LinkPreviewService.extractFirstUrl(widget.text);
    if (url == null) return const SizedBox.shrink();
    if (_loading) {
      return Container(
        margin: const EdgeInsets.only(bottom: 6),
        padding: const EdgeInsets.all(8),
        decoration: BoxDecoration(
          color: widget.isMine ? Colors.black12 : Colors.white10,
          borderRadius: BorderRadius.circular(8),
        ),
        child: const Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            SizedBox(width: 14, height: 14, child: CircularProgressIndicator(strokeWidth: 2)),
            SizedBox(width: 8),
            Text('Loading preview…', style: TextStyle(fontSize: 11)),
          ],
        ),
      );
    }
    final p = _preview;
    if (p == null) return const SizedBox.shrink();
    return Semantics(
      label: 'Link preview: ${p.title} from ${p.domain}',
      child: Container(
        margin: const EdgeInsets.only(bottom: 6),
        decoration: BoxDecoration(
          color: widget.isMine ? Colors.black12 : Colors.white10,
          borderRadius: BorderRadius.circular(8),
          border: Border(left: BorderSide(color: widget.isMine ? Colors.black45 : Colors.lightBlueAccent, width: 3)),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(8, 8, 8, 2),
              child: Text(p.domain,
                  style: TextStyle(fontSize: 11, color: widget.isMine ? Colors.black54 : Colors.white54)),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Text(p.title,
                  style: TextStyle(
                      fontSize: 13,
                      fontWeight: FontWeight.bold,
                      color: widget.isMine ? Colors.black87 : Colors.white),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis),
            ),
            if (p.description.isNotEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(8, 2, 8, 4),
                child: Text(p.description,
                    style: TextStyle(fontSize: 12, color: widget.isMine ? Colors.black54 : Colors.white70),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis),
              ),
            Padding(
              padding: const EdgeInsets.fromLTRB(8, 0, 8, 8),
              child: SelectableText(p.url,
                  style: TextStyle(fontSize: 11, color: widget.isMine ? Colors.blue.shade800 : Colors.lightBlueAccent)),
            ),
          ],
        ),
      ),
    );
  }
}
