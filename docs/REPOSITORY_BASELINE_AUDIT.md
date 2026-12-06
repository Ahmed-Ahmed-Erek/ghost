# Ghost — Repository Baseline Audit

**Snapshot date:** 2026-12-05  
**Repository:** `Ahmed1T1/ghost` (private)  
**Default branch:** `main`  
**Audited base revision:** `9ebaa54c48b5836f8e73b9d9409553093dcc8cc2`  
**CI evidence revision:** PR #7 head `5c8e6e6b298688184729ccb250abd1370bd95eb9`

## Scope and confidence

This is a repository and CI baseline review based on source files, manifests, workflow results, and the project's own migration notes. It is **not** an independent cryptographic audit, a complete line-by-line review, or proof of production readiness. CI evidence below is explicitly from the open draft PR #7 head, not from the default branch.

## 1. What is already present

- Flutter/Dart mobile application, with screens, providers, services, localization, and tests under `lib/`.
- Rust workspace under `rust/`, including `core_crypto`, `p2p_network`, `session_store`, telemetry, and an SFU relay crate.
- Flutter/Rust FFI integration through `flutter_rust_bridge = 2.13.0`.
- P2P transport dependencies include libp2p TCP, QUIC, relay, Kademlia, GossipSub, mDNS, AutoNAT, and DCUtR.
- SQLite is built with SQLCipher through `rusqlite`; the code also integrates OpenMLS.
- Android native Kotlin sources are present under `android/app/src/main/kotlin`.
- Test coverage includes Rust unit/integration tests, Flutter tests, WebRTC integration tests, and fuzzing workflows.

Relevant starting points:
- `pubspec.yaml`
- `rust/Cargo.toml`
- `rust/core_crypto/Cargo.toml`
- `rust/p2p_network/Cargo.toml`
- `flutter_rust_bridge.yaml`
- `POST_QUANTUM_MIGRATION.md`

## 2. Post-quantum status — important limits

The repository documents and implements meaningful PQ components:
- ML-KEM-768 for key establishment.
- ML-DSA-65 signatures for identity/MLS authentication.
- A hybrid X3DH path and an X-Wing construction.
- MLS integration with a draft PQ ciphersuite.

However, `POST_QUANTUM_MIGRATION.md` explicitly says the identity migration is **not complete**:
- ML-DSA key rotation certificates are not yet propagated through MLS credentials, linked-device pairing, and remote identity state.
- There is no complete persistent peer rotation-chain / replay / rollback / revocation lifecycle.
- Trusted-device key rotation is not end-to-end.
- Mixed-version peers do not have an interoperable migration or downgrade path.
- The selected MLS PQ ciphersuite and X-Wing format are draft-specific, not finalized interoperable standards.

**Release wording:** do not describe every communication path or the whole product as fully post-quantum protected. Passing KEM vectors or protocol tests does not replace external cryptographic review, interoperability testing, or side-channel analysis.

## 3. Latest CI evidence inspected

The latest inspected Android Build & Test Pipeline run was for PR #7, head revision `5c8e6e6`, on 2026-12-04.

| Check | Observed result | Interpretation |
|---|---|---|
| Rust formatting | Passed | Formatting gate is green on that revision |
| Rust clippy | Passed | Lint gate is green on that revision |
| Rust tests | 301 passed, 1 skipped | Strong regression signal, not proof of correctness |
| ML-KEM-768 ACVP vectors | x86_64 and ARM64 passed | The configured vector tests passed on both runners |
| Fuzz workflow | Passed | The configured fuzz workflow completed successfully |
| Flutter analyze | Passed | Analyzer gate passed |
| Flutter tests | Failed | `Channels empty state golden` differed by 106 pixels (0.02%) |
| Android WebRTC emulator job | Failed before a completed test result | Build exhausted runner disk space while writing `kernel_blob.bin`; this is an infrastructure failure, not evidence that the WebRTC test itself failed |
| `cargo audit` | Failed | 33 advisories were reported in the inspected run |
| `cargo deny check` | Failed | Advisory policy failed; workspace crates also lack declared license metadata / a repository licensing decision |

The CI run links:
- [Android Build & Test Pipeline](https://github.com/Ahmed1T1/ghost/actions/runs/47314067405)
- [Fuzz Testing](https://github.com/Ahmed1T1/ghost/actions/runs/47314067404)
- [Draft PR #7](https://github.com/Ahmed1T1/ghost/pull/7)

Notable dependency findings in the audit output include:
- `libsqlite3-sys` bundled SQLite advisory `RUSTSEC-2026-0459` (the report identifies the bundled SQLite version line as affected).
- Unmaintained `bincode 1.3.3` compatibility dependency (`RUSTSEC-2025-0141`).
- An unmaintained `chrono` advisory.
- Additional DNS / QUIC / networking advisories in the resolved graph.

Do not clear advisories with blanket ignores. First map each advisory to its exact dependency path and reachable code, then upgrade or isolate the affected path. Keep any exception narrow, documented, and time-bounded.

## 4. Prioritized engineering backlog

### P0 — Release and supply-chain gates
1. Produce a machine-readable dependency advisory inventory from the current lockfile, including package path, fixed version, reachability, and exposure.
2. Resolve the bundled SQLite finding while preserving the SQLCipher requirement; validate database migrations, backup/restore, and existing encrypted database compatibility.
3. Remove the legacy bincode 1.x compatibility dependency when the on-disk migration permits it; until then, isolate the parser behind strict size/version gates and document the retirement plan.
4. Resolve the remaining audit findings by updating affected dependency paths; do not suppress broad classes of advisories.
5. Choose and document the project's license / distribution model. Add accurate package metadata and a root license file only after the owner confirms the intended terms.

### P1 — Make CI results trustworthy
1. Inspect the uploaded golden diff for `channels_empty.png`; correct the UI or update the golden only when the intended visual change is verified.
2. Reduce Android emulator disk pressure or move large build outputs to a larger runner. Keep the actual WebRTC test result visible and separate from provisioning failures.
3. Run the full Android WebRTC integration test to completion after the runner issue is resolved.
4. Keep release jobs gated on real green security, Flutter, Rust, and Android integration checks.

### P1 — Complete the PQ identity lifecycle
1. Define a versioned, authenticated peer key-rotation protocol.
2. Persist and validate trusted peer generations and rotation chains; reject rollback, replay, forks, and revoked generations.
3. Carry verified rotation evidence through MLS credentials, remote identity state, and linked-device pairing.
4. Add cross-device rotation/revocation and recovery tests.
5. Specify migration and interoperability behavior for mixed-version peers without silent downgrade.

### P2 — Production validation
1. Exercise direct P2P, relay fallback, NAT traversal, mailbox delivery, reconnect, and offline delivery on real devices and real networks.
2. Validate Android audio routing, camera/screen-share transitions, TURN relay deployment, and call recovery under packet loss.
3. Add release evidence for database restore, device revocation, account recovery, and long-duration group calls.
4. Publish a reproducible architecture / threat-model / protocol-version document so the implemented design can be independently reviewed.

## 5. Immediate next work

The safest next engineering slice is **P0 dependency triage** on a dedicated branch:
- generate the exact `cargo tree -i` paths for the advisories;
- determine the SQLCipher-compatible patched SQLite upgrade;
- separate the legacy bincode compatibility reader from new writes;
- capture before/after audit output and regression tests.

No cryptographic primitive or stored protocol format should be changed as part of a blind dependency bump.


## 6. Consolidation follow-up — 2026-12-07

### Branch inventory and integration decision

The repository currently has these five branches:

- `main` — audited base revision `9ebaa54c48b5836f8e73b9d9409553093dcc8cc2`.
- `fix/p0-android-ci-gates` — Android CI, release-gate, database-key policy, and security-readiness changes.
- `feat/call-media-mode-fix` — call media-mode and recovery changes.
- `audit/repository-baseline-2026-12-05` — this documentation-only audit.
- `chore/fix-session-store-debt-reference` — already merged into `main` by PR #2; no unique changes remain.

The call-media implementation was compared against the P0 branch. The distinct call changes were limited to:

- `lib/providers/call_provider.dart`
- `lib/screens/calls/call_screen.dart`
- `lib/screens/calls/group_calls_screen.dart`
- `lib/src/calls/group_call_manager.dart`

Those four files have been copied into the P0 integration branch for a single-branch validation pass. This is a file-level consolidation, not a claim that the two branch histories are equivalent or that the feature has passed validation.

### Latest validation observed

- P0 PR #1 head: `17421287ebcc9485693e059e1e74eca95ffa1d1e`. The latest observed Android Build & Test Pipeline run (#67) and Fuzz Testing run (#94) both concluded **failure**. The available run summary lists failures in the Android WebRTC emulator, Flutter, Rust test/audit, and ML-KEM vector jobs. The underlying job log payloads were not available during this inspection, so no root cause is asserted.
- Call-feature PR #7 head: `5c8e6e6b298688184729ccb250abd1370bd95eb9`. The inspected Android Build & Test Pipeline run (#52) failed; Flutter tests, Android WebRTC integration, and Rust dependency audit/policy checks were among the failed steps. Both configured ML-KEM vector jobs and the Fuzz Testing run (#79) passed.
- These results are not sufficient to merge the consolidated branch into `main`. Re-run CI on the consolidated head and resolve each failure from its actual diagnostics. Do not regenerate goldens, weaken thresholds, suppress dependency advisories broadly, or bypass release gates just to make CI green.

### Consolidation state and release decision

The integration target remains `fix/p0-android-ci-gates` until the consolidated code passes the required checks. `main` remains unchanged by this consolidation step. Merge to `main` only after the exact consolidated head has green required CI and the outstanding production prerequisites in `docs/PRODUCTION_READINESS.md` have evidence.

This audit remains a repository/CI baseline, not an independent cryptographic audit or a production-readiness certification.
