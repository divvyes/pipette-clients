#!/bin/bash
# Build Cactus and pipette-cactus for arm64 Android, push both and a model
# bundle to the device adb sees, and run end-to-end latency cells there.
#
#   ANDROID_NDK_HOME=...   NDK (r27d used here)
#   CACTUS_ENGINE_DIR=...  checkout of cactus-compute/engine
#   MODEL_DIR=...          Cactus bundle dir (config.txt + components/)
#   crates/pipette-cactus/run-android.sh [pipette-cactus args...]
#
# Default args: the standard ladder at 256 decode tokens. Pass --skip-thermal
# on an emulator: it has no CPU thermal zones, so the gate cannot pass.
set -euo pipefail

: "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
: "${CACTUS_ENGINE_DIR:?set CACTUS_ENGINE_DIR}"
: "${MODEL_DIR:?set MODEL_DIR}"
API="${ANDROID_API:-31}"
DEVICE_DIR=/data/local/tmp/cactus
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
NDK_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/darwin-x86_64/bin"
[ -d "$NDK_BIN" ] || NDK_BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"

if [ ! -f "$CACTUS_ENGINE_DIR/android/libcactus_engine.a" ]; then
  ANDROID_PLATFORM="android-$API" bash "$CACTUS_ENGINE_DIR/android/build.sh"
fi

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android${API}-clang"
export CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${API}-clang"
export CXX_aarch64_linux_android="$NDK_BIN/aarch64-linux-android${API}-clang++"
export AR_aarch64_linux_android="$NDK_BIN/llvm-ar"
export CACTUS_ENGINE_DIR
cargo build --manifest-path "$REPO/Cargo.toml" --release \
  --target aarch64-linux-android -p pipette-cactus

MODEL_NAME="$(basename "$MODEL_DIR")"
adb shell mkdir -p "$DEVICE_DIR"
adb push "$REPO/target/aarch64-linux-android/release/pipette-cactus" "$DEVICE_DIR/"
adb shell "[ -d $DEVICE_DIR/$MODEL_NAME ]" || adb push "$MODEL_DIR" "$DEVICE_DIR/"

ARGS=("$@")
[ ${#ARGS[@]} -gt 0 ] || ARGS=(--prefill 100,256,512,1024,2048 --decode 256)
# Cloud handoff and telemetry off: nothing but local inference in the window.
adb shell "cd $DEVICE_DIR && CACTUS_DISABLE_CLOUD_HANDOFF=1 CACTUS_NO_CLOUD_TELE=1 \
  ./pipette-cactus --model $DEVICE_DIR/$MODEL_NAME --output $DEVICE_DIR/result.json ${ARGS[*]}"
adb pull "$DEVICE_DIR/result.json" .
