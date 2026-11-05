#!/usr/bin/env bash
set -euo pipefail

# Generate flutter_rust_bridge Dart bindings.
# Requires: flutter_rust_bridge_codegen installed and Flutter toolchain available.
# Run from repository root.

RUST_DIR="$(cd "$(dirname "$0")/.." && pwd)/rust"
DART_OUT_DIR="$(cd "$(dirname "$0")/.." && pwd)/lib/src/rust"

echo "Generating FRB bindings from ${RUST_DIR}/src/api.rs to ${DART_OUT_DIR}"

flutter_rust_bridge_codegen generate \
  -r crate::api \
  -d "${DART_OUT_DIR}" \
  --rust-root "${RUST_DIR}" \
  --no-deps-check

echo "Bindings generated. Remember to run 'flutter pub get' and 'flutter pub run build_runner build' in the Flutter app if needed."