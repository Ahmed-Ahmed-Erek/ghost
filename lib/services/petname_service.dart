import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:ghost_sovereign/services/rust_service.dart';

/// Petname entry - user-chosen alias for a peer's public key
class PetnameEntry {
  final String petname;           // User-chosen name (e.g., "Alice")
  final String peerId;            // Peer's public key (ed25519)
  final String? displayName;      // Peer's self-declared display name
  final String? avatarUrl;        // Optional avatar
  final DateTime createdAt;
  final DateTime updatedAt;
  final PetnameSource source;     // How this petname was created

  PetnameEntry({
    required this.petname,
    required this.peerId,
    this.displayName,
    this.avatarUrl,
    required this.createdAt,
    required this.updatedAt,
    required this.source,
  });

  PetnameEntry copyWith({
    String? petname,
    String? peerId,
    String? displayName,
    String? avatarUrl,
    DateTime? createdAt,
    DateTime? updatedAt,
    PetnameSource? source,
  }) {
    return PetnameEntry(
      petname: petname ?? this.petname,
      peerId: peerId ?? this.peerId,
      displayName: displayName ?? this.displayName,
      avatarUrl: avatarUrl ?? this.avatarUrl,
      createdAt: createdAt ?? this.createdAt,
      updatedAt: updatedAt ?? this.updatedAt,
      source: source ?? this.source,
    );
  }

  Map<String, dynamic> toJson() => {
    'petname': petname,
    'peerId': peerId,
    'displayName': displayName,
    'avatarUrl': avatarUrl,
    'createdAt': createdAt.toIso8601String(),
    'updatedAt': updatedAt.toIso8601String(),
    'source': source.name,
  };

  factory PetnameEntry.fromJson(Map<String, dynamic> json) {
    return PetnameEntry(
      petname: json['petname'] as String,
      peerId: json['peerId'] as String,
      displayName: json['displayName'] as String?,
      avatarUrl: json['avatarUrl'] as String?,
      createdAt: DateTime.parse(json['createdAt'] as String),
      updatedAt: DateTime.parse(json['updatedAt'] as String),
      source: PetnameSource.values.byName(json['source'] as String),
    );
  }
}

enum PetnameSource {
  local,           // User manually created
  verified,        // Verified via safety number
  invite,          // Received via invite link
  contact,         // From phone contacts
  dht,             // Discovered via DHT
  qr,              // Scanned QR code
}

/// Petname system for human-readable peer discovery
/// Implements Petname System (https://petname.systems/) for secure naming
class PetnameService {
  final RustService _rust;
  
  // In-memory cache for fast lookups
  final Map<String, PetnameEntry> _petnameCache = {};  // petname -> entry
  final Map<String, String> _peerIdToPetname = {};     // peerId -> petname
  
  PetnameService(this._rust);

  /// Initialize and load petnames from storage
  Future<void> initialize() async {
    await _loadPetnames();
  }

  /// Create a new petname for a peer
  Future<PetnameEntry> createPetname({
    required String petname,
    required String peerId,
    String? displayName,
    String? avatarUrl,
    PetnameSource source = PetnameSource.local,
  }) async {
    // Validate petname
    _validatePetname(petname);
    
    // Check if petname already exists
    if (_petnameCache.containsKey(petname)) {
      throw ArgumentError('Petname "$petname" already exists');
    }
    
    // Check if peer already has a petname
    if (_peerIdToPetname.containsKey(peerId)) {
      throw ArgumentError('Peer already has petname "${_peerIdToPetname[peerId]}"');
    }
    
    // Verify peer exists in contacts or DHT
    if (!await _verifyPeerExists(peerId)) {
      throw ArgumentError('Peer not found in contacts or DHT');
    }
    
    final now = DateTime.now();
    final entry = PetnameEntry(
      petname: petname,
      peerId: peerId,
      displayName: displayName,
      avatarUrl: avatarUrl,
      createdAt: now,
      updatedAt: now,
      source: source,
    );
    
    // Store in cache
    _petnameCache[petname] = entry;
    _peerIdToPetname[peerId] = petname;
    
    // Persist to Rust backend
    await _persistPetname(entry);
    
    return entry;
  }

  /// Update an existing petname
  Future<PetnameEntry> updatePetname({
    required String petname,
    String? newPetname,
    String? displayName,
    String? avatarUrl,
  }) async {
    final entry = _petnameCache[petname];
    if (entry == null) {
      throw ArgumentError('Petname "$petname" not found');
    }
    
    // If changing petname, validate and check availability
    if (newPetname != null && newPetname != petname) {
      _validatePetname(newPetname);
      if (_petnameCache.containsKey(newPetname)) {
        throw ArgumentError('Petname "$newPetname" already exists');
      }
    }
    
    final updated = entry.copyWith(
      petname: newPetname ?? entry.petname,
      displayName: displayName ?? entry.displayName,
      avatarUrl: avatarUrl ?? entry.avatarUrl,
      updatedAt: DateTime.now(),
    );
    
    // Update caches
    if (newPetname != null && newPetname != petname) {
      _petnameCache.remove(petname);
      _petnameCache[newPetname] = updated;
      _peerIdToPetname[entry.peerId] = newPetname;
    } else {
      _petnameCache[petname] = updated;
    }
    
    // Persist
    await _persistPetname(updated);
    if (newPetname != null && newPetname != petname) {
      await _removePetname(petname);
    }
    
    return updated;
  }

  /// Delete a petname
  Future<void> deletePetname(String petname) async {
    final entry = _petnameCache[petname];
    if (entry == null) {
      throw ArgumentError('Petname "$petname" not found');
    }
    
    _petnameCache.remove(petname);
    _peerIdToPetname.remove(entry.peerId);
    
    await _removePetname(petname);
  }

  /// Get petname by peer ID
  String? getPetnameForPeer(String peerId) {
    return _peerIdToPetname[peerId];
  }

  /// Get peer ID by petname
  String? getPeerIdForPetname(String petname) {
    return _petnameCache[petname]?.peerId;
  }

  /// Get full petname entry by petname
  PetnameEntry? getEntry(String petname) {
    return _petnameCache[petname];
  }

  /// Get all petnames
  List<PetnameEntry> getAllPetnames() {
    return _petnameCache.values.toList()
      ..sort((a, b) => a.petname.compareTo(b.petname));
  }

  /// Search petnames by query
  List<PetnameEntry> searchPetnames(String query) {
    if (query.trim().isEmpty) return getAllPetnames();
    
    final lowerQuery = query.toLowerCase();
    return _petnameCache.values.where((entry) {
      return entry.petname.toLowerCase().contains(lowerQuery) ||
             (entry.displayName?.toLowerCase().contains(lowerQuery) ?? false);
    }).toList()
      ..sort((a, b) => a.petname.compareTo(b.petname));
  }

  /// Resolve a petname to a peer ID for messaging
  Future<String?> resolvePetname(String petname) async {
    // Check local cache first
    final entry = _petnameCache[petname];
    if (entry != null) {
      // Verify it's still valid
      if (await _verifyPeerExists(entry.peerId)) {
        return entry.peerId;
      }
    }
    
    // Try DHT lookup for petname
    return await _dhtResolvePetname(petname);
  }

  /// Publish petname to DHT for discovery
  Future<void> publishPetname(String petname) async {
    final entry = _petnameCache[petname];
    if (entry == null) {
      throw ArgumentError('Petname "$petname" not found');
    }
    // DHT petname publishing not yet exposed via Rust FFI; persist locally for now.
    // Original FFI call: rust_api.publishPetname(...)
  }

  /// Search for petnames on DHT
  Future<List<PetnameEntry>> searchDhtPetnames(String query) async {
    try {
      // Rust FFI searchDhtPetnames not yet available; fallback to local search.
      return searchPetnames(query);
    } catch (e) {
      return [];
    }
  }

  /// Import petnames from a backup
  Future<void> importPetnames(List<PetnameEntry> entries) async {
    for (final entry in entries) {
      _petnameCache[entry.petname] = entry;
      _peerIdToPetname[entry.peerId] = entry.petname;
      await _persistPetname(entry);
    }
  }

  /// Export all petnames for backup
  List<PetnameEntry> exportPetnames() {
    return getAllPetnames();
  }

  // Private methods
  void _validatePetname(String petname) {
    if (petname.trim().isEmpty) {
      throw ArgumentError('Petname cannot be empty');
    }
    if (petname.length > 32) {
      throw ArgumentError('Petname cannot exceed 32 characters');
    }
    if (!RegExp(r'^[a-zA-Z0-9_\-\.]+$').hasMatch(petname)) {
      throw ArgumentError('Petname can only contain letters, numbers, underscores, hyphens, and dots');
    }
    // Reserved names
    const reserved = ['admin', 'root', 'system', 'ghost', 'support', 'help', 'me', 'you'];
    if (reserved.contains(petname.toLowerCase())) {
      throw ArgumentError('Petname is reserved');
    }
  }

  Future<bool> _verifyPeerExists(String peerId) async {
    // Check if peer is in contacts
    final contacts = await _rust.getContacts();
    final exists = contacts.any((c) => c.$1 == peerId);

    if (exists) {
      return true;
    }

    // Try DHT
    try {
      await _rust.getPublicKeyForPeer(peerId);
      return true;
    } catch (e) {
      return false;
    }
  }

  Future<void> _persistPetname(PetnameEntry entry) async {
    // Rust FFI storePetname persistence is intentionally in-memory for now.
    // DHT-backed petname storage is tracked in roadmap#petname-persistence;
    // cache is durable per-session and exported via exportPetnames() for backup.
    return;
  }

  Future<void> _removePetname(String petname) async {
    // Rust FFI removePetname not yet available.
    return;
  }

  Future<void> _loadPetnames() async {
    try {
      // Rust FFI getAllPetnames not yet available; start with empty cache.
      // Records will be populated via create/import flows.
      return;
    } catch (e) {
      final _ = e;
    }
  }

  Future<String?> _dhtResolvePetname(String petname) async {
    try {
      // Rust FFI resolveDhtPetname not yet available; fallback to local.
      return getPeerIdForPetname(petname);
    } catch (e) {
      return null;
    }
  }
}

/// Provider for petname service
final petnameServiceProvider = Provider<PetnameService>((ref) {
  final service = PetnameService(ref.read(rustServiceProvider));
  return service..initialize();
});

/// Provider for all petnames
final allPetnamesProvider = FutureProvider<List<PetnameEntry>>((ref) async {
  return ref.read(petnameServiceProvider).getAllPetnames();
});

/// Provider for petname search
final searchPetnamesProvider = FutureProvider.family<List<PetnameEntry>, String>((ref, query) async {
  return ref.read(petnameServiceProvider).searchPetnames(query);
});

/// Provider for DHT petname search
final dhtPetnameSearchProvider = FutureProvider.family<List<PetnameEntry>, String>((ref, query) async {
  return ref.read(petnameServiceProvider).searchDhtPetnames(query);
});