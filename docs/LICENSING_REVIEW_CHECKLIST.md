# GHOST proprietary licensing and rights-clearance checklist

**Status:** internal checklist only. This is not a signed contract, legal opinion,
or release approval.  
**Current policy:** proprietary / all rights reserved. No public license grant.

## A. Rights holders and project history

- [ ] Review the complete Git history across every branch, tag, pull request,
      repository migration, and relevant archived copy.
- [ ] Build and maintain a private rights-holder register for original code,
      documentation, designs, fonts, icons, images, and other assets.
- [ ] Verify actual authors and lawful Rights Holders; do not infer identity
      or ownership from GitHub account names or commit metadata alone.
- [ ] Identify any employer, client, co-author, contractor, or third-party
      claim that could affect ownership or permission.
- [ ] Record existing licenses, assignments, written permissions, and their
      exact scope.
- [ ] Do not treat repository ownership, merge rights, or project maintenance
      as ownership of every contribution.
- [ ] Exclude, replace, or separately clear any material whose ownership or
      permission cannot be established.
- [ ] Keep private identity documents, signatures, and personal records out
      of Git history.

## B. Proprietary rights reservation

- [ ] Confirm the root LICENSE says all rights are reserved and makes no
      public/open-source license grant.
- [ ] Confirm the notice applies only to material actually owned or
      controlled by the relevant Rights Holder.
- [ ] Confirm no implied copyright, patent, trademark, or sublicensing grant
      is made.
- [ ] Ensure the notice does not purport to restrict mandatory statutory
      exceptions or rights that cannot lawfully be excluded.
- [ ] Confirm the notice does not claim ownership over ideas, methods,
      algorithms, or independent work that copyright law does not protect.
- [ ] Have the actual Rights Holders and a qualified intellectual-property
      lawyer review the notice before relying on it as a legal instrument.

## C. Separate permissions and contributions

- [ ] Use a separate written agreement for every approved evaluation,
      testing, contribution, deployment, hosting, distribution, or commercial
      permission.
- [ ] Identify the Rights Holder, recipient, covered materials, permitted
      acts, purpose, duration, territory, fees (if any), and termination terms.
- [ ] Specify whether modification, redistribution, hosting, or sublicensing
      is allowed; do not rely on implied permission.
- [ ] Record the ownership and licensing treatment of changes and
      contributions.
- [ ] Obtain appropriate adult and legal review before signing or relying on
      agreements where a party's legal capacity or age may matter.
- [ ] Do not publish contributor identity documents or signatures in Git.

## D. Third-party code, SDKs, and assets

- [ ] Generate a fresh SBOM for each target from the exact release commit and
      feature configuration.
- [ ] Audit locked Cargo and Pub dependencies and preserve required license
      and notice texts.
- [ ] Audit Android Gradle/Maven, iOS CocoaPods, desktop/web system
      dependencies, native SDKs, and platform frameworks.
- [ ] Audit fonts, icons, stickers, images, maps, audio/video, test fixtures,
      sample data, copied source, and generated code.
- [ ] Verify provenance and local modifications for every vendored or copied
      source file.
- [ ] Verify SQLCipher/OpenSSL/SQLite feature resolution in the actual
      shipped binaries.
- [ ] Confirm all third-party license obligations are met. The proprietary
      GHOST notice cannot override third-party licenses.

## E. Repository and release controls

- [ ] Keep the repository private if public viewing/forking is not intended.
- [ ] Review collaborators, deploy keys, tokens, app installations, and
      workflow permissions.
- [ ] Run history-aware secret and privacy scanning across every branch,
      tag, PR head, old commit, release, artifact, and workflow log.
- [ ] Review existing copies and forks before any repository visibility
      change; changing visibility does not erase copies already made.
- [ ] Complete all CI checks on the exact release candidate and investigate
      every failed, skipped, or flaky check.
- [ ] Obtain approval from the relevant Rights Holders and qualified legal
      review before publication or distribution.

## F. Current blockers

- [ ] Actual Rights Holders and authority must be verified for every original
      contribution.
- [ ] Third-party, native, platform, and asset inventory is incomplete.
- [ ] Any separate permission agreement must be reviewed and signed by
      people with legal authority to do so.
- [ ] Current CI failures must be fixed and rerun on the exact candidate SHA.
- [ ] Public release or visibility change is not approved.
