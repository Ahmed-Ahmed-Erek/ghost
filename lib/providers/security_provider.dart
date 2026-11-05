// lib/providers/security_provider.dart
import 'package:flutter_riverpod/flutter_riverpod.dart';

final securityProvider = NotifierProvider<SecurityNotifier, Map<String, dynamic>>(SecurityNotifier.new);

class SecurityNotifier extends Notifier<Map<String, dynamic>> {
  @override
  Map<String, dynamic> build() => {
    'pinEnabled': false,
    'biometricEnabled': false,
  };

  void togglePin(bool v) => state = {...state, 'pinEnabled': v};
  void toggleBiometric(bool v) => state = {...state, 'biometricEnabled': v};
}
