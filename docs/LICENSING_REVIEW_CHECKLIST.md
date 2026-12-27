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
- [x] Public author attribution selected: `EREK AHMED`; application name
      is `GHOST`. Keep private
      evidence linking that attribution to the actual author outside the
      repository; do not publish a minor's legal name or personal contact
      details without appropriate adult/legal review.
- [ ] Verify the author and the economic-rights holder separately; a public
      copyright notice is attribution, not proof of ownership of every file.
- [ ] Do not infer ownership of a third-party package, SDK, font, icon, image,
      dataset, or other external asset from its presence in this repository.

## B. End-user license and source-code restrictions

- [ ] Confirm the root LICENSE grants only personal, non-commercial use of an
      official executable distributed through an authorized channel.
- [ ] Confirm that the license does not grant a public source-code license.
- [ ] Confirm that the text does not claim to override GitHub's Terms of
      Service: a public repository can be viewed and forked by GitHub users.
- [ ] Confirm the exact limits of platform view/fork rights with qualified
      counsel before making the repository public.
- [ ] Confirm that no broader independent source-code license is granted.
- [ ] Confirm that users are not granted permission to redistribute, share,
      sell, rent, lease, sublicense, or commercially exploit the Application.
- [ ] Confirm that technical copies strictly necessary for permitted
      installation, updates, backup, or operation are addressed clearly.
- [ ] Confirm that any restrictions on reverse engineering and similar acts
      are qualified by mandatory applicable law.
- [ ] Confirm the notice preserves mandatory statutory exceptions, consumer
      protections, and non-waivable rights.
- [ ] Verify the actual Rights Holder, age/capacity issues, and authority to
      license every relevant component; do not infer ownership from a GitHub
      account or repository name.
- [ ] Keep the Rights Holder's full legal name and personal WhatsApp/phone
      details out of public Git history and files unless a trusted adult and
      qualified Egyptian counsel approve publication and its necessity.
- [ ] Verify under Civil Code Articles 44–47 who must act for or approve the
      Rights Holder if the author/maintainer has not attained full legal
      capacity; document the authorized representative's role.
- [ ] Establish a dedicated, non-personal project contact route managed by
      an appropriate adult; no public contact route is currently designated.
- [ ] Record 27 December 2026 as the issue date of project License v1.0;
      do not claim that an end-user contract has taken effect until rights and
      authority are verified, any legally required representative approval is
      obtained, and valid pre-use acceptance is implemented and recorded.
- [x] Confirm Version 1.0 as the issued project-license text published
      on 27 December 2026; legal effect and release approval remain separate
      conditions that must be verified.
- [ ] Confirm the official binary channel is only the Releases page of the
      current GHOST GitHub repository.
- [ ] Have qualified Egyptian counsel review the proposed Egyptian governing
      law and decide whether any court/forum clause is appropriate.
- [ ] Present the EULA before first use of every official executable and
      implement an appropriate affirmative acceptance flow; the Settings
      document viewer does not record acceptance. This must be completed
      before binary distribution, not merely after repository publicity.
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
- [ ] If the source repository is public, clearly acknowledge GitHub's
      view/fork permissions and do not claim the license can technically
      prevent platform-authorized forks.
- [ ] Keep the repository private instead if public source viewing/forking
      is not acceptable.

## E. Repository and release controls

- [ ] Decide repository visibility separately from binary distribution;
      if public, GitHub users can view and fork the repository.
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
- [ ] Rights Holder's legal name and private phone number are withheld from
      public files pending trusted-adult and qualified Egyptian legal review.
- [ ] No project-specific public contact channel has been designated; use a
      dedicated project route managed by an appropriate adult after review.
- [ ] Proposed Egypt governing-law clause and any court/forum wording need
      qualified Egyptian legal review.
- [ ] The issued project-license text does not by itself create an
      accepted end-user contract; verify rights-holder authority, any legally
      required representative approval, qualified legal review, and valid
      pre-use acceptance before relying on contractual restrictions.
- [ ] The official binary distribution channel is the current repository's
      GitHub Releases page only.
- [ ] EULA acceptance flow must be implemented before first use of binaries.
- [ ] The in-app third-party license screen shows selected notices only and
      is not a complete third-party notice catalogue.
- [ ] Any agreement granting rights beyond personal use needs separate
      review and approval by the actual Rights Holder.
- [ ] Current CI failures must be fixed and rerun on the exact candidate SHA.
- [ ] Public visibility, if selected, necessarily allows GitHub platform
      users to view and fork; the proprietary license cannot technically
      block those platform actions.
