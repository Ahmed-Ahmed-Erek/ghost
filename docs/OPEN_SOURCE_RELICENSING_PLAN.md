# Ghost open-source relicensing plan

## Decision proposed

Target license: **Apache License 2.0** (`Apache-2.0`). This is an OSI-approved open-source license published by the Apache Software Foundation. It includes copyright and express patent grants and requires preservation of applicable license and NOTICE material.

Official license: <https://www.apache.org/licenses/LICENSE-2.0.txt>  
Application guide: <https://www.apache.org/legal/apply-license.html>  
OSI listing: <https://opensource.org/license/Apache-2.0>

## Why Apache-2.0 is the candidate

Ghost is software with cryptographic and native components. Apache-2.0 is a widely recognized permissive license with explicit patent provisions. It supports commercial and non-commercial use, modification, and redistribution subject to its terms. This is a proposed project choice only; counsel and all relevant rights holders must review it before activation.

## What must happen before activation

1. Establish the actual rights holder for each original contribution, including all historical commits and assets.
2. Verify whether multiple contributor accounts are aliases or different authors; keep evidence privately.
3. Obtain authorization from every necessary rights holder for the exact Apache-2.0 terms. Do not assume repository ownership or a commit means the account owner owns the copyright.
4. Remove, replace, or separately license any contribution or asset that cannot be cleared.
5. Complete the full third-party inventory and verify all redistribution obligations, including notices in source and binaries.
6. Prepare appropriate project copyright and NOTICE records and a prospective contributor policy.
7. Have a parent/guardian involved where required and obtain qualified intellectual-property counsel review.
8. Replace the no-grant root LICENSE only after approval, with the exact official Apache-2.0 text and the correct copyright/NOTICE material.
9. Record the effective commit SHA, rights-holder approvals, and release decision in the project's private records.

## Interim state

Until those steps are complete, the root LICENSE intentionally grants no project-wide rights. The repository remains private and must not be marketed or distributed as open source. This does not affect rights already granted by third-party licenses for their respective components.

## Important boundaries

- Apache-2.0 does not relicense third-party libraries or assets.
- It does not grant project trademarks or branding rights.
- It does not prove ownership of contributors' work.
- A green CI run does not establish legal title or license compatibility.
- GitHub's Terms of Service remain separate from the project license.
