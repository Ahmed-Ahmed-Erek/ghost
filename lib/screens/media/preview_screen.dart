import 'dart:io';
import 'package:material_ui/material_ui.dart';
import 'package:video_player/video_player.dart';

class MediaPreviewScreen extends StatefulWidget {
  final File file;
  final TextEditingController captionController = TextEditingController();

  MediaPreviewScreen({super.key, required this.file});

  @override
  State<MediaPreviewScreen> createState() => _MediaPreviewScreenState();
}

class _MediaPreviewScreenState extends State<MediaPreviewScreen> {
  VideoPlayerController? _video;
  bool _videoError = false;
  bool get _isVideo {
    final ext = widget.file.path.split('.').last.toLowerCase();
    return ['mp4', 'mov', 'avi', 'mkv', 'webm'].contains(ext);
  }

  @override
  void initState() {
    super.initState();
    if (_isVideo) {
      _video = VideoPlayerController.file(widget.file)
        ..initialize().then((_) {
          if (mounted) setState(() {});
          _video?.setLooping(true);
          _video?.play();
        }).catchError((_) {
          // Imaginary-but-real edge: file deleted/moved or codec unsupported
          // between pick and preview. Never trap the user on a spinner.
          if (mounted) setState(() => _videoError = true);
        });
    }
  }

  @override
  void dispose() {
    _video?.dispose();
    widget.captionController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final v = _video;
    return Scaffold(
      appBar: AppBar(title: const Text('Preview')),
      body: Column(
        children: [
          Expanded(
            child: _isVideo
                ? (v != null && v.value.isInitialized
                    ? GestureDetector(
                        onTap: () => setState(() => v.value.isPlaying ? v.pause() : v.play()),
                        child: Stack(alignment: Alignment.center, children: [
                          AspectRatio(aspectRatio: v.value.aspectRatio, child: VideoPlayer(v)),
                          if (!v.value.isPlaying) const Icon(Icons.play_circle_fill, size: 64, color: Colors.white70),
                        ]),
                      )
                    : _videoError
                        ? const Center(
                            child: Column(mainAxisSize: MainAxisSize.min, children: [
                              Icon(Icons.videocam_off, size: 48, color: Colors.grey),
                              SizedBox(height: 8),
                              Text('Video preview unavailable — you can still send it with a caption.'),
                            ]),
                          )
                        : const Center(child: CircularProgressIndicator()))
                : Image.file(
                    widget.file,
                    fit: BoxFit.contain,
                    errorBuilder: (_, __, ___) => const Center(
                      child: Column(mainAxisSize: MainAxisSize.min, children: [
                        Icon(Icons.broken_image, size: 48, color: Colors.grey),
                        SizedBox(height: 8),
                        Text('File unavailable — it may have been moved or deleted.'),
                      ]),
                    ),
                  ),
          ),
          Padding(
            padding: const EdgeInsets.all(16),
            child: TextField(
              controller: widget.captionController,
              decoration: const InputDecoration(hintText: 'Add a caption...'),
            ),
          ),
          ElevatedButton(
            onPressed: () => Navigator.pop(context, widget.captionController.text),
            child: const Text('Send'),
          ),
        ],
      ),
    );
  }
}
