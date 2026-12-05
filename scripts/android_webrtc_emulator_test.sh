#!/usr/bin/env bash
set -eu

SDK_ROOT="${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}"
if [ -z "$SDK_ROOT" ] || [ -z "${FLUTTER_ROOT:-}" ]; then
  echo "::error::Android SDK or Flutter SDK path is unavailable."
  exit 1
fi

yes | sdkmanager --install \
  "platforms;android-37.2" \
  "build-tools;37.0.0" \
  "ndk;28.2.13676358" || \
  yes | sdkmanager --install \
    "platforms;android-37" \
    "build-tools;37.0.0" \
    "ndk;28.2.13676358"

if [ -d "$SDK_ROOT/platforms/android-37.2" ] && \
  [ ! -e "$SDK_ROOT/platforms/android-37" ]; then
  ln -s "$SDK_ROOT/platforms/android-37.2" "$SDK_ROOT/platforms/android-37"
fi

export ANDROID_NDK_HOME="$SDK_ROOT/ndk/28.2.13676358"
if [ ! -x "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android24-clang" ]; then
  echo "::error::Android NDK 28.2.13676358 toolchain is missing."
  exit 1
fi
export PATH="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin:$PATH"

{
  echo "sdk.dir=$SDK_ROOT"
  echo "flutter.sdk=$FLUTTER_ROOT"
} > android/local.properties

# Run the existing Android JVM unit suite here, before Rust/WebRTC binaries are built.
# This job is independent of the Rust audit and Flutter analysis jobs, so the
# database-key recovery regression tests still execute when another gate fails.
(
  cd android
  ./gradlew --no-daemon :app:testDebugUnitTest
)

# Match rust/rust-toolchain.toml. Installing the Android target into the
# runner's default stable toolchain is insufficient: cargo ndk runs from
# rust/ and rustup selects the workspace-pinned 1.98.1 toolchain there.
rustup +1.98.1 target add x86_64-linux-android
cargo install cargo-ndk --version 3.3.0 --locked

cd rust
cargo ndk -t x86_64 -o ../android/app/src/main/jniLibs build --release
cd ..

flutter build apk --debug
adb install -r -g build/app/outputs/flutter-apk/app-debug.apk
adb shell pm grant com.ghost.ghost_sovereign android.permission.CAMERA
adb shell pm grant com.ghost.ghost_sovereign android.permission.RECORD_AUDIO
flutter test integration_test/webrtc_call_test.dart
