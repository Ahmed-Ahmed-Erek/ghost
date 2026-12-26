# Ghost — Android Production Readiness

**Release channel:** Android first  
**Last reviewed snapshot:** 2026-12-05  
**Decision:** **NO-GO** until every release-blocking gate below is evidenced on the exact release candidate.

This checklist is a conservative release gate, not a declaration that the application is production-ready. The listed snapshot is historical and must not be treated as current validation. A green build, dependency name, passing test vector, or successful unit-test suite does not by itself satisfy a gate. Record the commit SHA, run URL, evidence, owner, and date when closing each item.

## 1. Build and release integrity — P0

- [ ] Required CI passes on the exact release-candidate SHA: Rust formatting, Clippy, full Rust tests, Flutter analysis/tests, Android emulator integration, ML-KEM vector tests on supported architectures, and fuzz workflow.
- [ ] Android JVM unit tests pass, including the database-key recovery guard.
- [ ] cargo audit has no unresolved critical/high exploitable findings; every exception, if ever approved, is narrow, time-bounded, threat-assessed, and reviewed.
- [ ] cargo deny check passes with the project's distribution/licensing decisions explicitly documented. Do not suppress advisories or unknown licenses to obtain a green result.
- [ ] Android release APKs and AAB build successfully with the production toolchain and the intended ABI configuration.
- [ ] Android versionCode/versionName resolve from the committed pubspec version; the release tag version matches it and all generated ABI APK codes are valid. The release workflow rejects a version tag that does not match.
- [ ] Release artifacts are signed with the owner-controlled release key; verify the signer certificate fingerprint against the protected repository variable and retain a secure recovery/rotation plan.
- [ ] Release provenance, source revision, dependency lockfiles, and artifact checksums are retained.
- [ ] A staged rollout and a tested rollback path exist before public distribution.

## 2. Security and privacy — P0

- [ ] A threat model covers malicious peers, compromised devices, metadata exposure, relay/mailbox operators, account recovery, backups, push notifications, spam/abuse, and supply-chain compromise.
- [ ] Every message/call path has a documented encryption and authentication boundary. No security claim is based only on a dependency, UI label, or unused module.
- [ ] An independent review of cryptographic protocol/state-machine code and FFI/unsafe boundaries is complete; findings are tracked and critical/high findings are closed.
- [ ] Key creation, persistence, rotation, revocation, device linking, biometric invalidation, backup, restore, and loss/recovery behavior are tested against existing encrypted user data.
- [ ] Database startup never creates/replaces a database key when existing encrypted database/WAL/journal files are present but the wrapped-key record is missing or incomplete; it fails closed and preserves the files.
- [ ] SQLCipher is verified in the shipped Android binary. Database migration, corruption handling, upgrade/downgrade compatibility, backup/restore, and interrupted-write recovery have regression evidence.
- [ ] Play Integrity is either backed by a deployed trusted server-side verifier with nonce/replay and verdict policy tests, or remains disabled. Client-only verdict enforcement is not acceptable.
- [ ] Production Firebase/FCM configuration is valid and belongs to the production app; production TURN configuration is HTTPS and points to the deployed service; development Key Transparency anchors are absent and the production anchor ceremony is recorded.
- [ ] Permissions, notification payloads, logs, crash reports, and analytics do not expose message content, private keys, recovery material, or unnecessary identifiers.

## 3. Protocol and post-quantum claims — P0

- [ ] The implemented PQ algorithms, protocol versions, and hybrid/fallback behavior are documented precisely for each communication path.
- [ ] ML-KEM vector tests are passing on the supported architectures. This is vector conformance evidence, not FIPS 140 validation or product certification.
- [ ] The documented ML-DSA identity/key-rotation lifecycle is complete across remote identity state, MLS credentials, linked devices, replay/rollback rejection, revocation, and mixed-version peers.
- [ ] Draft-specific MLS PQ ciphersuite and X-Wing encodings have an explicit compatibility/versioning policy and interoperability tests.
- [ ] No unsupported statement claims that every Ghost communication path is fully post-quantum protected.

## 4. Reliability and operations — P0/P1

- [ ] Real-device tests cover direct P2P, relay fallback, NAT traversal, reconnect, offline delivery, app background/foreground, process death, reboot, weak networks, and low storage.
- [ ] Audio/video calls are tested across supported Android devices and real networks, including TURN deployment, permission transitions, ICE restart, packet loss, and group-call lifecycle.
- [ ] Load and soak tests establish capacity limits, bounded queues, retry behavior, overload behavior, and recovery for relay/signaling services.
- [ ] Privacy-preserving crash/ANR monitoring, health checks, alert routing, support diagnostics, incident response, and on-call ownership are operational.
- [ ] Backup/restore, disaster recovery, data-integrity, and rollback drills have been completed and recorded.
- [ ] Measured SLOs exist for crash-free sessions, message delivery, startup, reconnect, call setup, and service availability. Targets must be based on measurements, not guesses.

## 5. Product, privacy and distribution — P1

- [ ] Core user journeys pass on supported devices: onboarding, identity verification, one-to-one and group messaging, media, notifications, device linking/revocation, account recovery, and deletion.
- [ ] Accessibility, localization/RTL, permission prompts, privacy controls, and low-end device behavior are reviewed.
- [ ] Privacy policy, data retention/deletion behavior, store disclosures, support contact, and responsible-disclosure process match the shipped implementation.
- [ ] Release notes and security claims are accurate and scoped to the evidence available for this exact release.

## Known blockers at this snapshot

- The repository's engineering roadmap records unresolved Rust dependency audit and license-policy findings. Track remediation in this repository's issue tracker and do not hide findings with blanket ignores.
- Earlier Android CI evidence recorded a Flutter golden-test failure and an Android emulator disk/provisioning failure. Re-run the tests to completion on the current release candidate; the old run is not evidence for a new SHA.
- The post-quantum migration notes document an incomplete identity key-rotation/revocation and mixed-version lifecycle. Keep product-wide PQ claims scoped until that work is complete.
- The production Key Transparency anchor array is currently empty. Production tags must be blocked until real mirror keys are installed after the offline ceremony; no keys are fabricated by CI.
- Android database key recovery after a lost or invalidated Keystore alias requires a tested, user-safe recovery/migration design. Never silently replace the key for an existing encrypted database.
- A production Play Integrity verifier and the production service/relay operations must be deployed and tested before enabling dependent production behavior.

## Release decision record

- **Current decision:** NO-GO.
- **Candidate commit:** not assigned.
- **Evidence bundle:** not assigned.
- **Approver:** repository owner / release owner.
- **Decision date:** pending.

Change this decision to GO only after every P0 item is evidenced on the exact candidate SHA, operational rollback is rehearsed, and the release owner approves the evidence bundle.
