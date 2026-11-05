import 'package:flutter_test/flutter_test.dart';
import 'package:ghost_sovereign/services/advanced_search_service.dart';

void main() {
  group('SearchFilter JSON conversion', () {
    test('round-trips optional values and creation time', () {
      final createdAt = DateTime.utc(2025, 1, 2, 3, 4);
      final filter = SearchFilter(
        filterId: 'filter-1',
        name: 'Images',
        query: 'holiday',
        conversationId: 'conversation-1',
        senderId: 'sender-1',
        mediaTypes: 'image,video',
        dateFrom: DateTime.utc(2024, 1, 1),
        dateTo: DateTime.utc(2024, 12, 31),
        hasMedia: true,
        hasLinks: false,
        hasPolls: null,
        isPinned: true,
        isSaved: false,
        createdAt: createdAt,
      );

      final restored = SearchFilter.fromJson(filter.toJson());

      expect(restored.filterId, filter.filterId);
      expect(restored.name, filter.name);
      expect(restored.query, filter.query);
      expect(restored.conversationId, filter.conversationId);
      expect(restored.senderId, filter.senderId);
      expect(restored.mediaTypes, filter.mediaTypes);
      expect(restored.dateFrom, filter.dateFrom);
      expect(restored.dateTo, filter.dateTo);
      expect(restored.hasMedia, filter.hasMedia);
      expect(restored.hasLinks, filter.hasLinks);
      expect(restored.hasPolls, filter.hasPolls);
      expect(restored.isPinned, filter.isPinned);
      expect(restored.isSaved, filter.isSaved);
      expect(restored.createdAt, createdAt);
    });

    test('rejects malformed required fields instead of defaulting them', () {
      expect(
        () => SearchFilter.fromJson({'filterId': 7, 'name': 'Images'}),
        throwsFormatException,
      );
    });
  });
}
