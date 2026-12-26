# GHOST proprietary licensing policy

**Status: proprietary / all rights reserved. No public license grant is made by this policy.**

## 1. Project licensing decision

The current project policy is to keep original GHOST materials proprietary and
to reserve all rights. The root `LICENSE` file is a rights-reservation notice,
not an open-source license and not a general permission to use the software.

Unless the actual Rights Holder gives a separate, express written
authorization, no permission is granted to copy, modify, create derivative
works from, distribute, sublicense, sell, host, or otherwise exploit original
GHOST materials.

This policy does not make a claim over third-party components or over works
the project does not own or control. Those remain subject to their own
licenses and their actual Rights Holders.

## 2. Ownership and contributor clearance

Copyright ownership must be established per work or contribution. Repository
ownership, administrator status, merge permission, account name, commit email,
or possession of source code does not by itself establish ownership of every
file.

Maintain a private rights-holder register identifying, for each original
contribution or asset: the relevant files and commit range, actual author,
actual Rights Holder, any employer/client/third-party interest, existing
license or permission, and the scope of any authorization granted to GHOST.

Do not infer that multiple GitHub accounts belong to one person or that they
belong to different people solely from their names or commit metadata. Resolve
that question using appropriate evidence and keep personal identity records
and signatures out of the repository.

A contributor retains whatever rights they own unless a separate valid
agreement says otherwise. GHOST may only exercise the permissions that the
relevant Rights Holder has actually granted. Unclear or uncleared material
must be excluded, replaced, or separately cleared before a distribution that
requires permission.

## 3. Permission model

Any permitted evaluation, testing, contribution, integration, deployment, or
commercial use must be documented in a separate Written Authorization that
identifies:

- the actual Rights Holder and the authorized recipient;
- the specific files, components, versions, or other materials covered;
- the permitted acts and purpose;
- whether modification, distribution, hosting, or sublicensing is allowed;
- territory, duration, fees (if any), and termination conditions;
- ownership of changes and treatment of third-party components; and
- governing law, dispute forum, and notice/contact details.

Do not infer permission from repository access, a private invitation, review
of a pull request, acceptance of a commit, an issue discussion, or silence.
A limited permission for evaluation does not authorize publication,
distribution, commercial use, or derivative works unless those acts are
expressly included.

Where an enforceable agreement is contemplated, the actual Rights Holders
and recipients, capacity to enter the agreement, and applicable local law
must be verified with qualified adult and intellectual-property legal
review before signature or reliance.

## 4. Scope and legal boundaries

The proprietary notice applies only to original materials for which the
relevant Rights Holder has authority. It does not claim ownership over ideas,
facts, algorithms, procedures, methods of operation, or other subject matter
that applicable law does not protect. It does not prohibit independent
development that does not copy or unlawfully use protected expression.

Restrictions on reverse engineering, automated analysis, text/data mining,
or AI training apply only to the extent permitted by applicable law. Nothing
in the notice removes mandatory legal exceptions, limitations, or rights.

## 5. Third-party software and assets

Third-party packages, source code, SDKs, native libraries, fonts, images,
icons, stickers, maps, generated files, and other assets are not relicensed
by the GHOST notice. Each remains subject to its own license and notices.

See [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) and
[third_party_licenses/](../third_party_licenses/). The register remains
preliminary until every target's dependency graph, native dependencies,
SDKs, and bundled assets have been checked against the actual release
artifacts. A manifest declaration alone is not proof that a dependency is
present in a shipped binary.

## 6. Hosting and repository visibility

The project notice does not override GitHub's Terms of Service or platform
permissions. GitHub documents that public repositories can be viewed and
forked by other GitHub users under its platform terms. Therefore, if public
forking is not intended, the repository must remain private and collaborator
access must be limited to people who need it.

Changing a repository to private does not erase copies or forks already made.
Review repository visibility, collaborators, deploy keys, tokens, release
artifacts, workflow logs, and historical refs before any access change.

Official platform references:
- GitHub repository licensing guidance:
  https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository
- GitHub Terms of Service:
  https://docs.github.com/en/site-policy/github-terms/github-terms-of-service

## 7. No open-source license is currently proposed

The earlier Apache-2.0 proposal is superseded and is not an active project
decision. No Apache-2.0, MIT, GPL, BSD, or other open-source license is
granted by the current GHOST policy. Any future change would require a fresh
review and valid authorization from every relevant Rights Holder for the
materials affected.

## 8. Release and publication gates

Before distributing source or binaries:

1. Verify the actual Rights Holder for every original file and asset included.
2. Record valid Written Authorizations for any permissions relied upon.
3. Generate a per-target software bill of materials and complete all third-party
   license and notice reviews.
4. Verify the actual dependency graph and shipped native libraries for each
   release target.
5. Run a history-aware secret and privacy review over every branch, tag,
   pull request, artifact, and workflow log.
6. Keep repository visibility consistent with the intended access model.
7. Obtain review of the final notice and any separate agreements from the
   relevant adult Rights Holders and qualified intellectual-property counsel.

Passing CI does not establish ownership, permission, license compatibility,
or legal enforceability.

## 9. Current status

- Root `LICENSE`: proprietary rights-reservation notice; no public license grant.
- Project-wide ownership and authority: must be verified per contribution.
- Third-party inventory: preliminary and incomplete.
- Open-source licensing proposal: superseded.
- Public visibility or release: not approved by this policy.
