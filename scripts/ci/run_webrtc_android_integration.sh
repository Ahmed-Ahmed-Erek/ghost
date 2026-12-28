#!/usr/bin/env bash
set -euo pipefail

SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"
if [[ -z "$SDK_ROOT" || -z "${FLUTTER_ROOT:-}" ]]; then
  echo "::error::Android SDK or Flutter SDK path is unavailable."
  exit 1
fi

SDKMANAGER="$SDK_ROOT/cmdline-tools/latest/bin/sdkmanager"
if [[ ! -x "$SDKMANAGER" ]]; then
  SDKMANAGER="$(command -v sdkmanager || true)"
fi
if [[ -z "$SDKMANAGER" || ! -x "$SDKMANAGER" ]]; then
  echo "::error::Android sdkmanager was not found."
  exit 1
fi

# Accept SDK licenses without letting yes(1)'s expected SIGPIPE hide the
# sdkmanager exit status after it has consumed the final response.
set +o pipefail
yes | "$SDKMANAGER" --licenses
set -o pipefail

"${SDKMANAGER}" --channel=3 --install \
  "platforms;android-37.0" \
  "build-tools;37.0.0" \
  "ndk;28.2.13676358"

export ANDROID_NDK_HOME="$SDK_ROOT/ndk/28.2.13676358"
NDK_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
if [[ ! -x "$NDK_BIN/x86_64-linux-android24-clang" ]]; then
  echo "::error::Android NDK 28.2.13676358 toolchain is missing."
  exit 1
fi
export PATH="$NDK_BIN:$PATH"

mkdir -p android
{
  printf 'sdk.dir=%s\n' "$SDK_ROOT"
  printf 'flutter.sdk=%s\n' "$FLUTTER_ROOT"
} > android/local.properties

rustup target add x86_64-linux-android
cargo install cargo-ndk --version 3.3.0 --locked

(
  cd rust
  cargo ndk -t x86_64 -o ../android/app/src/main/jniLibs build --release
)

flutter build apk --debug
APK="build/app/outputs/flutter-apk/app-debug.apk"
if [[ ! -f "$APK" ]]; then
  echo "::error::Flutter did not produce the expected debug APK: $APK"
  exit 1
fi

adb install -r -g "$APK"
adb shell pm grant com.ghost.ghost_sovereign android.permission.CAMERA
adb shell pm grant com.ghost.ghost_sovereign android.permission.RECORD_AUDIO
flutter test integration_test/webrtc_call_test.dart
