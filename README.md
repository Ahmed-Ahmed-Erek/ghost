# Ghost

Ghost is an experimental peer-to-peer communications application. The repository contains a Flutter/Dart application, a Rust core, and Android/iOS platform integration.

## Project status

This codebase is under active development and is **not cleared for production use**. Do not rely on it for sensitive communications, safety-critical use, or guaranteed message delivery. No independent cryptographic audit or production operational certification is claimed by this repository.

Security-sensitive features, protocol compatibility, key lifecycle, native builds, and service operations must be validated on the exact release candidate before any production deployment.

## Repository layout

- `lib/` — Flutter/Dart application code.
- `rust/` — Rust workspace and native core.
- `android/` and `ios/` — platform integration.
- `test/` and Rust test directories — automated tests.
- `.github/workflows/` — CI workflows.

## Development prerequisites

Install versions of Flutter/Dart compatible with the SDK constraints in `pubspec.yaml`, a stable Rust toolchain, and the platform SDKs required for the target you are building. Android and iOS builds require their respective platform toolchains.

## Development checks

From the repository root:

```sh
flutter pub get --enforce-lockfile
flutter gen-l10n
```

Build the host Rust library used by Flutter FFI tests:

```sh
cd rust
cargo build --locked --release --lib
cargo test --locked
cd ..
```

Then run:

```sh
flutter analyze
flutter test
```

The CI workflow may include additional formatting, lint, cryptographic-vector, fuzz, emulator, and platform-specific checks. The commands above are not a claim that all checks pass on every operating system or architecture.

## Security reports

See [SECURITY.md](SECURITY.md). Do not publish unpatched vulnerability details in public issues.

## Contributions

Contribution intake is temporarily closed while project ownership and licensing terms are being reviewed. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License status

The inspected `main` revision did not contain a root license file. A separate draft legal-notices change is under review. Do not infer permission to reuse project code from the repository being visible on GitHub. Third-party components remain subject to their own licenses.
