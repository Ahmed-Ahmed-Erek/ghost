// lib/screens/onboarding/restore_identity_screen.dart
import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import '../../providers/auth_provider.dart';

class RestoreIdentityScreen extends ConsumerStatefulWidget {
  const RestoreIdentityScreen({super.key});

  @override
  ConsumerState<RestoreIdentityScreen> createState() => _RestoreIdentityScreenState();
}

class _RestoreIdentityScreenState extends ConsumerState<RestoreIdentityScreen> {
  final _mnemonic = TextEditingController();
  final _name = TextEditingController();
  final _pin = TextEditingController();

  Future<void> _restore() async {
    final m = _mnemonic.text.trim();
    if (m.split(' ').length < 12) {
      ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Enter a valid 12+ word phrase')));
      return;
    }
    await ref.read(authProvider.notifier).restoreIdentity(m, _name.text.trim(), _pin.text.trim());
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Restore Identity')),
      body: Padding(
        padding: const EdgeInsets.all(24),
        child: Column(
          children: [
            TextField(controller: _mnemonic, maxLines: 3, decoration: const InputDecoration(labelText: 'Mnemonic Phrase', hintText: 'word1 word2 ...')),
            const SizedBox(height: 20),
            TextField(controller: _name, decoration: const InputDecoration(labelText: 'New Display Name')),
            const SizedBox(height: 20),
            TextField(controller: _pin, obscureText: true, keyboardType: TextInputType.number, maxLength: 32, decoration: const InputDecoration(labelText: 'New Security PIN', helperText: '6-32 digits (must match create screen)')),
            const SizedBox(height: 30),
            ElevatedButton(onPressed: _restore, child: const Text('Restore Identity')),
          ],
        ),
      ),
    );
  }

  @override
  void dispose() {
    _mnemonic.dispose();
    _name.dispose();
    _pin.dispose();
    super.dispose();
  }
}
