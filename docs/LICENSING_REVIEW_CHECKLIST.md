# Open-source relicensing and third-party release checklist

**Status:** internal checklist only; not a legal agreement, legal opinion, or release approval.  
**Proposed target:** Apache License 2.0 (SPDX: `Apache-2.0`).  
**Current state:** no project-wide open-source license is effective.

## A. Rights holders and project history

- [ ] Export and review the complete Git history for every branch, tag, pull request, and relevant repository migration.
- [ ] Build a private contributor/rights-holder matrix covering all original source, docs, designs, images, fonts, icons, and other assets.
- [ ] Resolve whether multiple GitHub accounts are aliases for one person or represent separate contributors; do not infer this from commit email/name alone.
- [ ] For every contribution, identify the actual author and lawful copyright holder, any employer/client/third-party claims, and existing license terms.
- [ ] Obtain documented authorization from every rights holder whose work will be relicensed under Apache-2.0.
- [ ] If any contributor is a minor, involve a parent/guardian and qualified intellectual-property counsel before relying on any agreement, assignment, or consent.
- [ ] Exclude or replace any file whose owner or permission cannot be established. Keep private identity documents and signatures out of Git.

## B. Apache-2.0 adoption

- [ ] Review the complete official Apache-2.0 text and confirm it matches the project's intended permissions and patent terms.
- [ ] Confirm every necessary rights holder authorizes the exact proposed license.
- [ ] Decide the copyright attribution and whether a NOTICE file is needed; preserve all upstream notices.
- [ ] Publish prospective contribution terms and explain how Apache-2.0 section 5 applies.
- [ ] Decide whether a separate contributor agreement is justified; do not apply new terms retroactively to earlier work.
- [ ] Only after approval, replace the root no-grant placeholder with the exact unmodified Apache-2.0 text and appropriate project copyright/NOTICE records.
- [ ] Record the exact effective commit SHA and approval evidence in private project records.

## C. Third-party code, SDKs, and assets

- [ ] Generate a fresh SBOM for every target from the exact release commit and feature configuration.
- [ ] Audit all locked Cargo and Pub packages and preserve exact license/NOTICE texts.
- [ ] Audit Android Gradle/Maven, iOS CocoaPods, desktop/web system dependencies, native SDKs, and platform frameworks.
- [ ] Audit all fonts, icons, stickers, images, maps, audio/video, test fixtures, sample data, copied source, and generated code.
- [ ] Verify upstream provenance and local modifications for every vendored/copied source file.
- [ ] Verify SQLCipher/OpenSSL/SQLite feature resolution and shipped libraries; a manifest declaration alone is insufficient.
- [ ] Resolve incompatible, unknown, non-commercial, attribution, copyleft, source-offer, and patent obligations before release.
- [ ] Make all required notices accessible in the app and accompanying source/binary distributions.

## D. Engineering and release gates

- [ ] Strict package inventory succeeds on the locked dependency graph with no unreviewed unknown licenses or missing required notice texts.
- [ ] History-aware secret scan covers every branch, tag, PR head, historical commit, release, artifact, and workflow log.
- [ ] Review privacy/personal data and repository hygiene before public visibility.
- [ ] All CI checks pass on the exact release candidate; investigate every failed, skipped, or flaky test.
- [ ] Test the in-app notices screen on actual build targets.
- [ ] Obtain explicit rights-holder approval and the required adult/legal review before publication.

## E. Current blockers

- [ ] Contributor and rights-holder permissions are not yet verified.
- [ ] Apache-2.0 has not been activated; root LICENSE is a no-grant placeholder.
- [ ] Full platform, native, and asset inventory is incomplete.
- [ ] CI failures remain under repair and require reruns.
- [ ] Repository remains private; no public release is authorized by this checklist.
