import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/providers/call_provider.dart';
import 'call_screen.dart';

/// Dedicated incoming call screen with prominent accept/reject.
/// Wraps [CallScreen] logic but provides full-screen incoming UX even when
/// app was in background (triggered via push notification or foreground service).
class CallIncomingScreen extends ConsumerWidget {
  final String callId;
  final String peerId;
  final String peerName;
  final bool isVideo;

  const CallIncomingScreen({
    super.key,
    required this.callId,
    required this.peerId,
    required this.peerName,
    this.isVideo = false,
  });

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final call = ref.watch(callProvider);
    final isRinging = call?.callId == callId && call?.state == CallState.ringing && call?.isIncoming == true;

    return Scaffold(
      backgroundColor: Colors.black,
      body: SafeArea(
        child: Column(
          children: [
            const Spacer(),
            CircleAvatar(
              radius: 64,
              backgroundColor: Colors.white12,
              child: Text(peerName.isNotEmpty ? peerName[0].toUpperCase() : '?',
                  style: const TextStyle(fontSize: 48, color: Colors.white)),
            ),
            const SizedBox(height: 24),
            Text(peerName, style: const TextStyle(color: Colors.white, fontSize: 28, fontWeight: FontWeight.bold)),
            const SizedBox(height: 8),
            Text(isVideo ? 'Incoming Video Call...' : 'Incoming Voice Call...',
                style: const TextStyle(color: Colors.white70, fontSize: 18)),
            if (!isRinging) ...[
              const SizedBox(height: 16),
              const Text('Connecting...', style: TextStyle(color: Colors.white54)),
            ],
            const Spacer(),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 32, vertical: 24),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                children: [
                  _ActionButton(
                    icon: Icons.call_end,
                    label: 'Decline',
                    color: Colors.red,
                    onTap: () async {
                      await ref.read(callProvider.notifier).answerCall(false);
                      if (context.mounted) Navigator.of(context).pop();
                    },
                  ),
                  _ActionButton(
                    icon: Icons.call,
                    label: 'Accept',
                    color: Colors.green,
                    onTap: () async {
                      await ref.read(callProvider.notifier).answerCall(true);
                      if (context.mounted) {
                        unawaited(Navigator.of(context).pushReplacement(
                          MaterialPageRoute(
                            builder: (_) => CallScreen(
                              peerId: peerId,
                              peerName: peerName,
                              isVideo: isVideo,
                              isIncoming: true,
                            ),
                          ),
                        ));
                      }
                    },
                  ),
                ],
              ),
            ),
            const SizedBox(height: 16),
          ],
        ),
      ),
    );
  }
}

class _ActionButton extends StatelessWidget {
  final IconData icon;
  final String label;
  final Color color;
  final VoidCallback onTap;
  const _ActionButton({required this.icon, required this.label, required this.color, required this.onTap});

  @override
  Widget build(BuildContext context) {
    return Column(
      children: [
        GestureDetector(
          onTap: onTap,
          child: CircleAvatar(radius: 36, backgroundColor: color, child: Icon(icon, color: Colors.white, size: 32)),
        ),
        const SizedBox(height: 8),
        Text(label, style: const TextStyle(color: Colors.white, fontSize: 14)),
      ],
    );
  }
}
