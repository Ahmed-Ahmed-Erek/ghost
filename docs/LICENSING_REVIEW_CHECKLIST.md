# GHOST licensing and release checklist

**Status:** internal checklist only. This is not a signed contract, legal opinion,
or release approval.

**Current policy:** proprietary source code; limited personal, non-commercial
end-user permission for official executable builds.

## A. Original work and ownership

- [ ] Review the complete Git history across every branch, tag, pull request,
      repository migration, and relevant archived copy.
- [ ] Record the maintainer's statement that there are no outside contributors
      and check the repository history for consistency.
- [ ] Verify that original code and documentation were created by the person
      claiming the rights, and identify any work created under an employer,
      client, school, contractor, or other agreement.
- [ ] Check all copied, adapted, generated, or vendored files for their origin
      and applicable terms.
- [ ] Keep private provenance records where useful; do not put identity
      documents, signatures, or personal records in Git history.
- [ ] Do not infer ownership of a third-party package, SDK, font, icon, image,
      dataset, or other external asset from its presence in this repository.

## B. End-user license and source-code restrictions

- [ ] Confirm the root LICENSE grants only personal, non-commercial use of an
      official executable distributed through an authorized channel.
- [ ] Confirm that the license does not grant a public source-code license.
- [ ] Confirm that users are not granted permission to copy or publish source
      code, modify the Application, or create derivative works.
- [ ] Confirm that users are not granted permission to redistribute, share,
      sell, rent, lease, sublicense, or commercially exploit the Application.
- [ ] Confirm that technical copies strictly necessary for permitted
      installation, updates, backup, or operation are addressed clearly.
- [ ] Confirm that any restrictions on reverse engineering and similar acts
      are qualified by mandatory applicable law.
- [ ] Confirm the notice preserves mandatory statutory exceptions, consumer
      protections, and non-waivable rights.
- [ ] Verify the actual Rights Holder and authorized licensor; do not infer
      ownership from a GitHub account or repository name.
- [ ] Set a verified rights-holder contact route, effective version/date,
      official distribution channel, and any governing-law/forum terms only
      after qualified legal review.
- [ ] Present the EULA before use and implement an appropriate affirmative
      acceptance flow; the current Settings document viewer does not record
      acceptance.
- [ ] Obtain qualified intellectual-property legal review and an appropriate
      trusted adult's review before relying on the License or distributing.

## C. Third-party code, SDKs, and assets

- [ ] Generate a fresh SBOM for each target from the exact release commit and
      feature configuration.
- [ ] Audit locked Cargo and Pub dependencies and preserve the exact required
      license and notice texts for every included package and version.
- [ ] Re-run the corrected license-text classifier and strict inventory on
      the exact release lockfiles; investigate every unresolved entry.
- [ ] Include all required package licenses/notices in the shipped app or
      distribution materials; Flutter's LicenseRegistry page covers its
      collected Dart/Flutter package notices, but Rust Cargo, native, SDK,
      platform, and asset notices still need a complete per-release review.
- [ ] Audit Android Gradle/Maven, iOS CocoaPods, desktop/web system
      dependencies, native SDKs, and platform frameworks.
- [ ] Audit fonts, icons, stickers, images, maps, audio/video, test fixtures,
      sample data, copied source, and generated code.
- [ ] Verify provenance and local modifications for every vendored or copied
      source file.
- [ ] Verify SQLCipher/OpenSSL/SQLite feature resolution in the actual
      shipped binaries.
- [ ] Confirm all third-party license obligations are met. The GHOST License
      cannot override third-party licenses.

## D. Distribution and product delivery

- [ ] Identify the Official Distribution Channel(s) and ensure only approved
      executable builds are published there.
- [ ] Ensure release notes and store descriptions do not promise rights that
      the License does not grant.
- [ ] Check that users receive the applicable end-user terms with or before
      installation, as required by the distribution platform and law.
- [ ] Verify any analytics, accounts, hosted services, privacy notices, and
      data processing terms separately; this License does not replace them.
- [ ] Publish a separate privacy policy and applicable service terms before
      enabling accounts, messaging services, telemetry, or other data processing.
- [ ] Do not publish source archives or public repository forks as part of a
      release unless a separate approved license authorizes that publication.

## E. Repository and release controls

- [ ] Keep the source repository private if public viewing/forking is not
      intended.
- [ ] Review collaborators, deploy keys, tokens, app installations, and
      workflow permissions.
- [ ] Run history-aware secret and privacy scanning across every branch,
      tag, PR head, old commit, release, artifact, and workflow log.
- [ ] Review existing copies and forks before any repository visibility
      change; changing visibility does not erase copies already made.
- [ ] Complete all CI checks on the exact release candidate and investigate
      every failed, skipped, or flaky check.
- [ ] Obtain qualified review of any separate commercial, reseller,
      distribution, or enterprise permission.

## F. Current blockers

- [ ] Repository history and file provenance have not yet been independently
      certified as containing no outside contributions.
- [ ] Third-party, native, platform, and asset inventory is incomplete.
- [ ] The earlier audit reported 104 Cargo rows without collected notice
      files and 8 Flutter SDK pseudo-packages requiring manual review. Six
      first-party Rust crates now reference the root proprietary LICENSE;
      a fresh inventory must confirm the remaining counts.
- [ ] The Pub inventory parser was corrected to inspect resolved package
      LICENSE texts; regression tests are added, but the corrected full CI
      inventory has not yet run.
- [ ] Official distribution channel, verified Rights Holder/contact, EULA
      acceptance flow, and final end-user presentation need legal review.
- [ ] The in-app third-party license screen shows selected notices only and
      is not a complete third-party notice catalogue.
- [ ] Any agreement granting rights beyond personal use needs separate
      review and approval by the actual Rights Holder.
- [ ] Current CI failures must be fixed and rerun on the exact candidate SHA.
- [ ] Public source release or redistribution is not authorized by this
      policy.
