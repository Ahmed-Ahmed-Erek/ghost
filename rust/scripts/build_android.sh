#!/usr/bin/env bash
set -euo pipefail

# Build the Rust cdylib for Android targets using cargo-ndk.
# Requirements: Android NDK installed and cargo-ndk available (cargo install cargo-ndk)
# Run from repository root.

RUST_DIR="$(cd "$(dirname "$0")/.." && pwd)/rust"

echo "Building Android libs (armv7, arm64, x86_64)"
cd "${RUST_DIR}"

# Example using cargo-ndk (recommended)
if command -v cargo-ndk >/dev/null 2>&1; then
  cargo ndk -t armeabi-v7a,arm64-v8a,x86_64 -o ../android/app/src/main/jniLibs build --release
  echo "Android native libs written to android/app/src/main/jniLibs"
else
  echo "cargo-ndk not installed. Install with: cargo install cargo-ndk"
  exit 1
fi