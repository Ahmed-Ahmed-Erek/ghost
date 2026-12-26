import 'dart:io';
import 'package:material_ui/material_ui.dart';
import 'package:video_player/video_player.dart';

/// Replaces the static play-icon placeholder with a real controller.
/// Falls back to file icon if the file is missing or init fails.
class VideoMessagePlayer extends StatefulWidget {
  final String path;
  const VideoMessagePlayer({super.key, required this.path});

  @override
  State<VideoMessagePlayer> createState() => _VideoMessagePlayerState();
}

class _VideoMessagePlayerState extends State<VideoMessagePlayer> {
  VideoPlayerController? _ctrl;
  String? _error;

  @override
  void initState() {
    super.initState();
    _init();
  }

  Future<void> _init() async {
    try {
      final file = File(widget.path);
      // Remote GIF/HTTP URLs are rendered elsewhere; here we expect local files.
      if (widget.path.startsWith('http')) {
        _ctrl = VideoPlayerController.networkUrl(Uri.parse(widget.path));
      } else {
        if (!file.existsSync()) {
          if (mounted) setState(() => _error = 'File not found');
          return;
        }
        _ctrl = VideoPlayerController.file(file);
      }
      await _ctrl!.initialize();
      await _ctrl!.setLooping(false);
      if (mounted) setState(() {});
    } catch (e) {
      if (mounted) setState(() => _error = e.toString());
    }
  }

  @override
  void dispose() {
    _ctrl?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (_error != null) {
      return Container(
        width: 200,
        height: 120,
        decoration: BoxDecoration(color: Colors.black54, borderRadius: BorderRadius.circular(12)),
        child: const Center(child: Icon(Icons.broken_image, color: Colors.grey)),
      );
    }
    final c = _ctrl;
    if (c == null || !c.value.isInitialized) {
      return Container(
        width: 200,
        height: 120,
        decoration: BoxDecoration(color: Colors.black54, borderRadius: BorderRadius.circular(12)),
        child: const Center(child: SizedBox(width: 24, height: 24, child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white))),
      );
    }
    final aspect = c.value.aspectRatio == 0 ? 16 / 9 : c.value.aspectRatio;
    return Semantics(
      label: 'Video message. Duration ${c.value.duration.inSeconds} seconds.',
      child: Container(
        width: 220,
        decoration: BoxDecoration(color: Colors.black, borderRadius: BorderRadius.circular(12)),
        clipBehavior: Clip.antiAlias,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            AspectRatio(
              aspectRatio: aspect,
              child: Stack(
                alignment: Alignment.center,
                children: [
                  VideoPlayer(c),
                  GestureDetector(
                    onTap: () {
                      if (c.value.isPlaying) {
                        c.pause();
                      } else {
                        c.play();
                      }
                      setState(() {});
                    },
                    child: Container(
                      color: Colors.transparent,
                      child: Center(
                        child: Icon(
                          c.value.isPlaying ? Icons.pause_circle_filled : Icons.play_circle_fill,
                          size: 50,
                          color: Colors.white.withValues(alpha: c.value.isPlaying ? 0.0 : 0.9),
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
            VideoProgressIndicator(c, allowScrubbing: true, colors: const VideoProgressColors(playedColor: Colors.lightBlueAccent)),
          ],
        ),
      ),
    );
  }
}
