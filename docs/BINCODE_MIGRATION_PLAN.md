# Bincode compatibility and migration plan

## Current format boundary

The Rust workspace currently uses two bincode generations for deliberately separate purposes:

- **New writes:** bincode 2.x. Control-plane frames use fixed-width integer encoding, carry the `WIRE_CODEC_VERSION` marker (`2`), and are capped at 256 KiB. Media/file frames use a separate 8 MiB ceiling.
- **Live network reads:** versioned bincode 2.x only. The network decoder checks the version marker and frame size before decoding. Legacy, unprefixed bincode 1.x network frames are rejected.
- **Locally persisted state reads:** `bincode_deserialize_persisted` first attempts the versioned bincode 2.x format, then uses the fixed-int bincode 1.3 compatibility reader for older locally stored group/channel state. The persisted-state reader enforces the 256 KiB size ceiling. This fallback is not a network decoder.

The version marker is not a substitute for application-level authentication, signature verification, authorization, or semantic validation. Callers must continue to enforce the relevant checks for the data being processed.

## Compatibility invariants

Do not remove or change these invariants without a separately tested migration:

1. New bincode control-plane writes carry the version-2 prefix.
2. The live network path rejects legacy unprefixed frames.
3. Persisted-state reads accept both the current version-2 representation and the legacy fixed-int representation.
4. A legacy string can begin with the same byte as the version-2 marker. The reader must therefore retain its current complete-decode/consumed-length check before deciding whether to use the legacy fallback.
5. Persisted state is bounded to 256 KiB before deserialization. Do not relax the bound or introduce an unbounded deserializer.
6. The persisted-state fallback is read-only compatibility. New writes must not produce the legacy format.

## Existing regression coverage

The protocol tests in `rust/src/protocol.rs` include:

- `bincode_frame_has_mandatory_v2_prefix`
- `legacy_writer_is_rejected_by_live_reader`
- `persisted_state_reader_accepts_bincode_v1_and_v2`
- `persisted_state_reader_rejects_oversized_input`
- `bincode_serialize_enforces_control_ceiling`

Keep these tests and extend them with representative persisted-state fixtures whenever the stored schema changes.

## Safe removal plan for the legacy reader

The bincode 1.3 compatibility dependency may be removed only after all of the following have been completed and evidenced:

1. Inventory every persisted group/channel record and every read/write path that can contain the legacy representation, including backups and restore flows.
2. Implement an explicit, versioned, idempotent migration for each affected store. It must read legacy data within the existing bound, validate the decoded structure and its application-level invariants, then write the new version atomically.
3. Preserve the old record until the new record has been durably written and successfully read back. A crash or interrupted migration must be safely retryable and must not discard the only valid copy.
4. Test upgrades from representative legacy fixtures, upgrades from the immediately preceding format, interrupted migrations, repeated migration attempts, backup/restore, corrupt records, and oversized records.
5. Establish the minimum supported application version and an evidence-based end to the legacy-data support window. Do not infer that no legacy data remains merely because new installs use version 2.
6. Remove the fallback and its dependency only after the supported upgrade/restore policy no longer requires legacy reads. Confirm the final dependency graph and rerun the complete Rust, Flutter/FFI, Android, and persistence regression suites.

## Current status

**Not migrated.** The compatibility reader is intentionally retained because it protects access to locally persisted data written by older app versions. This document records the existing boundary and the conditions for a future removal; it does not claim that a migration has been implemented or that the legacy dependency is safe to remove today.
