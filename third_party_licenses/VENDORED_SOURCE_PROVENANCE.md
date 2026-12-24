# Copied-source license provenance

This file records the upstream license evidence located during the repository review. It is not proof that every copied file is byte-for-byte identical to an upstream release; compare the source files against the exact imported revisions before distribution.

## `rust/crates/libsqlite3-sys/`

- Upstream project: https://github.com/rusqlite/rusqlite
- The copied `Cargo.toml` declares package `libsqlite3-sys`, version `0.39.1`, and `license = "MIT"`.
- The corresponding upstream MIT text is preserved at `rust/crates/libsqlite3-sys/LICENSE`.
- The copied manifest declares optional `sqlcipher-src = "=421.0.0"` and the feature `bundled-sqlcipher-vendored-openssl`. The feature graph and release artifacts must be verified before claiming SQLCipher is shipped.

## `rust/crates/openmls_sqlite_storage/`

- Upstream project: https://github.com/openmls/openmls/tree/main/sqlite_storage
- The copied `Cargo.toml` declares package version `0.4.0-rc.1` and `license = "MIT"`.
- The OpenMLS MIT text is preserved at `rust/crates/openmls_sqlite_storage/LICENSE`.
- In this branch's root `rust/Cargo.toml`, the build patch points to an upstream Git revision, not this local directory. Treat this local copy as present third-party source that still needs provenance and licensing review even if the current build does not select it.

## SQLCipher Community Edition

- The official SQLCipher Community Edition BSD-style license is included at `third_party_licenses/SQLCIPHER_COMMUNITY_EDITION_LICENSE.txt`.
- Official licensing page: https://www.zetetic.net/sqlcipher/license/
- Official community guidance says the license and copyright statements must be included prominently in the application and documentation, in a user-accessible location.
- This notice does not establish that SQLCipher is present in a compiled artifact.
