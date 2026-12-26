// lib/widgets/qr_generator.dart
import 'package:material_ui/material_ui.dart';
import 'package:qr_flutter/qr_flutter.dart';

class QrGenerator extends StatelessWidget {
  final String data;
  const QrGenerator({super.key, required this.data});

  @override
  Widget build(BuildContext context) {
    if (data.isEmpty) {
      return const SizedBox(width: 250, height: 250, child: Center(child: Column(mainAxisSize: MainAxisSize.min, children: [Icon(Icons.qr_code, size: 48, color: Colors.grey), SizedBox(height: 8), Text('No data')])));
    }
    if (data.length > 256) {
      return const SizedBox(width: 250, height: 250, child: Center(child: Column(mainAxisSize: MainAxisSize.min, children: [Icon(Icons.warning, size: 48, color: Colors.orange), SizedBox(height: 8), Text('Data too long')])));
    }
    return Container(padding: const EdgeInsets.all(16), decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(16)), child: Column(mainAxisSize: MainAxisSize.min, children: [QrImageView(data: data, version: QrVersions.auto, size: 200, backgroundColor: Colors.white), const SizedBox(height: 12), const Text('Show this code to your contact', style: TextStyle(color: Colors.grey, fontSize: 12))]));
  }
}
