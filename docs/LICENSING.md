# GHOST proprietary licensing policy

**Status: DRAFT v1.0 — proprietary source-code policy with a limited personal end-user license for official executable builds. Not final legal advice or release approval.**

## 1. Licensing decision

GHOST's original source code and project materials remain proprietary and all rights are reserved. The root `LICENSE` grants only a narrow permission for an individual to download, install, and run an official executable version of the Application for personal, non-commercial use.

That permission does not grant a source-code license. It does not permit users to copy or publish source code, modify the Application, create derivative works, redistribute or sell the Application, sublicense it, or use it commercially.

The intended permission model is: obtain an official executable only from the Releases page of the current GHOST GitHub repository, install it on a device the user owns or is authorized to use, and use it personally and non-commercially. The repository source tree is not the binary distribution channel. The current app displays the LICENSE text in Settings, but that screen does not present a pre-use agreement or record affirmative acceptance. A reviewed acceptance flow must be implemented before the first use of any distributed executable; the fact that the source repository later becomes public does not change that ordering.

## 2. Rights ownership and project contributors

The project maintainer has stated that there are no outside contributors and that the original project work was created by the maintainer. This is an unverified project statement, not a legal finding. The repository history and all included materials must still be reviewed before release. The maintainer's full legal name is intentionally not repeated in this draft; public attribution must wait for verification and trusted-adult/legal review.

### Public author attribution

The application name is `GHOST`; the creator has selected `EREK AHMED` as the separate public author attribution. The root `LICENSE` therefore carries this notice for original GHOST works: `GHOST — Copyright © 2026 EREK AHMED. All rights reserved.` The actual legal identity and reliable evidence linking that identity to the public attribution should be retained privately outside GitHub; do not publish identity documents, signatures, a home address, or a personal phone number. Egypt's Law No. 82 of 2002, Article 138, recognizes the creator as the author and permits anonymous or pseudonymous publication where the author's identity can still be established without doubt. Article 143 recognizes the author's moral right to claim authorship. These rules do not, by themselves, prove who owns the economic rights in every project component; verify authorship and the relevant Rights Holder separately with qualified Egyptian counsel.

The copyright notice is an attribution and rights-reservation notice, not independent proof of ownership, not a registration certificate, and not a substitute for records of authorship, contributor agreements, or third-party provenance. It applies only to original GHOST works in which the relevant Rights Holder owns or controls the rights; it does not apply to Third-Party Materials.

This project-level statement does not automatically establish ownership of third-party dependencies, copied code, SDKs, fonts, icons, graphics, datasets, generated assets, or material created under an employment, school, client, or other agreement. Each such item must be checked separately.

Keep a private record of the provenance of original code and assets. Do not put personal identity documents, signatures, or private records in Git history.

## 3. End-user permission model

The root `LICENSE` grants an individual end user a limited, non-exclusive, non-transferable, non-sublicensable permission to download, install, and run the official executable Application for personal, non-commercial purposes, using an Official Distribution Channel.

The permission does not include an independent source-code license. If the repository is public, GitHub's Terms of Service separately permit users to view and fork it; those platform permissions are not granted by this EULA and are not eliminated by it. The permission does not include:

- a right under this EULA to obtain or use GHOST source code beyond platform permissions and mandatory law;
- a right under this EULA to copy, modify, adapt, translate, or create derivative works beyond those platform permissions and mandatory law;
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

The intended official channel is the Releases page of this repository:
https://github.com/ma12222333333-ctrl/ghost
It is intended only for official executable builds. The source repository is
separate from binary distribution. If the repository is made public, GitHub's
Terms of Service allow users to view and fork it. A proprietary license does
not technically prevent those platform-authorized actions and does not make
a public repository private. Do not claim that public source is inaccessible
or that public forks are impossible.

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

The draft proposes the laws of the Arab Republic of Egypt as the governing
law, subject to mandatory protections. No exclusive court or dispute forum
has been selected; Egyptian legal counsel must review the choice-of-law and
any venue wording before the License is relied upon.

WIPO Lex currently records Egypt's Law No. 82 of 2002 on the Protection of
Intellectual Property Rights as amended up to Law No. 178 of 2020. Article 140
includes computer programs among protected works. This reference is
background only and does not establish authorship, ownership, contractual
capacity, or enforceability for GHOST:
https://www.wipo.int/wipolex/en/legislation/details/22066

Before relying on the License as a legal instrument or distributing GHOST,
the actual Rights Holder and authority to license each included material must
be verified. The full legal name and private phone number are intentionally
withheld from public files pending approval by an appropriate trusted adult
and qualified Egyptian intellectual-property counsel. No project-specific
public contact route has been designated. The initial draft version is 1.0,
prepared on 27 December 2026, with 27 December 2026 as a proposed effective
date only if all approvals are obtained and the final License is formally
issued; the current draft is not effective merely by stating that date.

Article 44 of Egypt's Civil Code (Law No. 131 of 1948) states that full civil
capacity is attained at twenty-one full Gregorian years; Article 46 addresses
persons who have discernment but have not attained the age of majority.
Because legal capacity and a minor's ability to grant or enter into this
license require fact-specific assessment, a legal representative and
qualified Egyptian counsel must review and approve the final arrangement
before publication or reliance. A pre-use EULA acceptance flow must be
implemented before first use of an official executable. A separate privacy
policy and any service terms are also required for account, messaging,
telemetry, hosted-service, or personal-data processing. This policy is not
legal advice and does not guarantee enforceability.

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

- Root `LICENSE`: draft version 1.0, prepared 27 December 2026.
- Proposed effective date: 27 December 2026, conditional on verified authority, any required legal-representative approval, Egyptian legal review, and formal issuance; it is not effective yet.
- Rights Holder: identity withheld from public draft; ownership, authority, and capacity remain unverified.
- Official binary channel: only this repository's GitHub Releases page; no other channel designated.
- Contact: no project-specific public contact route designated; personal contact details are not published.
- Proposed governing law: Egypt; venue/court terms remain pending legal review.
- End-user acceptance: not implemented; must occur before first use of an official executable.
- Public repository: GitHub permits platform users to view and fork public repositories; the proprietary notice does not prevent those actions.
- Outside contributors: maintainer reports none; history and file provenance still require review.
- Third-party inventory: preliminary and incomplete.
- Historical Apache-2.0 proposal: its planning note was removed from `main`; no open-source license is active.
