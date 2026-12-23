# Third-Party Notices and License Register

**Status: preliminary register — not a release clearance.**
**Scope inspected:** the `main` branch manifests and lockfiles available when this file was prepared (23 December 2026).

This file is separate from the root `LICENSE`. The root license applies only to original Ghost material actually owned by the named Ghost copyright holder. It does not replace, modify, or override any third-party license.

## 1. Compliance rule

Every third-party component keeps its own copyright and license. This includes direct and transitive packages, native libraries, SDKs, platform integrations, fonts, images, icons, stickers, generated code, copied source, and bundled data.

Before redistributing a source archive, application, binary, container, or other build, the release owner must:

1. Identify every component that is actually included in that release, including transitive and platform-specific dependencies.
2. Record the exact package name, version, source, copyright holder, SPDX license expression, and any required notices.
3. Include the exact license text and notices required by each component's license in the source and/or binary distribution as required by that license.
4. Check attribution, patent, source-offer, modification-marking, trademark, and binary-redistribution requirements.
5. Make any notices required to be user-accessible available in the application (for example, an About / Open Source Licenses screen).
6. Repeat the audit whenever dependencies, features, build targets, or bundled assets change.

A reference or link in this file is not a substitute for a required copy of a license text or notice.

## 2. Lockfile inventory

The inspected `main` branch contains:

- `rust/Cargo.lock`: 615 package entries.
- `pubspec.lock`: 234 package entries.

These counts include transitive dependencies and may include more than one version of a package. The lockfiles pin versions; they do **not** constitute a complete license inventory and do not themselves grant rights to use any dependency.

The resolved lockfiles are the source of truth for the package versions at that revision. A new build may resolve differently if lockfiles or build configuration change.

## 3. Key components identified in the Rust dependency set

The following are notable components visible in the `main` Rust manifests/lockfile. This table is deliberately not represented as a complete inventory of all 615 Cargo package entries.

| Component | Resolved version in inspected lockfile | License / compliance note | Upstream source |
|---|---:|---|---|
| OpenMLS family (`openmls`, `openmls_basic_credential`, `openmls_rust_crypto`, `openmls_traits`, `openmls_sqlite_storage`) | 0.9.1 / 0.6.0 / 0.6.0 / 0.6.0 / 0.3.0 | OpenMLS upstream repository identifies the project as MIT-licensed. Preserve the OpenMLS copyright and permission notice for any included OpenMLS code. | https://github.com/openmls/openmls |
| Rust libp2p | 0.57.1 | MIT. Preserve the upstream copyright and permission notice for any included libp2p code. | https://github.com/libp2p/rust-libp2p |
| `rusqlite` and `libsqlite3-sys` | 0.37.0 / 0.35.0 | MIT for these Rust crates. Bundled native database sources may have separate notices; see the conditional SQLCipher / SQLite notes below. | https://github.com/rusqlite/rusqlite |
| AWS-LC Rust bindings (`aws-lc-rs`) and native component (`aws-lc-sys`) | 1.18.0 / 0.44.0 | Upstream identifies `aws-lc-rs` as Apache-2.0 OR ISC. `aws-lc-sys` contains additional upstream code and has a more complex combined notice expression. Preserve the exact license files shipped with the resolved packages; do not summarize this as a single MIT license. | https://github.com/aws/aws-lc-rs |
| OpenSSL Rust build packages (`openssl-src`, `openssl-sys`) | 300.6.1+3.6.3 / 0.9.117 | OpenSSL 3.x is under Apache License 2.0. Preserve the license and any required NOTICE / attribution material for the exact version actually built and distributed. | https://github.com/openssl/openssl |
| `ring` | 0.17.14 | Check the exact package's included license and third-party notices; do not infer the license from other crypto packages. | https://github.com/briansmith/ring |
| `flutter_rust_bridge` (Rust side) | 2.13.0 | Preserve the exact upstream license and any generated-code notices. | https://github.com/fzyzcx/flutter_rust_bridge |

### SQLCipher and SQLite — feature/build verification required

The `rust/Cargo.toml` manifest declares the `rusqlite` feature
`bundled-sqlcipher-vendored-openssl`. However, the inspected
`rust/Cargo.lock` did not contain a package entry named `sqlcipher-src`.
That discrepancy must be checked against the actual Cargo feature graph and
the native libraries in the release artifact before claiming which SQLCipher
or OpenSSL code is shipped.

If SQLCipher Community Edition is actually compiled into or distributed with
Ghost, its BSD-style license and attribution requirements apply independently
of the Ghost proprietary license. Zetetic requires its copyright notice,
license conditions, and disclaimer to be reproduced in the application
and/or accompanying materials, in a user-accessible location. The current
upstream license text snapshot is retained at:

- `third_party_licenses/SQLCIPHER_COMMUNITY_EDITION_LICENSE.txt`
- Official source: https://www.zetetic.net/sqlcipher/license/SQLCIPHER_COMMUNITY_EDITION_LICENSE.txt
- Compliance guidance: https://www.zetetic.net/sqlcipher/community/

If SQLite source is bundled, preserve its public-domain / attribution
information as applicable. If OpenSSL is included through a vendored build,
preserve OpenSSL's Apache-2.0 license and the notices for any integrated
components in the exact shipped version.

Do not treat the presence of a Cargo feature declaration by itself as proof
that a specific native library is present in a given release binary. Inspect
the resolved feature tree and final artifacts.

## 4. Flutter / Dart dependencies

The inspected `pubspec.lock` pins Flutter/Dart packages, including the
following application and development dependencies:

```text
app_links 6.4.1
audioplayers 6.7.1
cached_network_image 3.4.1
collection 1.19.1
crypto 3.0.7
emoji_picker_flutter 4.4.0
encrypt 5.0.3
fast_contacts 5.0.1
ffi 2.2.0
file_picker 10.3.10
firebase_core 3.15.2
firebase_messaging 15.2.10
flutter_lints 5.0.0
flutter_local_notifications 18.0.1
flutter_map 7.0.2
flutter_riverpod 2.6.1
flutter_rust_bridge 2.13.0
flutter_secure_storage 10.3.4
flutter_webrtc 1.6.2+hotfix.3
geolocator 14.0.2
google_fonts 6.3.3
http 1.6.0
image_picker 1.2.2
intl 0.20.3
latlong2 0.9.1
local_auth 2.3.0
mobile_scanner 7.4.2
mockito 5.8.1
path 1.9.1
permission_handler 11.4.0
qr_flutter 4.1.0
record 6.2.1
share_plus 12.0.2
sqflite 2.4.2
uuid 4.6.0
video_player 2.10.1
window_manager 0.4.3
```

This is a convenience list, not an exhaustive list of all 234 resolved
package entries. Each listed package and each transitive package retains its
own license. The actual license must be read from the exact resolved package
archive/source and recorded in the release SBOM. The same applies to the
Flutter and Dart SDKs, Android/iOS SDKs, Firebase SDKs pulled in by plugins,
native CocoaPods/Gradle dependencies, and any fonts or other assets.

In particular, the use of `google_fonts` does not make every font free of
separate licensing conditions: each font family and bundled font file must
be checked against its own license.

## 5. Non-main branches and copied source

This register is based on `main`; it does not repair or certify other
branches, old commits, draft pull requests, or release artifacts.

A prior inspection identified copied third-party source on
`chore/dependency-refresh-sqlcipher-2026-12-08`, including:

- `rust/crates/libsqlite3-sys/`
- `rust/crates/openmls_sqlite_storage/`

The copied manifests identify these upstream projects as MIT-licensed and
point to the rusqlite and OpenMLS upstream repositories. The copies must
carry the original upstream LICENSE files and preserve copyright headers,
license notices, and any additional notices. The Ghost proprietary license
must not be applied to those copied directories.

Before making the whole repository public, separately inspect every branch,
tag, draft PR, commit history, workflow artifact, and distributed build.
A root license file added to `main` does not retroactively remove or replace
the licenses attached to material already present on another branch or in
repository history.

## 6. Required release gate

This register is **not yet a complete Software Bill of Materials (SBOM)** and
does not certify that the repository or an application release is cleared
for public redistribution.

Before public release or binary distribution, complete and retain all of
the following:

- A machine-generated SPDX or CycloneDX SBOM for each target build.
- A license scan of all direct and transitive Rust, Dart, Gradle, CocoaPods,
  Android, iOS, and native dependencies.
- Exact license texts and copyright / NOTICE files for every included
  component, including bundled native source and generated code.
- A provenance and license review for images, fonts, icons, stickers, maps,
  and other assets.
- A branch / history review for copied code and missing notices.
- A user-accessible third-party notices screen or equivalent documentation
  wherever a component's license requires it.
- A final human review of license compatibility and redistribution rights.

Do not use this file as a substitute for legal advice or a completed
dependency-license audit.
