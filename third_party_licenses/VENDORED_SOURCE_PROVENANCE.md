# Vendored-source license provenance

This document records exact upstream license texts identified during review. It does not by itself prove that every local file is identical to the cited upstream source; compare the copied code to the exact commit/release before distributing it.

## rusqlite / libsqlite3-sys

- Upstream: https://github.com/rusqlite/rusqlite
- Upstream license text: `RUSQLITE_LIBSQLITE3_SYS_MIT.txt`
- The separate SQLCipher dependency branch contains a copied `libsqlite3-sys` manifest declaring version `0.39.1` and MIT. That copy also declares optional `sqlcipher-src = "=421.0.0"`.
- The manifest and lockfile inconsistency on that branch is documented in `THIRD_PARTY_NOTICES.md`.

## OpenMLS

- Upstream: https://github.com/openmls/openmls
- Upstream revision inspected: `5cd48cd6de554068a024dac3f90316deae1cb0a1`
- Upstream license text: `OPENMLS_MIT.txt`
- The separate dependency branch contains a local copy of `openmls_sqlite_storage` whose manifest declares version `0.4.0-rc.1` and MIT. The root Cargo manifest on that branch patches the package to a Git revision instead of selecting the local directory. The local copy is still part of the repository and requires provenance review.

## SQLCipher Community Edition

- License text: `SQLCIPHER_COMMUNITY_EDITION_LICENSE.txt`
- Official source: https://www.zetetic.net/sqlcipher/license/
- This notice does not establish inclusion in a binary. Check the resolved feature graph and actual release artifacts.
