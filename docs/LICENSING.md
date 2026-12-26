# Ghost open-source licensing policy

**Status: proposed policy only. No project-wide open-source license is currently effective.**

## 1. Goal and proposed license

The project goal is to publish Ghost under a recognized open-source license. The proposed target is **Apache License, Version 2.0 (SPDX: `Apache-2.0`)**. The Apache Software Foundation identifies Apache-2.0 as OSI-approved; the license grants copyright and patent permissions and has requirements for redistribution and any applicable NOTICE file.

Official text: <https://www.apache.org/licenses/LICENSE-2.0.txt>  
License application guidance: <https://www.apache.org/legal/apply-license.html>  
OSI listing: <https://opensource.org/license/Apache-2.0>

This is a project proposal, not legal advice or a license grant. The root `LICENSE` file is deliberately a no-license placeholder. Do not describe Ghost as open source, distribute it under Apache-2.0, or make the repository public until all rights-holder and third-party clearance gates are complete and the approved full license text is committed.

## 2. Copyright and authority must be verified

Copyright belongs to the actual author or other lawful rights holder for each work. Repository ownership, a project name, a pseudonym, merge rights, or a GitHub account do not by themselves establish copyright ownership or authority to relicense.

The repository history shows commits under multiple GitHub accounts. Account names and commit metadata are evidence to investigate, not proof that the accounts represent different people or the same person. Prepare a private rights-holder matrix for all original code, documentation, designs, images, fonts, icons, copied source, and generated material. Record the relevant commit ranges/files, author, actual rights holder, existing license or permission, and whether that person authorized Apache-2.0. Keep private identity records and signatures out of Git.

A contributor may retain copyright and grant a license to their own contribution; a wholesale copyright assignment is not automatically required for an open-source project. What is required is reliable confirmation that every rights holder has authority to grant the proposed rights. Where any contributor is a minor, do not rely on a self-signed assignment or agreement: obtain parent/guardian involvement and qualified intellectual-property counsel before taking legal steps.

Uncleared files must be excluded from the Apache-licensed release, replaced with independently created material, or separately licensed with clear compatibility and attribution. Do not apply a project-wide license to content the project does not own or control.

## 3. Apache-2.0 adoption and contributor policy

Before adoption, review the exact Apache-2.0 text and decide the copyright notice, attribution, NOTICE handling, source headers (where appropriate), and contribution policy. Apache-2.0 includes an express patent license and conditions for redistribution; do not remove required notices or imply that project trademarks are licensed.

For future contributions, publish a clear policy stating the license under which contributions are submitted and received. Apache-2.0 section 5 addresses contributions intentionally submitted for inclusion. Decide whether a separate contributor license agreement is necessary for project-specific reasons; do not imply that past contributions were retroactively licensed by a policy that did not exist when they were made.

## 4. GitHub platform terms

The GitHub Terms of Service are separate from the project license. The current terms were checked on 26 December 2026; recheck them before adopting a license or changing repository visibility.

- Section D.4 grants GitHub the permissions needed to host, display, reproduce, and operate on content and covers additional permissions for enabled features.
- Section D.5 concerns public content and permits other users to view and fork public repositories through GitHub's service, subject to the terms.
- Section D.6 is the contributor licensing provision: when a repository contains a license notice, contributors license their content under the same terms unless a separate agreement provides otherwise.
- Section E.3 separately addresses GitHub's access to private-repository content and specified feature-related circumstances.

Official terms: <https://docs.github.com/en/site-policy/github-terms/github-terms-of-service>

Do not assume that a private repository is the same as a public repository, that repository visibility replaces a license, or that the project license overrides platform terms.

## 5. Third-party software and assets

Every third-party dependency, SDK, native library, vendored source file, font, image, icon, sticker, map/data source, generated file, and other asset remains governed by its own license and notices. Apache-2.0 for original Ghost material would not relicense those components.

See [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) and [third_party_licenses/](../third_party_licenses/). The existing register is preliminary and does not yet cover all platform-specific packages, native SDKs, operating-system components, or assets. Verify exact dependency graphs and shipped artifacts for each target. In particular, the SQLCipher feature declaration alone does not prove that SQLCipher is present in a distributed binary.

## 6. Required adoption gates

1. Inventory all historical contributors and rights holders for every original work intended to be licensed.
2. Resolve account aliases and verify the actual author/rights holder; obtain valid authorization from each necessary rights holder.
3. Identify any work that cannot be relicensed and remove, replace, or separately license it.
4. Complete per-target SBOMs and license/NOTICE reviews for Rust, Dart/Flutter, Android/Gradle, iOS/CocoaPods, desktop, web, native dependencies, and bundled assets.
5. Verify copied/vendored source provenance, SQLCipher/OpenSSL feature resolution, and actual release binaries.
6. Prepare the final Apache-2.0 copyright/NOTICE materials and a prospective contribution policy.
7. Obtain parent/guardian involvement where required and qualified intellectual-property counsel review of the actual proposed adoption.
8. Commit the exact full Apache-2.0 license text only after the rights holders authorize it; record the approved commit and effective date.
9. Test the in-app open-source notices view against the exact components included in each release.
10. Complete history-aware secret/privacy review and all required CI checks on the final candidate SHA.
11. Obtain an explicit approval from the responsible rights holders before making the repository public or distributing binaries as open source.

Passing CI is not legal clearance. An automated scanner cannot establish authorship, ownership, assignment, consent, license compatibility, or enforceability.

## 7. Current status

- Root `LICENSE`: temporary no-grant notice; **not open source**.
- Proposed target: Apache-2.0; **not yet effective**.
- Rights-holder and historical-contributor clearance: incomplete.
- Full platform/asset license review: incomplete.
- Release/public visibility: NO-GO until the gates above are evidenced.
