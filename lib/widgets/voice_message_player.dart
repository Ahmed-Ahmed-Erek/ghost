import 'dart:io';
import 'dart:math';
import 'package:audioplayers/audioplayers.dart';
import 'package:material_ui/material_ui.dart';

/// Waveform bars are deterministic pseudo-amplitudes derived from file bytes
/// (no native extractor needed); playback via `audioplayers`.
class VoiceMessagePlayer extends StatefulWidget {
  final String path;
  final bool isMine;
  const VoiceMessagePlayer({super.key, required this.path, required this.isMine});

  @override
  State<VoiceMessagePlayer> createState() => _VoiceMessagePlayerState();
}

class _VoiceMessagePlayerState extends State<VoiceMessagePlayer> {
  final AudioPlayer _player = AudioPlayer();
  bool _playing = false;
  Duration _duration = Duration.zero;
  Duration _position = Duration.zero;
  List<double> _bars = const [];
  String? _error;

  @override
  void initState() {
    super.initState();
    _loadWaveform();
    _player.onDurationChanged.listen((d) {
      if (mounted) setState(() => _duration = d);
    });
    _player.onPositionChanged.listen((p) {
      if (mounted) setState(() => _position = p);
    });
    _player.onPlayerComplete.listen((_) {
      if (mounted) setState(() { _playing = false; _position = Duration.zero; });
    });
  }

  Future<void> _loadWaveform() async {
    try {
      final file = File(widget.path);
      if (!file.existsSync()) {
        if (mounted) setState(() => _error = 'Audio file missing');
        return;
      }
      final bytes = await file.openRead(0, min(await file.length(), 4096)).first;
      // Deterministic bars: bucket RMS, 24 bars.
      final bars = List<double>.filled(24, 0.2);
      for (int i = 0; i < 24; i++) {
        int sum = 0;
        int n = 0;
        for (int j = i * bytes.length ~/ 24; j < (i + 1) * bytes.length ~/ 24 && j < bytes.length; j++) {
          sum += (bytes[j] - 128).abs();
          n++;
        }
        final v = n == 0 ? 0.2 : (sum / n / 128).clamp(0.15, 1.0);
        bars[i] = v;
      }
      if (mounted) setState(() => _bars = bars);
    } catch (e) {
      if (mounted) setState(() => _bars = List.filled(24, 0.3));
    }
  }

  Future<void> _toggle() async {
    try {
      if (_playing) {
        await _player.pause();
        if (mounted) setState(() => _playing = false);
      } else {
        if (widget.path.startsWith('http')) {
          await _player.play(UrlSource(widget.path));
        } else {
          await _player.play(DeviceFileSource(widget.path));
        }
        if (mounted) setState(() => _playing = true);
      }
    } catch (e) {
      if (mounted) {
        setState(() => _error = e.toString());
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Audio error: $e')));
      }
    }
  }

  String _fmt(Duration d) {
    final m = d.inMinutes.remainder(60).toString().padLeft(2, '0');
    final s = d.inSeconds.remainder(60).toString().padLeft(2, '0');
    return '$m:$s';
  }

  @override
  void dispose() {
    _player.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (_error != null && _bars.isEmpty) {
      return const Row(mainAxisSize: MainAxisSize.min, children: [
        Icon(Icons.mic, color: Colors.white70),
        SizedBox(width: 8),
        Text('Voice message', style: TextStyle(color: Colors.white70)),
      ]);
    }
    final progress = _duration.inMilliseconds == 0
        ? 0.0
        : (_position.inMilliseconds / _duration.inMilliseconds).clamp(0.0, 1.0);
    final activeBars = (_bars.length * progress).floor();
    return Semantics(
      label: 'Voice message player. ${_playing ? 'Playing' : 'Paused'}.',
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          IconButton(
            icon: Icon(_playing ? Icons.pause_circle_filled : Icons.play_circle_fill, color: widget.isMine ? Colors.black87 : Colors.white),
            onPressed: _toggle,
            tooltip: _playing ? 'Pause' : 'Play',
          ),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              for (int i = 0; i < _bars.length; i++)
                Container(
                  width: 3,
                  height: 6 + _bars[i] * 18,
                  margin: const EdgeInsets.symmetric(horizontal: 1),
                  decoration: BoxDecoration(
                    color: i < activeBars
                        ? (widget.isMine ? Colors.black87 : Colors.lightBlueAccent)
                        : (widget.isMine ? Colors.black38 : Colors.white38),
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
            ],
          ),
          const SizedBox(width: 8),
          Text(_duration == Duration.zero ? '--:--' : '${_fmt(_position)} / ${_fmt(_duration)}',
              style: TextStyle(fontSize: 11, color: widget.isMine ? Colors.black54 : Colors.white70)),
        ],
      ),
    );
  }
}
