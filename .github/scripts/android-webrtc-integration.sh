#!/usr/bin/env bash
set -euo pipefail

SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"
if [[ -z "$SDK_ROOT" || -z "${FLUTTER_ROOT:-}" ]]; then
  echo "::error::Android SDK or Flutter SDK path is unavailable."
  exit 1
fi

# sdkmanager closes stdin as soon as it has accepted the licenses.
# Ignore only the expected SIGPIPE from yes; preserve sdkmanager's own status.
set +o pipefail
if yes | sdkmanager --install \
  "platforms;android-37.0" \
  "build-tools;37.0.0" \
  "ndk;28.2.13676358"; then
  sdkmanager_status=0
else
  sdkmanager_status=$?
fi
set -o pipefail
if [[ "$sdkmanager_status" -ne 0 ]]; then
  exit "$sdkmanager_status"
fi

# SDK Manager stores API 37.0 as android-37.0, while AGP resolves compileSdk 37
# through the legacy android-37 directory name.
if [[ -d "$SDK_ROOT/platforms/android-37.0" && ! -e "$SDK_ROOT/platforms/android-37" ]]; then
  ln -s android-37.0 "$SDK_ROOT/platforms/android-37"
fi
if [[ ! -d "$SDK_ROOT/platforms/android-37" ]]; then
  echo "::error::Android API 37.0 SDK Platform was not installed or linked."
  exit 1
fi

export ANDROID_NDK_HOME="$SDK_ROOT/ndk/28.2.13676358"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
NDK_HOST_TAG="$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)"
NDK_TOOLCHAIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$NDK_HOST_TAG/bin"
ANDROID_RUST_TARGET="aarch64-linux-android"
ANDROID_ABI="arm64-v8a"

if [[ ! -x "$NDK_TOOLCHAIN/${ANDROID_RUST_TARGET}24-clang" ]]; then
  echo "::error::Android NDK 28.2.13676358 toolchain is missing for $NDK_HOST_TAG."
  exit 1
fi

export PATH="$NDK_TOOLCHAIN:$PATH"
{
  echo "sdk.dir=$SDK_ROOT"
  echo "flutter.sdk=$FLUTTER_ROOT"
} > android/local.properties

cargo install cargo-ndk --version 3.3.0 --locked
(
  cd rust
  rustup target add "$ANDROID_RUST_TARGET"
  cargo ndk -t "$ANDROID_ABI" -o ../android/app/src/main/jniLibs build --release
)
flutter build apk --debug --target-platform android-arm64
adb install -r -g build/app/outputs/flutter-apk/app-debug.apk
adb shell pm grant com.ghost.ghost_sovereign android.permission.CAMERA
adb shell pm grant com.ghost.ghost_sovereign android.permission.RECORD_AUDIO
flutter test integration_test/webrtc_call_test.dart
