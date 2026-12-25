# Ghost licensing policy

**Status: working project policy. This document is not a legal opinion or a substitute for the root `LICENSE`.**

## 1. Project license model

Ghost is intended to remain proprietary. The root `LICENSE` is a custom All Rights Reserved notice for original Ghost material only, to the extent that the relevant rights holder actually owns that material.

The root notice does not grant a general open-source, source-available, evaluation, or commercial license. It also does not make the repository public or change GitHub repository visibility.

The root `LICENSE` currently remains marked **DRAFT — NOT READY FOR PUBLICATION**. Do not describe it as a finalized, lawyer-reviewed, or legally guaranteed license.

## 2. What the root notice covers

It covers only original code, documentation, design, text, and other material for which the actual rights holder has the necessary rights.

It does not automatically cover:
- code or assets written by other contributors;
- third-party packages, SDKs, native libraries, fonts, icons, images, stickers, maps, or datasets;
- generated or copied material where separate terms apply; or
- upstream source retained in branches or history.

A project name or pseudonym is not proof that one person owns every contribution. Keep private records of authorship and obtain written permissions or assignments where needed before relying on ownership claims.

## 3. Third-party materials

Each third-party component remains subject to its own license and notices. The root proprietary notice must not be used to override those terms.

See `THIRD_PARTY_NOTICES.md` and `third_party_licenses/`. That register is preliminary and is not a complete Software Bill of Materials (SBOM), compatibility determination, or release clearance. In particular, Android/Gradle, iOS/CocoaPods, native SDKs, operating-system components, and bundled assets need separate review.

## 4. Public GitHub repositories

Before making Ghost public, review the then-current GitHub Terms. GitHub's terms permit public repositories to be viewed and forked within GitHub, and grant GitHub platform rights to host, copy, display, analyze, and otherwise process content as described in those terms. A root proprietary notice cannot override those platform terms.

A GitHub fork permission is not the same thing as a general permission from the rights holder to reuse Ghost outside the scope of GitHub's terms. Do not assume that making a repository public authorizes commercial reuse or redistribution elsewhere.

## 5. Required release checks

Before any public release or redistribution:
1. Verify ownership and contributor permissions for every original contribution.
2. Complete an exact-version SBOM and license/NOTICE review for every shipped target and dependency.
3. Review all branches, tags, historical commits, pull requests, generated files, artifacts, and release binaries.
4. Preserve the license texts and notices required by each third-party component.
5. Review trademark and branding rights separately from copyright.
6. Have a parent/guardian and a qualified intellectual-property lawyer review the custom root notice and ownership records before treating it as final.

## 6. Change control

Any change to the root `LICENSE`, third-party notices, dependency set, build target, or bundled assets must be reviewed before release. Keep the root license marked as a draft until ownership and legal review are complete.

**Do not treat passing CI as legal clearance.** Automated reports can identify missing metadata and notice files, but they cannot decide ownership, license compatibility, or enforceability.
