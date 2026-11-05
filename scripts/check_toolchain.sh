#!/usr/bin/env bash
set -u

missing=0

check_cmd() {
  if command -v "$1" >/dev/null 2>&1; then
    echo "OK: $1 -> $(command -v "$1")"
  else
    echo "MISSING: $1"
    missing=1
  fi
}

echo "== Ghost Sovereign Toolchain Check =="
check_cmd flutter
check_cmd dart
check_cmd cargo
check_cmd rustc
check_cmd git
check_cmd java
check_cmd keytool
check_cmd sdkmanager
check_cmd cargo-ndk

if [ "$missing" -ne 0 ]; then
  echo ""
  echo "One or more required tools are missing. Install Flutter, Dart, Rust, and Java before continuing."
  exit 1
fi

echo ""
echo "Environment looks ready for Flutter + Rust development."
exit 0
