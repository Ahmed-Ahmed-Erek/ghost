# Ghost public-repository and release-readiness audit

**Review date:** 24 December 2026  
**Default branch inspected:** `main` at `9ebaa54c48b5836f8e73b9d9409553093dcc8cc2`  
**Decision:** **NO-GO for public visibility and public release until the blockers below are resolved.**  
**Scope:** repository metadata, current branches and open PRs, selected manifests/lockfiles, workflow configuration, generated local files, and existing project audit documents. This is not a line-by-line source review, an independent security or cryptographic audit, or a legal opinion.

## 1. Repository state and branch inventory

The repository was private at the time of inspection. The default branch is `main`. The following refs were found and compared against `main`:

| Branch | Difference from main | Finding |
|---|---:|---|
| `main` | baseline | Default branch. No root README, SECURITY.md, or CONTRIBUTING.md was present when inspected. |
| `fix/p0-android-ci-gates` | 115 commits ahead | Large integration branch; draft PR #1 targets main. Includes application, Rust, CI, and production-readiness changes. |
| `chore/ci-free-tier-optimization-2026-12-22` | 119 commits ahead | Draft PR #2 targets `fix/p0-android-ci-gates`, not main. Includes the P0 branch plus workflow changes. |
| `audit/repository-baseline-2026-12-05` | 1 commit ahead | Adds the repository baseline audit documentation. |
| `chore/dependency-refresh-2026-12-08` | 71 commits ahead | Dependency/security update branch; not a completed release candidate. |
| `chore/dependency-refresh-sqlcipher-2026-12-08` | 112 commits ahead | Contains copied Rust source and a manifest/lockfile inconsistency described below. Upstream license files were added during this review. |
| `feat/call-media-mode-fix` | 65 commits ahead | Separate call-media feature branch; do not assume it is validated or equivalent to the integration branch. |
| `chore/fix-session-store-debt-reference` | 1 commit behind | Its change is already represented on main; the branch ref remains. |
| `legal/proprietary-license-and-third-party-notices` | separate PR branch | Draft PR #3; contains the proprietary-license draft, preliminary notices, SQLCipher notice, and the inventory script. |

Open PRs #1, #2, and #3 were all still drafts and unmerged. PR #2 is based on the P0 integration branch, not main. Do not merge any of these solely to make the repository public.

Tags and release artifacts were not fully inspectable through the available repository connection. They are **not cleared** by this review. Before changing visibility, inspect tags, releases, attached binaries, workflow artifacts, and all historical refs for secrets, copied code, personal data, and third-party notices.

## 2. Confirmed repository hygiene issues on main

The following tracked files are generated or local-environment files and should not be committed:

- `ios/Flutter/Generated.xcconfig`
- `ios/Flutter/flutter_export_environment.sh`

Both contain local Codespaces paths such as `/home/codespace/toolchains/flutter` and `/workspaces/ghost`. These are not credentials, but they expose machine-specific paths and make the repository non-portable.

The following IDE state files were also present:

- `.idea/workspace.xml`
- `.idea/modules.xml`

The workspace XML records IDE state. It is not required to build the application. Remove these files from version control and ignore `.idea/`.

A separate hygiene PR should add the missing root documentation and ignore rules, then remove these generated files. This audit document does not remove anything from main.

## 3. Secret scanning limitations

A limited set of indexed code searches on the default branch for common patterns (private-key headers, Google API-key prefix, GitHub-token prefix, client-secret, API-key, and password assignment) returned no matches.

This is **not** a clean secret-scan result. The search does not certify all files, all branches, deleted files, Git history, PR refs, workflow logs, artifacts, or external service dashboards. Run a dedicated history-aware secret scanner over every ref and historical commit before making the repository public. Rotate any credential that may have been committed, even if later deleted.

## 4. Dependency and license status

The main lockfiles contain 615 Cargo package entries and 234 Pub package entries (849 name/version entries total). This is only a package inventory, not license verification. Native Android Gradle/Maven and iOS CocoaPods dependencies, SDKs, operating-system libraries, fonts, images, icons, stickers, maps, generated code, and other assets remain outside that count.

PR #3 contains the expanded register and a script. The script's strict mode has been corrected to fail for unresolved/SDK-only license records, packages without locally collected notice text, and Cargo all-features fallback. The script still cannot certify native platform dependencies, assets, provenance, or compatibility; it is a report generator, not a legal sign-off.

The SQLCipher dependency branch has missing notices now supplied, but the dependency graph is inconsistent: its manifest asks for rusqlite 0.41.1 and local libsqlite3-sys 0.39.1, while the same branch's Cargo.lock still shows rusqlite 0.37.0 and libsqlite3-sys 0.35.0 and no sqlcipher-src entry. Main also declares the SQLCipher feature while the inspected main lockfile had no sqlcipher-src entry. Resolve and verify both graphs with the actual toolchain and build artifacts; do not assume SQLCipher is present.

## 5. Workflow and CI findings

The main build workflow uses pinned commit SHAs for several actions, but the inspected workflow also contains mutable version-tag references (including `actions/cache@v4` and `ReactiveCircus/android-emulator-runner@v2`). Pin remaining actions to verified full commit SHAs and review permissions, triggers, and third-party action ownership.

PR #1's own description records unresolved `cargo audit` and `cargo deny` findings, a failed/incomplete WebRTC emulator run, and release gates still open. PR #2's description records an earlier failed fuzz run and a build run that failed before jobs were reported; it explicitly asks to keep the PR in draft until fresh CI validation is obtained. These descriptions are not proof of the current head's status; rerun checks on the exact candidate SHA.

Main-branch protection was previously reported as absent. Verify current protection/rulesets and require review plus passing checks before relying on PR-only integration.

## 6. Application production-readiness status

The production-readiness checklist on the P0 branch says **NO-GO**. It requires, among other things, an independent cryptographic review, a complete key rotation/revocation lifecycle, production Key Transparency anchors, a server-side Play Integrity verifier or disabled feature, database-key recovery tests, real-device WebRTC/network testing, deployed relay/service operations, privacy/data-flow review, and tested rollback/recovery procedures.

Passing primitive test vectors or a successful CI run cannot substitute for those system-level checks. Do not claim that every communication path is post-quantum protected or that Ghost is production-ready unless the exact release candidate has evidence for those claims.

## 7. Public-visibility release gate

Do not make the repository public until all of the following are completed:

- Run a history-aware secret scan across every branch, tag, PR head, and historical commit; inspect artifacts and workflow logs; rotate any exposed credentials.
- Remove generated local files and unnecessary IDE state; review all other tracked files for machine paths and personal information.
- Review every branch and draft PR, including copied source, old lockfiles, and code that will become visible when the repository is public.
- Complete a per-target SBOM and exact license/NOTICE audit for Rust, Dart/Flutter, Android/Gradle, iOS/CocoaPods, native libraries, SDKs, and all bundled assets.
- Validate the intended SQLCipher feature graph and actual release binaries; resolve Cargo.lock/manifest mismatches.
- Pin all workflow actions to full commit SHAs, verify permissions and triggers, add branch protection/rulesets, and rerun CI on the exact final candidate SHA.
- Review data flows and privacy disclosures against the actual implementation.
- Obtain an adult/legal review of copyright ownership, contributor rights, the proposed Apache-2.0 relicensing and third-party license compatibility. A project pseudonym does not prove ownership or transfer contributors' rights.
- Have a responsible release owner review the complete evidence and explicitly approve the visibility change.

## 8. Important platform permission

A project-level license does not remove GitHub's own public-repository permissions. GitHub's Terms say public content can be viewed and forked within the service, and grant platform permissions to reproduce content through GitHub functionality. Review the current Terms before changing visibility; the custom license cannot override them.

## 9. Audit conclusion

The repository is **not ready for public visibility** on the evidence currently available. Some documentation and notice work has been added to draft branches, and two missing MIT license texts plus SQLCipher's license were preserved on the SQLCipher branch. The core blockers remain: history-wide secret scanning, full branch/tag/artifact review, complete package/platform/assets licensing, SQLCipher/Cargo resolution, workflow pinning and validation, and the project's existing P0 production-readiness gates.


## 10. Follow-up hygiene PR created on 24 December 2026

A separate draft PR was opened from `chore/public-repository-hygiene-2026-12-24` to `main`:

- PR #4: https://github.com/Ahmed-Ahmed-Erek/ghost/pull/4
- Adds the root `README.md`, `SECURITY.md`, and `CONTRIBUTING.md`.
- Adds ignore rules for `.idea/`, `ios/Flutter/Generated.xcconfig`, `ios/Flutter/flutter_export_environment.sh`, and `*.xcuserstate`.
- Removes the two tracked IDE state files and the two generated iOS local-environment files listed above.

PR #4 is draft and unmerged. These hygiene changes are proposed, not present on `main`.

The legal/audit PR #3 was also expanded after the initial branch inventory to include the public-release audit, strict package-level license inventory workflow, upstream MIT notices for rusqlite/libsqlite3-sys and OpenMLS, and vendored-source provenance notes. It remains draft and unmerged.

The branch/PR list in Sections 1–2 describes the baseline at the time it was first inspected; use the live GitHub refs and PR pages for the current state.


## 11. CI result observed for the hygiene PR candidate

The GitHub Actions Build & Test Pipeline run associated with PR #4's head revision `42a3232a073091b6bd6705294b1d5e27dde1b607` completed with conclusion **failure** (run ID `51549129043`, run #69). The Rust tests, Flutter tests, Android WebRTC integration, x86_64 and ARM64 ML-KEM jobs, and Linux/macOS/Windows desktop builds were all reported as failed; web, iOS, and Android release jobs were skipped.

The connector returned no step summaries for those jobs and the job-log download endpoint returned unavailable blobs. Therefore, the failure's root cause is **unknown** from the evidence available here. Do not attribute the failure to the documentation/generated-file changes, and do not treat it as harmless or ignore it. Retrieve the run's full job logs in GitHub Actions and rerun the pipeline on the exact current PR head before merging. The PR remains draft.


## 12. CI result observed for legal/audit PR #3

The latest inspected PR #3 head at that point (`e8622ed8890b52f553346dceb9cae69fe9b7eb28`) had two completed GitHub Actions runs:

- Build & Test Pipeline run #73 (`51549432033`): failed. Rust, Flutter, Android WebRTC, both ML-KEM architecture jobs, and Linux/macOS/Windows desktop builds were all reported failed; iOS, web, and Android release jobs were skipped.
- Dependency License Inventory run #5 (`51549432016`): the single package-inventory job was reported failed.

The connector returned empty step summaries and unavailable log blobs for these jobs. The root causes are **unknown**. In particular, the package-inventory result does not establish whether the failure occurred during toolchain setup, dependency resolution, Cargo metadata, Pub metadata, the strict gate, or report generation. Retrieve the actual GitHub Actions logs and rerun both workflows on the current PR head before merge. Do not describe this workflow as passing.


### Latest rerun status (24 December 2026)

After the audit PR was updated, its latest inspected head `c8e62ecb8b4281c6375967347d54e7c85b73d017` produced Build & Test Pipeline run #75 (`51549667300`) with conclusion **failure** and Dependency License Inventory run #6 (`51549667341`) with conclusion **failure**. The individual job summaries show the package inventory job failed, but no step-level diagnostics or downloadable logs were returned. The failure point remains unknown. The pipeline's failed jobs are described in the run summaries above; retrieve logs directly from GitHub Actions and diagnose before merging.

The hygiene PR's updated head `7d6a7eebe1cb75e7b69fa2fd905f0c4bc96bb9de` produced Build & Test Pipeline run #74 (`51549561598`), also **failure** across the core test/build jobs. Full step diagnostics were unavailable. Do not merge either PR until the failed runs are understood and required checks pass on the exact heads.


## 13. Open-source licensing proposal and CI repair — 26 December 2026

The new repository's legal review branch has been retitled and redirected from a proprietary-license draft to an open-source relicensing proposal:

- Branch: `migration/imported/legal/proprietary-license-and-third-party-notices`
- Draft PR: https://github.com/ma12222333333-ctrl/ghost/pull/4
- Proposed target: Apache License 2.0 (SPDX: `Apache-2.0`), subject to rights-holder clearance.
- Root `LICENSE`: temporary no-grant notice. It is deliberately **not** an open-source license and grants no project-wide permission.
- `docs/OPEN_SOURCE_RELICENSING_PLAN.md`, `docs/LICENSING.md`, and `docs/LICENSING_REVIEW_CHECKLIST.md` describe the required rights-holder, contributor, third-party, and release gates.
- The PR remains Draft. Historical GitHub author accounts have not been conclusively mapped to actual rights holders, and no authorization has been recorded to relicense all original work.
- The project must not be called open source, the root LICENSE must not be replaced with an operative Apache-2.0 grant, and repository visibility must not be changed until the relevant rights holders authorize it and the required legal review is complete.

Engineering changes made on this branch include the official `material_ui` migration for Flutter 3.50, matching localization delegate migration in CI, packaging the Material/Cupertino license notices in the in-app notices screen, adding Linux GStreamer development libraries, installing `unzip` before Windows Flutter setup, restoring the explicit production **NO-GO** checklist, and reclaiming runner disk before Android emulator creation.

The earlier WebRTC emulator failure was diagnosed from the job log: the emulator's default userdata partition required approximately 7.37 GB, while only approximately 3.82 GB was available. The emulator never started; `adb device not found` was a consequence, not the root cause. The workflow now removes unused preinstalled NDKs and large unused toolchains before creating the emulator. This change requires a fresh CI run to verify.

The strict license-inventory job also found that the committed `pubspec.lock` does not match the current `pubspec.yaml`. The workflow now regenerates dependencies, emits the generated lockfile into the job log for controlled repair, and fails with a clear diagnostic until the exact regenerated lockfile is committed. Do not bypass `--enforce-lockfile` or treat a failed inventory as clearance.

The production-readiness checklist remains **NO-GO**. A clean build does not establish cryptographic security, operational readiness, copyright ownership, or license compatibility. The current candidate must pass CI on its exact final SHA, and the full platform/native/asset inventory and history-wide secret/privacy checks must be completed before public visibility.

**Decision remains NO-GO for merge, public visibility, and distribution as open source until all technical and legal gates are evidenced.**
