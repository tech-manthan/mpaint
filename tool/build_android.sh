#!/usr/bin/env bash
# Builds libmpaint_ffi.so for Android into the Flutter plugin's jniLibs.
# Needs the Android NDK (ANDROID_NDK_HOME) and cargo-ndk.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-release}"
OUT="$ROOT/flutter/mpaint/android/src/main/jniLibs"
ARGS=()
[ "$PROFILE" = "release" ] && ARGS+=(--release)
# Find a working NDK. cargo-ndk reads ANDROID_NDK_HOME. A usable NDK folder
# has source.properties at its top; some downloads leave a folder without it
# (seen with NDK 30 on macOS), so those are skipped.
ndk_ok() { [ -n "${1:-}" ] && [ -f "$1/source.properties" ]; }
if ! ndk_ok "${ANDROID_NDK_HOME:-}"; then
  [ -n "${ANDROID_NDK_HOME:-}" ] && echo "ANDROID_NDK_HOME=$ANDROID_NDK_HOME is not a usable NDK; looking for another" >&2
  unset ANDROID_NDK_HOME
  if ndk_ok "${ANDROID_NDK_ROOT:-}"; then
    export ANDROID_NDK_HOME="$ANDROID_NDK_ROOT"
  else
    for sdk in "${ANDROID_HOME:-}" "${ANDROID_SDK_ROOT:-}" "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
      [ -d "$sdk/ndk" ] || continue
      for d in $(ls -d "$sdk"/ndk/* 2>/dev/null | sort -rV); do
        if ndk_ok "$d"; then export ANDROID_NDK_HOME="$d"; break 2; fi
      done
    done
  fi
fi
if ! ndk_ok "${ANDROID_NDK_HOME:-}"; then
  echo "No Android NDK found. Install one in Android Studio: Settings > Languages & Frameworks > Android SDK > SDK Tools > NDK (Side by side)." >&2
  exit 1
fi
echo "Using NDK $ANDROID_NDK_HOME"
cd "$ROOT"
cargo ndk --platform 26 -t arm64-v8a -t x86_64 -o "$OUT" build -p mpaint-ffi "${ARGS[@]}"
ls -l "$OUT"/*/libmpaint_ffi.so
