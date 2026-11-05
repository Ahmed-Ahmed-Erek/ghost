import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/services/link_preview_service.dart';

void main() {
  test('rejects non-HTTPS and local link previews without network access', () async {
    expect(await LinkPreviewService.fetchPreview('http://example.com'), isNull);
    expect(await LinkPreviewService.fetchPreview('https://localhost/status'), isNull);
    expect(await LinkPreviewService.fetchPreview('https://127.0.0.1/status'), isNull);
    expect(await LinkPreviewService.fetchPreview('https://192.168.1.1/status'), isNull);
  });
}