# Ghost licensing policy

**Status: draft project policy.** This document is not a legal opinion and does not replace the root `LICENSE`.

## 1. Intended model

Ghost is intended to remain proprietary. The root `LICENSE` is a custom proposed notice reserving rights in original Ghost material only where the relevant rights holder actually owns that material or has written authority to license it.

The root file is **DRAFT FOR REVIEW — NOT APPROVED FOR PUBLICATION OR RELIANCE AS A FINAL LICENSE**. It is not a completed contributor agreement, copyright assignment, or proof of ownership. Do not merge it into `main`, make the repository public, or describe it as lawyer-approved until the release gate in [LICENSING_REVIEW_CHECKLIST.md](LICENSING_REVIEW_CHECKLIST.md) is complete.

## 2. Ownership is file- and contributor-specific

The name "Ghost Project" is a project label, not a legal person or proof of copyright ownership. Repository ownership does not automatically mean that the repository owner owns every contribution.

For each original work, retain private records identifying its author and actual rights holder. Obtain valid written permissions or assignments when needed. Do not put private identity documents, signatures, addresses, or other personal records in this repository.

Material created by another contributor remains subject to that contributor's rights unless a valid written agreement or applicable law provides otherwise. Do not accept third-party contributions under an unreviewed custom license or imply that a contributor has assigned their rights merely by opening a pull request.

## 3. GitHub contribution terms

The GitHub Terms of Service effective 27 April 2026 were reviewed for this draft on 26 December 2026:

- Section D.4 addresses the license granted to GitHub and its affiliates to operate and improve the service.
- Section E.3 separately addresses access to private-repository content and additional permissions for enabled features or content supplied as AI-feature input.
- If the repository is public, Section D.5 permits viewing and forking through GitHub's service.
- Section D.6 says that content added to a repository containing a license notice is licensed by the contributor under the same terms, unless a separate agreement provides otherwise.

Read the full current terms at <https://docs.github.com/en/site-policy/github-terms/github-terms-of-service>. Recheck them before changing visibility or accepting contributions. The custom notice cannot override GitHub's terms.

Because Section D.6 may affect contributor content, the exact text and adoption timing of the root license must be reviewed before it is merged into the default branch. If a contributor is a minor, obtain appropriate parent/guardian and qualified legal review before relying on a signature, assignment, or contributor agreement.

## 4. Third-party material

Third-party packages, source, SDKs, native libraries, fonts, icons, images, audio, video, data, generated files, and copied source are not covered by the Ghost proprietary notice. Each component keeps its own license and attribution requirements.

See [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) and [third_party_licenses/](../third_party_licenses/). The register is preliminary. The lockfiles do not replace a complete SBOM or license review, and the current register does not clear Android/Gradle, iOS/CocoaPods, native SDKs, operating-system components, or bundled assets.

The SQLCipher Community Edition notice is included conditionally. The source manifest declares a SQLCipher-related feature, but the inspected lockfile did not resolve the expected `sqlcipher-src` package. Do not state that SQLCipher is shipped until the exact feature graph and release artifacts prove it. If SQLCipher Community Edition is included in a distributed build, its full license and required attribution must be made available to users in the application or accompanying materials, in a user-accessible location.

## 5. Required release gate

Before public release or redistribution:

1. Verify ownership and contributor permissions for every original contribution.
2. Decide and document the contribution model, including how GitHub Terms Section D.6 is handled.
3. Have the proposed root notice reviewed by a parent/guardian and qualified intellectual-property lawyer; determine governing law and any required changes.
4. Generate an exact-version SBOM for each release target.
5. Audit Rust, Dart/Flutter, Android/Gradle, iOS/CocoaPods, native libraries, SDKs, fonts, images, icons, maps, generated code, and bundled assets.
6. Preserve the complete license texts and notices required by each included component.
7. Verify the actual SQLCipher/OpenSSL/SQLite feature graph and shipped binaries.
8. Make all required third-party notices user-accessible in the app or accompanying distribution.
9. Review repository branches, tags, pull requests, commit history, release files, build artifacts, and workflow logs for third-party material, personal information, and secrets.
10. Rerun CI and the strict package-level inventory on the exact release candidate. Investigate every failed or skipped check.
11. Record the reviewed commit SHA and obtain an explicit release approval from the responsible rights holder.

Passing CI is not legal clearance. Automated tools cannot establish ownership, copyright title, license compatibility, trademark rights, or enforceability.

## 6. Change control

Any change to the root `LICENSE`, contributor terms, dependencies, build targets, or bundled assets requires a renewed review. Keep the root notice marked as a draft until all items in the release gate have been completed and the final text has been approved by the relevant rights holder(s) with qualified legal advice.
