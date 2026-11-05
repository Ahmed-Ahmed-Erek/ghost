import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/models/contact.dart';
import 'package:ghost_sovereign/services/rust_service.dart';

final contactsProvider = NotifierProvider<ContactsNotifier, List<Contact>>(
  ContactsNotifier.new,
);

class ContactsNotifier extends Notifier<List<Contact>> {
  /// How often live P2P connectivity is polled to refresh presence flags.
  static const Duration _presenceRefreshInterval = Duration(seconds: 15);

  Timer? _presenceTimer;

  /// Monotonic counter incremented whenever this notifier is disposed.
  /// In-flight presence lookups compare against it and discard stale
  /// results instead of writing state after disposal.
  int _presenceGeneration = 0;

  /// Last known set of connected peer IDs (value-equality strings).
  Set<String> _connectedPeerIds = const <String>{};

  @override
  List<Contact> build() {
    ref.onDispose(_handleDispose);
    _loadContacts();
    _startPresenceMonitoring();
    return [];
  }

  void _handleDispose() {
    _presenceTimer?.cancel();
    _presenceTimer = null;
    // Invalidate any presence lookup that is still in flight.
    _presenceGeneration++;
    _connectedPeerIds = const <String>{};
  }

  Future<void> _loadContacts() async {
    final List<(String, String, String)> rustContacts;
    try {
      // Load contacts from Rust backend (cryptographic peer IDs)
      rustContacts = await ref.read(rustServiceProvider).getContacts();
    } catch (e) {
      // Fallback to empty if Rust fails
      state = [];
      return;
    }

    try {
      _connectedPeerIds = await ref
          .read(rustServiceProvider)
          .getOnlinePeerIds();
    } catch (e) {
      // The P2P node may not be ready yet. Contacts must still load;
      // presence stays offline until the periodic refresh observes peers.
      _connectedPeerIds = const <String>{};
    }

    final DateTime addedAt = DateTime.now();
    state = <Contact>[
      for (final c in rustContacts)
        Contact(
          peerId: c
              .$1, // cryptographic peer ID (base64url encoded Ed25519 public key)
          displayName: c.$2,
          publicKey: c.$3, // peer ID IS the public key
          addedAt: addedAt,
          isOnline: _connectedPeerIds.contains(c.$1),
          status: 'Ghost Contact',
          localNickname: null,
        ),
    ];
  }

  void _startPresenceMonitoring() {
    _presenceTimer?.cancel();
    _presenceTimer = Timer.periodic(
      _presenceRefreshInterval,
      (_) => refreshPresence(),
    );
  }

  /// Re-queries the libp2p swarm for connected peers and updates each
  /// contact's [Contact.isOnline] flag accordingly.
  ///
  /// Error policy: a failed poll keeps the last known presence state so a
  /// transient backend hiccup cannot flap every contact offline.
  /// A no-op fast path avoids rebuilding [state] (and the widget tree) when
  /// nothing changed between polls.
  Future<void> refreshPresence() async {
    final int generation = _presenceGeneration;
    final Set<String> onlineIds;
    try {
      onlineIds = await ref.read(rustServiceProvider).getOnlinePeerIds();
    } catch (e) {
      return;
    }
    if (generation != _presenceGeneration) return; // disposed while awaiting

    _connectedPeerIds = onlineIds;

    if (!_hasPresenceChanged(state, onlineIds)) return;

    state = <Contact>[
      for (final contact in state)
        _withPresence(contact, onlineIds.contains(contact.peerId)),
    ];
  }

  bool _hasPresenceChanged(List<Contact> contacts, Set<String> onlineIds) {
    for (final contact in contacts) {
      if (contact.isOnline != onlineIds.contains(contact.peerId)) {
        return true;
      }
    }
    return false;
  }

  Contact _withPresence(Contact contact, bool isOnline) {
    if (contact.isOnline == isOnline) return contact;
    return Contact(
      peerId: contact.peerId,
      displayName: contact.displayName,
      publicKey: contact.publicKey,
      avatarUrl: contact.avatarUrl,
      addedAt: contact.addedAt,
      isOnline: isOnline,
      status: contact.status,
      localNickname: contact.localNickname,
    );
  }

  Future<void> addContact(String peerId, String name) async {
    if (peerId.isEmpty || name.isEmpty) return;
    if (state.any((c) => c.peerId == peerId)) return;

    // Validate peer ID format (base64url encoded 32-byte Ed25519 public key)
    if (!_isValidPeerId(peerId)) {
      throw ArgumentError(
        'Invalid peer ID format. Must be base64url encoded Ed25519 public key.',
      );
    }

    await ref.read(rustServiceProvider).saveContact(peerId, name, peerId);
    state = [
      ...state,
      Contact(
        peerId: peerId,
        displayName: name,
        publicKey: peerId,
        addedAt: DateTime.now(),
        isOnline: _connectedPeerIds.contains(peerId),
        status: 'Ghost Contact',
      ),
    ];
  }

  bool _isValidPeerId(String peerId) {
    try {
      final decoded = base64Url.decode(peerId);
      return decoded.length == 32;
    } catch (e) {
      return false;
    }
  }

  void removeContact(String peerId) {
    state = state.where((c) => c.peerId != peerId).toList();
  }
}
