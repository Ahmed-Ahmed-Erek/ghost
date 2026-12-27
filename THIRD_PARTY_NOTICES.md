# Third-Party Notices and License Register

**Status: preliminary register — not a release clearance.**
**Scope inspected:** the `main` branch manifests and lockfiles available when this file was prepared (23 December 2026). This is a preliminary inventory, not a release-specific SBOM.

GHOST's original source code is proprietary. The root `LICENSE` grants an individual a limited, personal, non-commercial permission to use an official executable release only. It does not relicense third-party components, which remain governed by their own licenses and notices.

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
| AWS-LC Rust bindings (`aws-lc-rs`) and native component (`aws-lc-sys`) | 1.18.0 / 0.44.0 | Upstream identifies `aws-lc-rs` as Apache-2.0 OR ISC. The upstream `aws-lc-sys` notice identifies the combined expression `ISC AND (Apache-2.0 OR ISC) AND OpenSSL`. Preserve every applicable license file and notice from the exact resolved package. | https://github.com/aws/aws-lc-rs |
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
of GHOST's proprietary end-user license. Zetetic requires its copyright notice,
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
license notices, and any additional notices. The GHOST end-user license must not be applied to those copied directories.

Before making the whole repository public, separately inspect every branch,
tag, draft PR, commit history, workflow artifact, and distributed build.
The GHOST end-user license does not retroactively remove or replace the
licenses attached to material already present on another branch or in
repository history.


## 6. Complete resolved package-name inventory (license status still pending)

The following appendices enumerate package names and exact versions parsed
from the two lockfiles on `main`. They improve traceability, but they are
**not a license determination**. A package's license must be verified from
the exact resolved source/archive and its bundled files. A package may have
multiple copyright holders or license files, and a single SPDX expression
may not describe bundled native code or assets.

### Rust / Cargo — `615` locked package entries

- `addr2line@0.25.1`
- `adler2@2.0.1`
- `aead@0.5.2`
- `aead@0.6.1`
- `aes@0.8.4`
- `aes@0.9.3`
- `aes-gcm@0.10.3`
- `aes-gcm@0.11.1`
- `aho-corasick@1.1.5`
- `allo-isolate@0.1.27`
- `alloc-no-stdlib@2.0.4`
- `alloc-stdlib@0.2.4`
- `android_log-sys@0.3.2`
- `android_logger@0.15.1`
- `android_system_properties@0.1.6`
- `anyhow@1.0.104`
- `argon2@0.5.3`
- `arrayref@0.3.9`
- `arrayvec@0.7.8`
- `asn1-rs@0.7.2`
- `asn1-rs-derive@0.6.0`
- `asn1-rs-impl@0.2.0`
- `async-channel@2.5.0`
- `async-compression@0.4.43`
- `async-io@2.6.0`
- `async-trait@0.1.92`
- `asynchronous-codec@0.7.0`
- `atomic@0.5.3`
- `atomic-waker@1.1.2`
- `attohttpc@0.30.1`
- `autocfg@1.5.1`
- `aws-lc-rs@1.18.0`
- `aws-lc-sys@0.44.0`
- `backtrace@0.3.76`
- `base-x@0.2.11`
- `base16ct@1.0.0`
- `base256emoji@1.0.2`
- `base45@3.2.0`
- `base64@0.22.1`
- `base64@0.23.1`
- `base64ct@1.8.3`
- `bincode@1.3.3`
- `bincode@2.0.1`
- `bincode_derive@2.0.1`
- `bindgen@0.72.1`
- `bip39@1.2.0`
- `bitcoin_hashes@0.11.0`
- `bitflags@2.13.1`
- `blake2@0.10.6`
- `blake3@1.8.7`
- `block-buffer@0.10.4`
- `block-buffer@0.12.1`
- `brotli@8.0.4`
- `brotli-decompressor@5.0.3`
- `bs58@0.5.1`
- `build-target@0.4.0`
- `bumpalo@3.20.3`
- `bytemuck@1.25.2`
- `byteorder@1.5.0`
- `bytes@1.12.1`
- `cc@1.4.4`
- `cesu8@1.1.0`
- `cexpr@0.6.0`
- `cfg-if@1.0.4`
- `cfg_aliases@0.2.2`
- `chacha20@0.9.1`
- `chacha20@0.10.2`
- `chacha20poly1305@0.10.1`
- `chacha20poly1305@0.11.0`
- `chrono@0.4.45`
- `cipher@0.4.4`
- `cipher@0.5.2`
- `clang-sys@1.9.1`
- `cmake@0.1.58`
- `cmov@0.5.4`
- `combine@4.6.8`
- `compression-codecs@0.4.38`
- `compression-core@0.4.32`
- `concurrent-queue@2.5.0`
- `console_error_panic_hook@0.1.7`
- `const-oid@0.9.6`
- `const-oid@0.10.2`
- `const-str@0.4.3`
- `constant_time_eq@0.4.2`
- `core-foundation@0.9.4`
- `core-foundation@0.10.1`
- `core-foundation-sys@0.8.7`
- `core-models@0.0.7`
- `core_crypto@0.1.0`
- `cpubits@0.1.1`
- `cpufeatures@0.2.17`
- `cpufeatures@0.3.1`
- `crabgrind@0.3.1`
- `crc32fast@1.5.1`
- `critical-section@1.2.0`
- `crossbeam-channel@0.5.16`
- `crossbeam-deque@0.8.8`
- `crossbeam-epoch@0.9.20`
- `crossbeam-utils@0.8.22`
- `crunchy@0.2.4`
- `crypto-bigint@0.7.10`
- `crypto-common@0.1.7`
- `crypto-common@0.2.2`
- `ctr@0.9.2`
- `ctr@0.10.1`
- `ctutils@0.4.7`
- `curve25519-dalek@4.1.3`
- `curve25519-dalek@5.0.0`
- `curve25519-dalek-derive@0.1.1`
- `dart-sys@4.1.5`
- `dashmap@5.5.3`
- `data-encoding@2.11.1`
- `data-encoding-macro@0.1.21`
- `data-encoding-macro-internal@0.1.19`
- `delegate-attr@0.3.1`
- `der@0.7.10`
- `der@0.8.2`
- `der-parser@10.0.0`
- `deranged@0.5.8`
- `digest@0.10.7`
- `digest@0.11.3`
- `displaydoc@0.2.7`
- `dtoa@1.0.11`
- `dunce@1.0.5`
- `ecdsa@0.17.0`
- `ed25519@2.2.3`
- `ed25519@3.0.0`
- `ed25519-dalek@2.2.0`
- `ed25519-dalek@3.0.0`
- `either@1.18.0`
- `elliptic-curve@0.14.1`
- `env_filter@0.1.4`
- `equivalent@1.0.2`
- `errno@0.3.14`
- `event-listener@5.4.2`
- `event-listener-strategy@0.5.4`
- `fallible-iterator@0.3.0`
- `fallible-streaming-iterator@0.1.9`
- `fastbloom@0.17.0`
- `fastrand@2.5.0`
- `ff@0.14.0`
- `fiat-crypto@0.2.9`
- `fiat-crypto@0.3.0`
- `find-msvc-tools@0.1.11`
- `flate2@1.1.10`
- `flutter_rust_bridge@2.13.0`
- `flutter_rust_bridge_macros@2.13.0`
- `fnv@1.0.7`
- `foldhash@0.1.5`
- `foldhash@0.2.0`
- `form_urlencoded@1.2.2`
- `fs_extra@1.3.0`
- `futures@0.3.34`
- `futures-bounded@0.3.0`
- `futures-channel@0.3.34`
- `futures-core@0.3.34`
- `futures-executor@0.3.34`
- `futures-io@0.3.34`
- `futures-lite@2.6.1`
- `futures-macro@0.3.34`
- `futures-rustls@0.26.0`
- `futures-sink@0.3.34`
- `futures-task@0.3.34`
- `futures-timer@3.0.3`
- `futures-util@0.3.34`
- `generic-array@0.14.7`
- `getrandom@0.2.17`
- `getrandom@0.3.4`
- `getrandom@0.4.3`
- `ghash@0.5.1`
- `ghash@0.6.0`
- `ghost_sfu_relay@0.1.0`
- `ghost_sovereign_core@7.7.0`
- `ghost_telemetry@0.1.0`
- `gimli@0.32.3`
- `glob@0.3.4`
- `gloo-timers@0.2.6`
- `group@0.14.0`
- `h2@0.4.19`
- `hashbrown@0.14.5`
- `hashbrown@0.15.5`
- `hashbrown@0.17.1`
- `hashlink@0.10.0`
- `hashlink@0.12.1`
- `hax-lib@0.3.7`
- `hax-lib@0.4.2`
- `hax-lib-macros@0.3.7`
- `hax-lib-macros@0.4.2`
- `hax-lib-macros-types@0.3.7`
- `hax-lib-macros-types@0.4.2`
- `heck@0.5.0`
- `hermit-abi@0.5.2`
- `hex@0.4.3`
- `hex_fmt@0.3.0`
- `hickory-net@0.26.1`
- `hickory-proto@0.26.1`
- `hickory-resolver@0.26.1`
- `hkdf@0.12.4`
- `hkdf@0.13.0`
- `hmac@0.12.1`
- `hmac@0.13.0`
- `hpke-rs@0.8.0`
- `hpke-rs-crypto@0.8.0`
- `hpke-rs-libcrux@0.8.0`
- `hpke-rs-rust-crypto@0.8.0`
- `http@1.5.0`
- `http-body@1.1.0`
- `http-body-util@0.1.5`
- `httparse@1.10.1`
- `hybrid-array@0.4.14`
- `hyper@1.11.1`
- `hyper-rustls@0.27.9`
- `hyper-util@0.1.20`
- `iana-time-zone@0.1.65`
- `iana-time-zone-haiku@0.1.2`
- `icu_collections@2.3.0`
- `icu_locale_core@2.3.0`
- `icu_normalizer@2.3.0`
- `icu_normalizer_data@2.3.0`
- `icu_properties@2.3.0`
- `icu_properties_data@2.3.0`
- `icu_provider@2.3.1`
- `idna@1.1.0`
- `idna_adapter@1.2.2`
- `if-addrs@0.15.0`
- `if-watch@3.2.2`
- `igd-next@0.17.1`
- `indexmap@2.14.1`
- `inout@0.1.4`
- `inout@0.2.5`
- `ipconfig@0.3.4`
- `ipnet@2.12.1`
- `itertools@0.13.0`
- `itoa@1.0.18`
- `jni@0.21.1`
- `jni@0.22.4`
- `jni-macros@0.22.4`
- `jni-sys@0.3.1`
- `jni-sys@0.4.1`
- `jni-sys-macros@0.4.1`
- `jobserver@0.1.35`
- `js-sys@0.3.85`
- `jsonwebtoken@9.3.1`
- `k256@0.14.0`
- `keccak@0.1.6`
- `keccak@0.2.2`
- `kem@0.3.0`
- `lazy_static@1.5.0`
- `libc@0.2.189`
- `libcrux-aead@0.0.10`
- `libcrux-aes@0.0.10`
- `libcrux-chacha20poly1305@0.0.10`
- `libcrux-curve25519@0.0.9`
- `libcrux-ecdh@0.0.9`
- `libcrux-ecdsa@0.0.9`
- `libcrux-ed25519@0.0.10`
- `libcrux-hacl-rs@0.0.6`
- `libcrux-hkdf@0.0.9`
- `libcrux-hmac@0.0.9`
- `libcrux-hmac-drbg@0.0.2`
- `libcrux-intrinsics@0.0.9`
- `libcrux-kem@0.0.10`
- `libcrux-macros@0.0.4`
- `libcrux-ml-dsa@0.0.11`
- `libcrux-ml-kem@0.0.11`
- `libcrux-p256@0.0.9`
- `libcrux-p384@0.0.1`
- `libcrux-platform@0.0.4`
- `libcrux-poly1305@0.0.7`
- `libcrux-secrets@0.0.7`
- `libcrux-sha2@0.0.9`
- `libcrux-sha3@0.0.11`
- `libcrux-traits@0.0.9`
- `libloading@0.8.9`
- `libm@0.2.16`
- `libp2p@0.57.1`
- `libp2p-allow-block-list@0.7.0`
- `libp2p-autonat@0.16.0`
- `libp2p-connection-limits@0.7.0`
- `libp2p-core@0.43.2`
- `libp2p-core@0.44.0`
- `libp2p-dcutr@0.15.0`
- `libp2p-dns@0.45.0`
- `libp2p-gossipsub@0.50.0`
- `libp2p-identify@0.48.0`
- `libp2p-identity@0.2.14`
- `libp2p-identity@0.3.0`
- `libp2p-kad@0.49.0`
- `libp2p-mdns@0.49.0`
- `libp2p-metrics@0.18.0`
- `libp2p-mplex@0.43.1`
- `libp2p-noise@0.47.0`
- `libp2p-quic@0.14.0`
- `libp2p-relay@0.22.0`
- `libp2p-request-response@0.30.0`
- `libp2p-swarm@0.48.0`
- `libp2p-swarm-derive@0.36.0`
- `libp2p-tcp@0.45.0`
- `libp2p-tls@0.7.0`
- `libp2p-upnp@0.7.0`
- `libp2p-yamux@0.48.0`
- `libsqlite3-sys@0.35.0`
- `linux-raw-sys@0.12.1`
- `litemap@0.8.3`
- `lock_api@0.4.14`
- `log@0.4.34`
- `lru-slab@0.1.2`
- `match-lookup@0.1.3`
- `matchers@0.2.0`
- `maybe-uninit@2.0.0`
- `md-5@0.10.6`
- `memchr@2.8.3`
- `minimal-lexical@0.2.1`
- `miniz_oxide@0.8.9`
- `miniz_oxide@0.9.1`
- `mio@1.2.2`
- `ml-dsa@0.1.1`
- `ml-kem@0.3.2`
- `module-lattice@0.2.3`
- `moka@0.12.16`
- `multiaddr@0.18.2`
- `multiaddr@0.19.0`
- `multibase@0.9.3`
- `multihash@0.19.5`
- `multistream-select@0.13.0`
- `multistream-select@0.14.0`
- `ndk-context@0.1.1`
- `netlink-packet-core@0.8.2`
- `netlink-packet-route@0.28.0`
- `netlink-proto@0.12.2`
- `netlink-sys@0.8.8`
- `nix@0.30.1`
- `nohash-hasher@0.2.0`
- `nom@7.1.3`
- `nu-ansi-term@0.50.3`
- `num-bigint@0.4.8`
- `num-conv@0.2.2`
- `num-integer@0.1.47`
- `num-traits@0.2.19`
- `num_cpus@1.17.0`
- `object@0.37.3`
- `oid-registry@0.8.1`
- `once_cell@1.21.4`
- `opaque-debug@0.3.1`
- `openmls@0.9.1`
- `openmls_basic_credential@0.6.0`
- `openmls_libcrux_crypto@0.4.0`
- `openmls_memory_storage@0.6.0`
- `openmls_rust_crypto@0.6.0`
- `openmls_serialization_helpers@0.1.0`
- `openmls_sqlite_storage@0.3.0`
- `openmls_test@0.3.0`
- `openmls_traits@0.6.0`
- `openssl-probe@0.2.1`
- `openssl-src@300.6.1+3.6.3`
- `openssl-sys@0.9.117`
- `oslog@0.2.0`
- `p256@0.14.0`
- `p2p_network@0.1.0`
- `p384@0.14.0`
- `parking@2.2.1`
- `parking_lot@0.12.5`
- `parking_lot_core@0.9.12`
- `password-hash@0.5.0`
- `paste@1.0.15`
- `pastey@0.2.3`
- `pem@3.0.6`
- `pem-rfc7468@1.0.0`
- `percent-encoding@2.3.2`
- `pin-project@1.1.13`
- `pin-project-internal@1.1.13`
- `pin-project-lite@0.2.17`
- `pkcs8@0.10.2`
- `pkcs8@0.11.0`
- `pkg-config@0.3.34`
- `polling@3.11.0`
- `poly1305@0.8.0`
- `poly1305@0.9.1`
- `polyval@0.6.2`
- `polyval@0.7.3`
- `portable-atomic@1.15.0`
- `potential_utf@0.1.6`
- `powerfmt@0.2.0`
- `ppv-lite86@0.2.21`
- `prefix-trie@0.8.4`
- `prettyplease@0.2.37`
- `primefield@0.14.0`
- `primeorder@0.14.0`
- `proc-macro-error-attr2@2.0.0`
- `proc-macro-error2@2.0.1`
- `proc-macro2@1.0.107`
- `prometheus-client@0.25.0`
- `prometheus-client-derive-encode@0.5.0`
- `prost@0.14.4`
- `prost-codec@0.4.0`
- `prost-derive@0.14.4`
- `quick-protobuf@0.8.1`
- `quinn@0.11.11`
- `quinn-proto@0.11.18`
- `quinn-udp@0.5.15`
- `quote@1.0.47`
- `r-efi@5.3.0`
- `r-efi@6.0.0`
- `rand@0.8.8`
- `rand@0.10.2`
- `rand_chacha@0.3.1`
- `rand_chacha@0.10.0`
- `rand_core@0.4.2`
- `rand_core@0.6.4`
- `rand_core@0.10.1`
- `rand_pcg@0.10.2`
- `rayon@1.12.0`
- `rayon-core@1.13.0`
- `rcgen@0.13.2`
- `redox_syscall@0.5.18`
- `refinery@0.9.2`
- `refinery-core@0.9.2`
- `refinery-macros@0.9.2`
- `regex@1.13.1`
- `regex-automata@0.4.18`
- `regex-syntax@0.8.11`
- `reqwest@0.12.28`
- `resolv-conf@0.7.6`
- `rfc6979@0.6.0`
- `ring@0.17.14`
- `rtnetlink@0.20.0`
- `rusqlite@0.37.0`
- `rustc-demangle@0.1.28`
- `rustc-hash@2.1.3`
- `rustc_version@0.4.1`
- `rusticata-macros@4.1.0`
- `rustix@1.1.4`
- `rustls@0.23.46`
- `rustls-native-certs@0.8.4`
- `rustls-pki-types@1.15.1`
- `rustls-webpki@0.103.16`
- `rustversion@1.0.23`
- `rw-stream-sink@0.4.0`
- `rw-stream-sink@0.5.0`
- `ryu@1.0.23`
- `same-file@1.0.6`
- `schannel@0.1.29`
- `scopeguard@1.2.0`
- `sec1@0.8.1`
- `security-framework@3.7.0`
- `security-framework-sys@2.17.0`
- `semver@1.0.28`
- `send_wrapper@0.4.0`
- `serde@1.0.229`
- `serde_bytes@0.11.19`
- `serde_core@1.0.229`
- `serde_derive@1.0.229`
- `serde_json@1.0.151`
- `serde_spanned@1.1.2`
- `serde_urlencoded@0.7.1`
- `serdect@0.4.3`
- `session_store@0.1.0`
- `sha2@0.10.9`
- `sha2@0.11.0`
- `sha3@0.10.9`
- `sha3@0.11.0`
- `sha3@0.12.0`
- `shake@0.1.0`
- `sharded-slab@0.1.7`
- `shlex@1.3.0`
- `shlex@2.0.1`
- `signal-hook-registry@1.4.8`
- `signature@2.2.0`
- `signature@3.0.0`
- `simd-adler32@0.3.10`
- `simd_cesu8@1.2.0`
- `simdutf8@0.1.5`
- `simple_asn1@0.6.4`
- `siphasher@1.0.3`
- `slab@0.4.12`
- `smallvec@0.6.14`
- `smallvec@1.15.2`
- `snow@0.10.0`
- `socket2@0.6.5`
- `spki@0.7.3`
- `spki@0.8.1`
- `sponge-cursor@0.1.0`
- `stable_deref_trait@1.2.1`
- `static_assertions@1.1.0`
- `subtle@2.6.1`
- `syn@2.0.119`
- `syn@3.0.4`
- `sync_wrapper@1.0.2`
- `synstructure@0.13.2`
- `system-configuration@0.7.0`
- `system-configuration-sys@0.6.0`
- `tagptr@0.2.0`
- `tempfile@3.27.0`
- `thiserror@1.0.69`
- `thiserror@2.0.20`
- `thiserror-impl@1.0.69`
- `thiserror-impl@2.0.20`
- `thread_local@1.1.10`
- `threadpool@1.8.1`
- `time@0.3.55`
- `time-core@0.1.9`
- `time-macros@0.2.32`
- `tinystr@0.8.4`
- `tinyvec@1.12.0`
- `tinyvec_macros@0.1.1`
- `tls_codec@0.5.0`
- `tls_codec_derive@0.5.0`
- `tokio@1.54.1`
- `tokio-macros@2.7.2`
- `tokio-rustls@0.26.4`
- `tokio-util@0.7.19`
- `toml@1.1.8+spec-1.1.0`
- `toml_datetime@1.1.2+spec-1.1.0`
- `toml_parser@1.1.5+spec-1.1.0`
- `toml_writer@1.1.3+spec-1.1.0`
- `tower@0.5.3`
- `tower-http@0.6.11`
- `tower-layer@0.3.3`
- `tower-service@0.3.3`
- `tracing@0.1.44`
- `tracing-attributes@0.1.31`
- `tracing-core@0.1.36`
- `tracing-log@0.2.0`
- `tracing-subscriber@0.3.23`
- `try-lock@0.2.5`
- `typenum@1.20.1`
- `uint@0.10.1`
- `unicode-ident@1.0.24`
- `unicode-normalization@0.1.9`
- `universal-hash@0.5.1`
- `universal-hash@0.6.1`
- `unsigned-varint@0.7.2`
- `unsigned-varint@0.8.0`
- `untrusted@0.7.1`
- `untrusted@0.9.0`
- `unty@0.0.4`
- `url@2.5.8`
- `utf8_iter@1.0.4`
- `uuid@1.26.0`
- `valuable@0.1.1`
- `vcpkg@0.2.15`
- `version_check@0.9.5`
- `virtue@0.0.18`
- `walkdir@2.5.0`
- `want@0.3.1`
- `wasi@0.11.1+wasi-snapshot-preview1`
- `wasip2@1.0.4+wasi-0.2.12`
- `wasm-bindgen@0.2.108`
- `wasm-bindgen-futures@0.4.58`
- `wasm-bindgen-macro@0.2.108`
- `wasm-bindgen-macro-support@0.2.108`
- `wasm-bindgen-shared@0.2.108`
- `web-sys@0.3.85`
- `web-time@1.1.0`
- `webpki-roots@1.0.10`
- `widestring@1.2.1`
- `winapi-util@0.1.11`
- `windows@0.62.2`
- `windows-collections@0.3.2`
- `windows-core@0.62.2`
- `windows-future@0.3.2`
- `windows-implement@0.60.2`
- `windows-interface@0.59.3`
- `windows-link@0.2.1`
- `windows-numerics@0.3.1`
- `windows-registry@0.6.1`
- `windows-result@0.4.1`
- `windows-strings@0.5.1`
- `windows-sys@0.45.0`
- `windows-sys@0.52.0`
- `windows-sys@0.61.2`
- `windows-targets@0.42.2`
- `windows-targets@0.52.6`
- `windows-threading@0.2.1`
- `windows_aarch64_gnullvm@0.42.2`
- `windows_aarch64_gnullvm@0.52.6`
- `windows_aarch64_msvc@0.42.2`
- `windows_aarch64_msvc@0.52.6`
- `windows_i686_gnu@0.42.2`
- `windows_i686_gnu@0.52.6`
- `windows_i686_gnullvm@0.52.6`
- `windows_i686_msvc@0.42.2`
- `windows_i686_msvc@0.52.6`
- `windows_x86_64_gnu@0.42.2`
- `windows_x86_64_gnu@0.52.6`
- `windows_x86_64_gnullvm@0.42.2`
- `windows_x86_64_gnullvm@0.52.6`
- `windows_x86_64_msvc@0.42.2`
- `windows_x86_64_msvc@0.52.6`
- `winnow@1.0.4`
- `wit-bindgen@0.57.1`
- `wnaf@0.14.1`
- `writeable@0.6.4`
- `x-wing@0.1.1`
- `x25519-dalek@2.0.1`
- `x25519-dalek@3.0.0`
- `x509-parser@0.18.1`
- `xml-rs@0.8.29`
- `xmltree@0.10.3`
- `yamux@0.14.0`
- `yasna@0.5.2`
- `yasna@0.6.0`
- `yoke@0.8.3`
- `yoke-derive@0.8.2`
- `zerocopy@0.8.56`
- `zerocopy-derive@0.8.56`
- `zerofrom@0.1.8`
- `zerofrom-derive@0.1.7`
- `zeroize@1.9.0`
- `zeroize_derive@1.5.0`
- `zerotrie@0.2.5`
- `zerovec@0.11.8`
- `zerovec-derive@0.11.6`
- `zlib-rs@0.6.7`
- `zmij@1.0.23`

### Dart / Flutter — `234` locked package entries

- `_fe_analyzer_shared@109.0.0`
- `_flutterfire_internals@1.3.59`
- `analyzer@14.5.0`
- `app_links@6.4.1`
- `app_links_linux@1.0.3`
- `app_links_platform_interface@2.0.2`
- `app_links_web@1.0.4`
- `args@2.7.0`
- `asn1lib@1.6.5`
- `async@2.13.1`
- `audioplayers@6.7.1`
- `audioplayers_android@5.2.1`
- `audioplayers_darwin@6.4.0`
- `audioplayers_linux@4.2.1`
- `audioplayers_platform_interface@7.1.1`
- `audioplayers_web@5.2.1`
- `audioplayers_windows@4.3.1`
- `boolean_selector@2.1.2`
- `build@4.0.11`
- `build_cli_annotations@2.1.1`
- `build_config@1.3.3`
- `build_daemon@4.1.2`
- `build_runner@2.16.2`
- `built_collection@5.1.1`
- `built_value@8.13.0`
- `cached_network_image@3.4.1`
- `cached_network_image_platform_interface@4.1.1`
- `cached_network_image_web@1.3.1`
- `characters@1.4.1`
- `checked_yaml@2.0.4`
- `clock@1.1.2`
- `code_builder@4.11.1`
- `collection@1.19.1`
- `convert@3.1.2`
- `cross_file@0.3.5+2`
- `crypto@3.0.7`
- `csslib@1.0.2`
- `dart_earcut@1.2.0`
- `dart_style@3.1.13`
- `dart_webrtc@1.8.2`
- `dbus@0.7.15`
- `emoji_picker_flutter@4.4.0`
- `encrypt@5.0.3`
- `fake_async@1.3.3`
- `fast_contacts@5.0.1`
- `ffi@2.2.0`
- `file@7.0.1`
- `file_picker@10.3.10`
- `file_selector_linux@0.9.4`
- `file_selector_macos@0.9.5`
- `file_selector_platform_interface@2.7.0`
- `file_selector_windows@0.9.3+5`
- `firebase_core@3.15.2`
- `firebase_core_platform_interface@6.0.3`
- `firebase_core_web@2.24.1`
- `firebase_messaging@15.2.10`
- `firebase_messaging_platform_interface@4.6.10`
- `firebase_messaging_web@3.10.10`
- `fixnum@1.1.1`
- `flutter@0.0.0`
- `flutter_cache_manager@3.4.5`
- `flutter_driver@0.0.0`
- `flutter_lints@5.0.0`
- `flutter_local_notifications@18.0.1`
- `flutter_local_notifications_linux@5.0.0`
- `flutter_local_notifications_platform_interface@8.0.0`
- `flutter_localizations@0.0.0`
- `flutter_map@7.0.2`
- `flutter_plugin_android_lifecycle@2.0.34`
- `flutter_riverpod@2.6.1`
- `flutter_rust_bridge@2.13.0`
- `flutter_secure_storage@10.3.4`
- `flutter_secure_storage_darwin@0.3.2`
- `flutter_secure_storage_linux@3.0.3`
- `flutter_secure_storage_platform_interface@2.1.1`
- `flutter_secure_storage_web@2.1.1`
- `flutter_secure_storage_windows@4.1.0`
- `flutter_test@0.0.0`
- `flutter_web_plugins@0.0.0`
- `flutter_webrtc@1.6.2+hotfix.3`
- `fuchsia_remote_debug_protocol@0.0.0`
- `geoclue@0.1.1`
- `geolocator@14.0.2`
- `geolocator_android@5.2.1`
- `geolocator_apple@2.4.3`
- `geolocator_linux@0.2.4`
- `geolocator_platform_interface@4.4.1`
- `geolocator_web@4.1.4`
- `geolocator_windows@0.2.5`
- `glob@2.2.0`
- `google_fonts@6.3.3`
- `graphs@2.3.2`
- `gsettings@0.2.8`
- `gtk@2.2.0`
- `hex@0.2.0`
- `html@0.15.7`
- `http@1.6.0`
- `http_multi_server@3.2.2`
- `http_parser@4.1.2`
- `image_picker@1.2.2`
- `image_picker_android@0.8.13+17`
- `image_picker_for_web@3.1.1`
- `image_picker_ios@0.8.13+3`
- `image_picker_linux@0.2.2`
- `image_picker_macos@0.2.2+1`
- `image_picker_platform_interface@2.11.1`
- `image_picker_windows@0.2.2`
- `integration_test@0.0.0`
- `intl@0.20.3`
- `io@1.1.0`
- `jni@1.0.3`
- `jni_flutter@1.0.3`
- `jni_util@1.0.0`
- `js@0.7.2`
- `json_annotation@4.12.0`
- `latlong2@0.9.1`
- `leak_tracker@11.0.2`
- `leak_tracker_flutter_testing@3.0.10`
- `leak_tracker_testing@3.0.2`
- `lints@5.1.1`
- `lists@1.0.1`
- `local_auth@2.3.0`
- `local_auth_android@1.0.56`
- `local_auth_darwin@1.6.1`
- `local_auth_platform_interface@1.1.0`
- `local_auth_windows@1.0.11`
- `logger@2.8.0`
- `logging@1.3.0`
- `matcher@0.12.20`
- `material_color_utilities@0.13.0`
- `meta@1.19.0`
- `mgrs_dart@2.0.0`
- `mime@2.1.0`
- `mobile_scanner@7.4.2`
- `mockito@5.8.1`
- `octo_image@2.1.1`
- `package_config@2.2.0`
- `package_info_plus@9.0.1`
- `package_info_plus_platform_interface@3.2.1`
- `path@1.9.1`
- `path_provider@2.1.5`
- `path_provider_android@2.3.1`
- `path_provider_foundation@2.5.1`
- `path_provider_linux@2.2.1`
- `path_provider_platform_interface@2.1.2`
- `path_provider_windows@2.3.0`
- `permission_handler@11.4.0`
- `permission_handler_android@12.1.0`
- `permission_handler_apple@9.6.2`
- `permission_handler_html@0.1.4+1`
- `permission_handler_platform_interface@4.4.1`
- `permission_handler_windows@0.2.2`
- `petitparser@7.0.2`
- `platform@3.1.6`
- `plugin_platform_interface@2.1.8`
- `pointycastle@3.9.1`
- `polylabel@1.0.1`
- `pool@1.5.3`
- `process@5.0.6`
- `proj4dart@2.1.0`
- `pub_semver@2.2.1`
- `pubspec_parse@1.6.0`
- `qr@3.0.2`
- `qr_flutter@4.1.0`
- `record@6.2.1`
- `record_android@1.5.2`
- `record_ios@1.2.1`
- `record_linux@1.3.1`
- `record_macos@1.2.2`
- `record_platform_interface@1.6.0`
- `record_web@1.3.0`
- `record_windows@1.0.7`
- `riverpod@2.6.1`
- `rxdart@0.28.0`
- `screen_retriever@0.2.2`
- `screen_retriever_linux@0.2.2`
- `screen_retriever_macos@0.2.2`
- `screen_retriever_platform_interface@0.2.2`
- `screen_retriever_windows@0.2.2`
- `share_plus@12.0.2`
- `share_plus_platform_interface@6.1.0`
- `shared_preferences@2.5.5`
- `shared_preferences_android@2.4.23`
- `shared_preferences_foundation@2.5.6`
- `shared_preferences_linux@2.4.1`
- `shared_preferences_platform_interface@2.4.2`
- `shared_preferences_web@2.4.3`
- `shared_preferences_windows@2.4.1`
- `shelf@1.4.2`
- `shelf_web_socket@3.0.0`
- `sky_engine@0.0.0`
- `source_gen@4.3.0`
- `source_span@1.10.2`
- `sqflite@2.4.2`
- `sqflite_android@2.4.2+2`
- `sqflite_common@2.5.6`
- `sqflite_darwin@2.4.2`
- `sqflite_platform_interface@2.4.0`
- `stack_trace@1.12.1`
- `state_notifier@1.0.0`
- `stream_channel@2.1.4`
- `stream_transform@2.1.2`
- `string_scanner@1.4.1`
- `sync_http@0.3.1`
- `synchronized@3.4.0`
- `term_glyph@1.2.2`
- `test_api@0.7.12`
- `timezone@0.10.1`
- `typed_data@1.4.0`
- `unicode@0.3.1`
- `url_launcher_linux@3.2.2`
- `url_launcher_platform_interface@2.3.2`
- `url_launcher_web@2.4.1`
- `url_launcher_windows@3.1.5`
- `uuid@4.6.0`
- `vector_math@2.4.3`
- `video_player@2.10.1`
- `video_player_android@2.9.5`
- `video_player_avfoundation@2.8.9`
- `video_player_platform_interface@6.7.0`
- `video_player_web@2.4.0`
- `vm_service@15.3.0`
- `watcher@1.2.1`
- `web@1.1.1`
- `web_socket@1.0.1`
- `web_socket_channel@3.0.3`
- `webdriver@3.2.0`
- `webrtc_interface@1.5.1`
- `win32@5.15.0`
- `window_manager@0.4.3`
- `wkt_parser@2.0.0`
- `xdg_directories@1.1.0`
- `xml@6.6.1`
- `yaml@3.1.4`

### Limitations of this inventory

- Entries are package-name/version pairs; they do not identify every file,
  vendored subcomponent, build-time download, platform SDK, or binary blob.
- Cargo packages sourced from Git, local paths, registries, and vendored
  directories can carry different license/notice obligations.
- Flutter plugins may pull native Android, iOS, CocoaPods, Gradle, and
  platform SDK components not fully represented by the Dart lockfile.
- Assets such as fonts, maps, icons, emojis, illustrations, and media require
  a separate file-level provenance and license review.
- The list reflects `main` only, not other branches, tags, historical commits,
  draft PR heads, or built release artifacts.
- A definitive audit requires fetching each exact source package, reading
  its license metadata and all included license/NOTICE files, checking
  bundled code/assets, then generating and reviewing an SPDX or CycloneDX
  SBOM for each actual release target.

No package in these appendices should be presumed MIT, BSD, Apache, or
otherwise permissively licensed solely because of its ecosystem or name.

## 7. Required release gate

This register is **not yet a complete Software Bill of Materials (SBOM)** and
does not certify that the repository or an application release is cleared
for public redistribution.

Before public release or binary distribution, complete and retain all of
the following:

- A machine-generated SPDX or CycloneDX SBOM for each target build.
- A license scan of all direct and transitive Rust, Dart, Flutter, Gradle,
  CocoaPods, Android, iOS, and native dependencies.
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


## 8. Follow-up evidence from non-main branches (24 December 2026)

A separate dependency-refresh branch contains copied third-party source under:

- `rust/crates/libsqlite3-sys/`
- `rust/crates/openmls_sqlite_storage/`

The following notices were added directly to `chore/dependency-refresh-sqlcipher-2026-12-08`:

- `rust/crates/libsqlite3-sys/LICENSE` — MIT text from the rusqlite upstream repository. The copied manifest declares `libsqlite3-sys 0.39.1` and `license = "MIT"`.
- `rust/crates/openmls_sqlite_storage/LICENSE` — MIT text from OpenMLS at revision `5cd48cd6de554068a024dac3f90316deae1cb0a1`. The copied manifest declares version `0.4.0-rc.1` and `license = "MIT"`.
- `third_party_licenses/SQLCIPHER_COMMUNITY_EDITION_LICENSE.txt` — SQLCipher Community Edition license text checked against Zetetic's official text.
- `third_party_licenses/VENDORED_SOURCE_PROVENANCE.md` — source and scope notes.

These are preservation steps, not a byte-for-byte provenance verification of every copied file. The local OpenMLS storage copy is not the path selected by the root manifest's Git patch in that branch; it still requires source-history review because it remains in the repository.

### SQLCipher branch lockfile inconsistency — release blocker

In `chore/dependency-refresh-sqlcipher-2026-12-08`, the root `rust/Cargo.toml` requests `rusqlite = "=0.41.1"` and patches `libsqlite3-sys` to `crates/libsqlite3-sys`, whose manifest declares version `0.39.1`. The `rust/Cargo.lock` fetched from that same branch still contains `rusqlite 0.37.0` and `libsqlite3-sys 0.35.0`, and no `sqlcipher-src` package entry was found. This is not a validated locked dependency graph.

Do not manually edit the lockfile or assume SQLCipher is compiled. Regenerate/resolve the lockfile with the intended toolchain and manifest, inspect the resolved feature graph, run the actual native build with `--locked`, inspect the produced artifacts, and rerun database compatibility tests. Until then, SQLCipher inclusion and its exact transitive components remain **unverified**.

The main branch also declares `bundled-sqlcipher-vendored-openssl` in `rust/Cargo.toml`, while the main lockfile inspected in this review had no `sqlcipher-src` package entry. The actual feature resolution and binaries must be checked there as well.

### What the automated script does not clear

The updated `scripts/audit_dependency_licenses.py --strict` now fails when a package has an unresolved/SDK-only license, when local license/notice text was not collected, or when Cargo metadata falls back from `--all-features`. A successful package-level run still does not review Gradle/Maven, CocoaPods, Android/iOS SDKs, OS libraries, fonts, images, maps, icons, bundled data, copied source provenance, or license compatibility. A human release review remains mandatory.


### Preserved upstream license texts

The following upstream MIT license texts are now included under `third_party_licenses/` for the relevant Rust components:

- `RUSQLITE_LIBSQLITE3_SYS_MIT.txt` — rusqlite / libsqlite3-sys upstream MIT notice.
- `OPENMLS_MIT.txt` — OpenMLS upstream MIT notice.
- `SQLCIPHER_COMMUNITY_EDITION_LICENSE.txt` — SQLCipher Community Edition notice, conditional on verifying inclusion in the release.
- `VENDORED_SOURCE_PROVENANCE.md` — identifies the upstream sources and the limits of the provenance evidence.

These preserved texts address identified MIT/SQLCipher notice gaps only. They do not complete the audit of AWS-LC, OpenSSL, ring, Flutter plugins, native Gradle/CocoaPods dependencies, SDKs, or bundled assets.


## 7. User-facing access to third-party notices

The application-integration candidate adds a Settings entry named
**Third-party licenses** in `lib/screens/settings/third_party_notices_screen.dart`.
The screen is intended to display this register and selected preserved
upstream license texts. It is a presentation surface only: it does not prove
that every dependency, native library, SDK, font, image, icon, or bundled
asset has been identified or cleared. The screen and its assets must be
included and tested in each actual release build, and all required notices
must be checked against that build's resolved dependency set.

The SQLCipher notice is retained as a conditional attribution record. The
actual SQLCipher feature graph and release binaries remain unverified; the
presence of a license text in this repository or screen does not prove that
SQLCipher is included in the Application.


## 8. Project-level licensing status

GHOST's original source code and project materials are proprietary. The root
`LICENSE` provides a limited personal, non-commercial end-user permission
for an official executable release only; it does not grant a source-code
license or authorize copying, modification, redistribution, or commercial
use. This is not an open-source license. The earlier Apache-2.0 proposal is superseded and is not active. Its historical planning note has been removed from `main`; no open-source license is active.
Third-party permissions remain component-specific and are not changed by
the GHOST end-user license.


## 9. Standalone Flutter design-system packages in the application candidate

The application-integration branch adds `material_ui` as a direct dependency
and resolves the following packages in the regenerated `pubspec.lock` using
Flutter 3.50.4:

- `material_ui 1.14.0` — BSD-3-Clause; see
  `third_party_licenses/MATERIAL_UI_BSD_3_CLAUSE.txt`.
- `cupertino_ui 1.1.8` — BSD-3-Clause; the preserved upstream notice also
  includes a separate MIT notice for `liquid_glass_renderer`; see
  `third_party_licenses/CUPERTINO_UI_BSD_3_CLAUSE_AND_LIQUID_GLASS_MIT.txt`.

These packages are additions in the application-integration branch and are
not part of the 23 December 2026 `main` lockfile inventory listed above.
The exact package archives, transitive files, and the final release artifacts
must still be checked before distribution. The notices are included in the
candidate application's Settings → Third-party licenses screen; that screen
does not replace the full release audit.


## 8. Automated inventory status and known limitations

The 26 December 2026 audit artifact initially reported 245 unresolved package
license entries. Investigation found that 230 hosted Pub packages had been
marked `NOASSERTION` because the script queried a Pub API field that was not
populated for these releases, even though their exact resolved package
archives contained license files. The audit script has now been changed to
classify the local LICENSE/COPYING text conservatively, ignore NOTICE files
when choosing a package's primary license, preserve all discovered notices,
and leave unknown formats unresolved. A regression test covers common MIT,
Apache-2.0, BSD-2-Clause, BSD-3-Clause, MPL-2.0, ISC, Unlicense, and dual
MIT/Apache cases. A local replay against the prior artifact classified all
229 hosted Pub packages; this is not a substitute for a fresh CI artifact.

The earlier artifact also contained 104 Cargo rows without collected license
or notice files and 8 Flutter SDK package rows requiring manual review. Six
first-party Rust workspace crates now explicitly point Cargo metadata to the
root proprietary LICENSE. The corrected full inventory must be regenerated to
verify the new counts. The prior result indicates that many third-party Cargo
packages still require exact license/notice texts; a declared SPDX expression
alone is not sufficient evidence that required notices are packaged.

The audit does not currently establish completeness for Gradle/Maven,
CocoaPods, native SDKs, operating-system frameworks, platform-specific binary
components, or bundled fonts, icons, stickers, maps, media, and other assets.
The in-app Settings screen exposes Flutter/Dart notices collected by
Flutter's LicenseRegistry plus selected manually bundled documents. It does
not yet provide a complete Rust Cargo, native, platform, SDK, or asset notice
catalogue. Do not treat a successful package-level audit as legal clearance
or publish a binary until every shipped component and applicable notice has
been checked.
