# GHOST proprietary licensing policy

**Status: proprietary source code with a limited personal end-user license for officially distributed app binaries.**

## 1. Licensing decision

GHOST's original source code and project materials remain proprietary and all rights are reserved. The root `LICENSE` grants only a narrow permission for an individual to download, install, and run an official executable version of the Application for personal, non-commercial use.

That permission does not grant a source-code license. It does not permit users to copy or publish source code, modify the Application, create derivative works, redistribute or sell the Application, sublicense it, or use it commercially.

The intended permission model is: obtain the official binary from a designated distribution channel, install it on a device the user owns or is authorized to use, and use it personally and non-commercially. The current app displays the LICENSE text in Settings, but that screen does not present a pre-use agreement or record affirmative acceptance. A reviewed acceptance flow and appropriate notice before use are still required before relying on the EULA as an end-user contract.

## 2. Rights ownership and project contributors

The project maintainer has stated that there are no outside contributors and that the original project work was created by the maintainer. The repository history and all included materials should still be reviewed before release to confirm that statement for the actual files being distributed.

This project-level statement does not automatically establish ownership of third-party dependencies, copied code, SDKs, fonts, icons, graphics, datasets, generated assets, or material created under an employment, school, client, or other agreement. Each such item must be checked separately.

Keep a private record of the provenance of original code and assets. Do not put personal identity documents, signatures, or private records in Git history.

## 3. End-user permission model

The root `LICENSE` grants an individual end user a limited, non-exclusive, non-transferable, non-sublicensable permission to download, install, and run the official executable Application for personal, non-commercial purposes, using an Official Distribution Channel.

The permission does not include:

- a right to obtain or use GHOST source code;
- a right to copy, modify, adapt, translate, or create derivative works;
- a right to redistribute, share, sell, rent, lease, sublicense, or transfer the Application;
- a right to use GHOST in a paid product, commercial service, or hosted offering; or
- a right to use GHOST branding independently of the official unmodified Application.

Narrow technical copies necessary for permitted installation, updates, backup, or operation are allowed only to the extent described in the root `LICENSE` and permitted by applicable law and platform terms.

Any permission beyond personal, non-commercial use must be separately documented in writing by the actual Rights Holder. A repository invitation, message, issue, or access to a file is not an expanded license.

## 4. Third-party components and assets

Third-party packages, source code, SDKs, native libraries, fonts, images, icons, stickers, maps, and other assets are not relicensed by the GHOST notice. Each remains subject to its own license and notices.

See [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) and
[third_party_licenses/](../third_party_licenses/). The register remains
preliminary until every target's dependency graph, native dependencies,
SDKs, and bundled assets have been checked against the actual release
artifacts. A manifest declaration alone is not proof that a dependency is
present in a shipped binary.

Where a third-party license grants rights that differ from the GHOST License,
those rights apply only to the third-party component covered by that license.
The project must not claim ownership of or impose GHOST restrictions on
third-party material beyond the rights it actually holds. The Settings screen now exposes Flutter/Dart package notices collected by
Flutter's LicenseRegistry, as well as selected manually bundled documents.
It is not yet a complete Rust Cargo, native-library, SDK, or asset notice
catalogue.

## 5. Hosting and repository visibility

The project notice does not override GitHub's Terms of Service or platform
permissions. Public repositories may be viewable and forkable under the
platform's terms. Keep the source repository private if public viewing or
forking is not intended, and limit collaborator and token access.

Changing a repository to private does not erase copies or forks already made.
Review repository visibility, collaborators, deploy keys, tokens, release
artifacts, workflow logs, and historical refs before any access change.

Official platform references:
- GitHub repository licensing guidance:
  https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository
- GitHub Terms of Service:
  https://docs.github.com/en/site-policy/github-terms/github-terms-of-service

## 6. Legal boundaries

Restrictions on reverse engineering, automated analysis, text/data mining, or
similar activities apply only to the extent permitted by applicable law.
Nothing in the root License removes mandatory statutory exceptions,
limitations, consumer protections, or rights that cannot lawfully be waived.

The root License does not select a governing law or dispute forum. Do not add
a jurisdiction-specific clause without review of the applicable facts and
law.

Before relying on the License as a legal instrument or distributing GHOST,
the actual Rights Holder must be verified and the document reviewed with a
qualified intellectual-property lawyer and an appropriate trusted adult
where legal capacity or age may matter. The official distribution channel,
contact route, EULA acceptance process, effective version/date, and any
jurisdiction or dispute terms must be decided with that review. A separate
privacy policy and any service terms are also required for account, messaging,
telemetry, hosted-service, or personal-data processing. This repository policy
is not legal advice and does not guarantee enforceability in every jurisdiction.

## 7. Release and publication gates

Before distributing source or binaries:

1. Verify ownership and provenance for the original code and every asset
   included in the release.
2. Confirm that no outside contribution, copied work, or third-party asset
   is being treated as exclusively owned without a valid basis.
3. Generate a per-target software bill of materials and complete third-party
   license and notice reviews.
4. Verify the actual dependency graph and shipped native libraries for each
   release target.
5. Generate and review the final binary and ensure it is distributed only
   through approved channels under the end-user terms.
6. Run history-aware secret and privacy review over every branch, tag,
   pull request, artifact, and workflow log.
7. Keep repository visibility consistent with the intended source-code
   access model.
8. Obtain qualified legal review of the final License and any separate
   commercial or distribution agreements.

Passing CI does not establish ownership, permission, license compatibility,
or legal enforceability.

## 8. Current status

- Root `LICENSE`: limited personal end-user license for official binaries.
- Original source code: proprietary; no public source-code license.
- Outside contributors: project maintainer reports none; repository history
  and file provenance still require release review.
- Third-party inventory: preliminary and incomplete.
- Open-source licensing proposal: superseded.
- Public source publication or redistribution: not authorized by this policy.
