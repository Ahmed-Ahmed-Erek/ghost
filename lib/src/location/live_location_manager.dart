import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:geolocator/geolocator.dart';
import 'package:uuid/uuid.dart';

import '../../services/rust_service.dart';

class LiveLocationManager {
  LiveLocationManager({
    required RustService rustService, // ignore: prefer_initializing_formals
    required this.peerId,
    required this.conversationId,
    this.duration = const Duration(minutes: 15),
  }) : _rustService = rustService;

  final RustService _rustService;
  final String peerId;
  final String conversationId;
  final Duration duration;
  final ValueNotifier<Position?> position = ValueNotifier(null);
  final String _liveLocationId = const Uuid().v4();
  Timer? _timer;
  DateTime? _expiresAt;
  int _sequence = 0;
  int _startGeneration = 0;
  bool _starting = false;
  bool _sending = false;
  bool _stopped = true;

  bool get isSharing => !_stopped;
  DateTime? get expiresAt => _expiresAt;

  Future<void> start() async {
    if (isSharing || _starting) return;
    if (duration <= Duration.zero || duration > const Duration(hours: 24)) {
      throw ArgumentError.value(
        duration,
        'duration',
        'Must be greater than zero and no more than 24 hours',
      );
    }

    final generation = ++_startGeneration;
    _starting = true;
    try {
      if (!await Geolocator.isLocationServiceEnabled()) {
        throw StateError('Location services are disabled');
      }
      var permission = await Geolocator.checkPermission();
      if (permission == LocationPermission.denied) {
        permission = await Geolocator.requestPermission();
      }
      if (permission == LocationPermission.denied ||
          permission == LocationPermission.deniedForever) {
        throw StateError('Location permission was not granted');
      }
      if (generation != _startGeneration) return;

      _expiresAt = DateTime.now().add(duration);
      _stopped = false;
      try {
        await _sendUpdate(generation);
      } catch (_) {
        if (generation == _startGeneration) {
          _stopped = true;
          _expiresAt = null;
          _timer?.cancel();
          _timer = null;
        }
        rethrow;
      }
      if (generation != _startGeneration || !isSharing) return;

      _timer = Timer.periodic(const Duration(seconds: 5), (_) {
        unawaited(_sendUpdate(generation).catchError((
          Object error,
          StackTrace stackTrace,
        ) {
          if (generation != _startGeneration) return;
          _stopped = true;
          _timer?.cancel();
          _timer = null;
          FlutterError.reportError(
            FlutterErrorDetails(
              exception: error,
              stack: stackTrace,
              library: 'live location',
              context: ErrorDescription('while sending a live-location update'),
            ),
          );
        }));
      });
    } finally {
      if (generation == _startGeneration) _starting = false;
    }
  }

  Future<void> _sendUpdate(int generation) async {
    if (_stopped || generation != _startGeneration || _sending) return;
    final expiresAt = _expiresAt;
    if (expiresAt == null || !expiresAt.isAfter(DateTime.now())) {
      await stop();
      return;
    }
    _sending = true;
    try {
      final current = await Geolocator.getCurrentPosition(
        locationSettings: const LocationSettings(
          accuracy: LocationAccuracy.high,
          timeLimit: Duration(seconds: 20),
        ),
      );
      // stop() invalidates the generation while GPS lookup is pending. Do
      // not publish a location update from a revoked sharing session.
      if (_stopped || generation != _startGeneration) return;
      final remainingDuration = expiresAt.difference(DateTime.now());
      if (remainingDuration <= Duration.zero) {
        await stop();
        return;
      }
      position.value = current;
      await _rustService.sendLiveLocationUpdate(
        peerId: peerId,
        conversationId: conversationId,
        liveLocationId: _liveLocationId,
        sequence: _sequence++,
        latitude: current.latitude,
        longitude: current.longitude,
        remainingDuration: remainingDuration,
      );
    } finally {
      _sending = false;
    }
  }

  Future<void> stop() async {
    _startGeneration++;
    _starting = false;
    _stopped = true;
    _timer?.cancel();
    _timer = null;
  }

  void dispose() {
    unawaited(stop());
    position.dispose();
  }
}
