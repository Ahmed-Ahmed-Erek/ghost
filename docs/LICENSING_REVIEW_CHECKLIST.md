# Licensing and third-party release review checklist

**Document status:** internal review checklist — not a legal agreement, legal opinion, or release approval.  
**Review date:** 26 December 2026  
**Current legal branch:** `migration/imported/legal/proprietary-license-and-third-party-notices`  
**Current review PR:** [#4 — Proprietary license and third-party notices](https://github.com/ma12222333333-ctrl/ghost/pull/4)

## A. Copyright ownership and contributors

- [ ] Identify the actual rights holder for each original work that the project intends to treat as proprietary.
- [ ] Keep private evidence of authorship, creation dates, and any transfers or permissions. Do not commit identity documents or signatures.
- [ ] Identify every person who contributed source code, documentation, designs, UI assets, images, fonts, audio, or other material.
- [ ] Obtain and review written permissions or assignments where the project needs rights beyond those the contributor already grants.
- [ ] Review employer, school, client, prior-project, and third-party ownership restrictions where relevant.
- [ ] Where a contributor is a minor, obtain parent/guardian and qualified legal review before relying on a signature or assignment.
- [ ] Do not claim that the project pseudonym "Ghost Project" is a legal entity or the owner of all repository content.

## B. Root proprietary notice

- [ ] Confirm the final public attribution and copyright notice without publishing unnecessary personal information.
- [ ] Confirm that the definition of covered material matches the actual files and ownership records.
- [ ] Decide whether the project wants a simple all-rights-reserved notice or a negotiated custom license; do not add unnecessary contractual terms.
- [ ] Have counsel review the scope, permitted uses, exceptions, warranty language, liability language, governing law, forum, and permission process.
- [ ] Confirm that the notice does not purport to override third-party licenses, mandatory law, or GitHub's terms.
- [ ] Approve the exact final text and record the commit SHA on which it is adopted.

## C. GitHub terms and contribution handling

- [ ] Recheck the current GitHub Terms of Service immediately before adoption or a visibility change.
- [ ] Review Sections D.4, D.5, and D.6 and Section E.3 as they apply to the actual repository settings and use of GitHub features.
- [ ] Decide how contributions will be accepted and whether a separate contributor agreement is needed.
- [ ] Do not merge the current draft into `main` or accept contributions under it before this review is complete.
- [ ] If the repository becomes public, account for GitHub's in-service view/fork permissions and any existing forks.

Official terms: <https://docs.github.com/en/site-policy/github-terms/github-terms-of-service>

## D. Third-party software and assets

- [ ] Generate a fresh SBOM from the exact release commit and build configuration.
- [ ] Verify exact licenses and required notices for every resolved Cargo and Pub package.
- [ ] Separately inventory Android/Gradle/Maven, iOS/CocoaPods, platform SDKs, native libraries, and operating-system components.
- [ ] Review every font, icon, image, sticker, map tile/data source, audio/video asset, and generated/copied file.
- [ ] Preserve all required upstream copyright, license, patent, NOTICE, attribution, source-offer, and modification notices.
- [ ] Verify the exact provenance and license of copied source under `rust/crates/`.
- [ ] Verify whether SQLCipher Community Edition is actually compiled or distributed. The manifest feature alone is not proof.
- [ ] If SQLCipher Community Edition is shipped, show its complete copyright notice, license conditions, and disclaimer in a user-accessible location in the app or accompanying materials.
- [ ] Verify whether OpenSSL, SQLite, or other integrated components are included and preserve their applicable notices.

## E. Build and release checks

- [ ] Run `python3 scripts/audit_dependency_licenses.py --strict` with the actual locked toolchains.
- [ ] Review every unresolved license record and every package for which no license/notice text was collected.
- [ ] Review all workflow artifacts, release archives, app bundles, binaries, branch heads, tags, pull requests, and relevant history.
- [ ] Run a history-aware secret scan across every ref; rotate any credential found in history.
- [ ] Review privacy and personal-data disclosures in files and build artifacts.
- [ ] Rerun all required CI workflows on the exact candidate SHA and investigate failed, skipped, or inconclusive checks.
- [ ] Confirm that a user-facing third-party notices page exists and contains the exact notices required for the components actually shipped.
- [ ] Obtain explicit approval from the responsible rights holder(s) before publishing or distributing.

## F. Current known status

- The root `LICENSE` remains a draft and is not approved for publication or reliance.
- `THIRD_PARTY_NOTICES.md` is a preliminary register based on the inspected `main` snapshot, not a complete SBOM or legal clearance.
- The register counts 615 Cargo and 234 Pub lockfile entries; it does not cover all platform-native dependencies, SDKs, fonts, or assets.
- The repository contains selected upstream license texts for OpenMLS, rusqlite/libsqlite3-sys, and SQLCipher Community Edition. Their applicability to a specific release still requires build and provenance verification.
- Earlier CI runs for the legal/audit branch failed, but the available connection did not return detailed step logs. Those failures must be diagnosed and rerun.
- This checklist does not authorize a public release.
