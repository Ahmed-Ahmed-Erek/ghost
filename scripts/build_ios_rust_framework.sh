#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUST_DIR="$ROOT/rust"
FRAMEWORK_ROOT="$ROOT/ios/FlutterRustBridge/Frameworks"
FRAMEWORK_NAME="ghost_sovereign_core"
DEVICE_TARGET="aarch64-apple-ios"
SIMULATOR_ARM_TARGET="aarch64-apple-ios-sim"
SIMULATOR_INTEL_TARGET="x86_64-apple-ios"

rustup target add "$DEVICE_TARGET" "$SIMULATOR_ARM_TARGET" "$SIMULATOR_INTEL_TARGET"
cargo build --locked --release --manifest-path "$RUST_DIR/Cargo.toml" --target "$DEVICE_TARGET"
cargo build --locked --release --manifest-path "$RUST_DIR/Cargo.toml" --target "$SIMULATOR_ARM_TARGET"
cargo build --locked --release --manifest-path "$RUST_DIR/Cargo.toml" --target "$SIMULATOR_INTEL_TARGET"

make_framework() {
  local target="$1"
  local platform="$2"
  local sdk="$3"
  local output="$FRAMEWORK_ROOT/$platform/$FRAMEWORK_NAME.framework"
  local library="$RUST_DIR/target/$target/release/lib$FRAMEWORK_NAME.dylib"
  local archive="$RUST_DIR/target/$target/release/lib$FRAMEWORK_NAME.a"

  if [[ ! -f "$library" ]]; then
    echo "Expected Rust library was not built: $library" >&2
    exit 1
  fi
  if [[ ! -s "$archive" ]]; then
    echo "Expected Rust static archive was not built: $archive" >&2
    exit 1
  fi

  mkdir -p "$output"
  cp "$library" "$output/$FRAMEWORK_NAME"
  cat > "$output/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>$FRAMEWORK_NAME</string>
  <key>CFBundleIdentifier</key><string>com.ghost.ghost-sovereign-core</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$FRAMEWORK_NAME</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleShortVersionString</key><string>7.7.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>MinimumOSVersion</key><string>13.0</string>
  <key>CFBundleSupportedPlatforms</key><array><string>$platform</string></array>
  <key>DTPlatformName</key><string>$sdk</string>
</dict>
</plist>
PLIST
}

rm -rf "$FRAMEWORK_ROOT"
make_framework "$DEVICE_TARGET" "iPhoneOS" "iphoneos"
make_framework "$SIMULATOR_ARM_TARGET" "iPhoneSimulator" "iphonesimulator"
lipo -create \
  "$RUST_DIR/target/$SIMULATOR_ARM_TARGET/release/lib$FRAMEWORK_NAME.dylib" \
  "$RUST_DIR/target/$SIMULATOR_INTEL_TARGET/release/lib$FRAMEWORK_NAME.dylib" \
  -output "$FRAMEWORK_ROOT/iPhoneSimulator/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME"
install_name_tool -id "@rpath/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME" \
  "$FRAMEWORK_ROOT/iPhoneOS/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME"
install_name_tool -id "@rpath/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME" \
  "$FRAMEWORK_ROOT/iPhoneSimulator/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME"

for platform in iPhoneOS iPhoneSimulator; do
  plist="$FRAMEWORK_ROOT/$platform/$FRAMEWORK_NAME.framework/Info.plist"
  if [[ ! -s "$plist" ]]; then
    echo "Expected Info.plist missing for $platform: $plist" >&2
    exit 1
  fi
  binary="$FRAMEWORK_ROOT/$platform/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME"
  if [[ ! -s "$binary" ]]; then
    echo "Expected framework binary missing for $platform: $binary" >&2
    exit 1
  fi
  otool -L "$binary" | grep -q "@rpath/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME" || {
    echo "Expected install_name_tool LC_ID_DYLIB to point to @rpath/${FRAMEWORK_NAME}.framework/${FRAMEWORK_NAME}: $binary" >&2
    otool -L "$binary" >&2
    exit 1
  }
done

xcodebuild -create-xcframework \
  -framework "$FRAMEWORK_ROOT/iPhoneOS/$FRAMEWORK_NAME.framework" \
  -framework "$FRAMEWORK_ROOT/iPhoneSimulator/$FRAMEWORK_NAME.framework" \
  -output "$FRAMEWORK_ROOT/$FRAMEWORK_NAME.xcframework"

for slice in ios-arm64 ios-arm64_x86_64-simulator; do
  binary="$FRAMEWORK_ROOT/$FRAMEWORK_NAME.xcframework/$slice/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME"
  if [[ ! -s "$binary" ]]; then
    echo "Expected XCFramework binary is missing: $binary" >&2
    exit 1
  fi
  otool -L "$binary" | grep -q "@rpath/$FRAMEWORK_NAME.framework/$FRAMEWORK_NAME" || {
    echo "Expected XCFramework binary LC_ID_DYLIB to be retained: $binary" >&2
    otool -L "$binary" >&2
    exit 1
  }
done
