#!/usr/bin/env bash
# Builds libmpaint_ffi.so for Android into the Flutter plugin's jniLibs.
# Needs the Android NDK (ANDROID_NDK_HOME) and cargo-ndk.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-release}"
OUT="$ROOT/flutter/mpaint/android/src/main/jniLibs"
ARGS=()
[ "$PROFILE" = "release" ] && ARGS+=(--release)
# GitHub runners set ANDROID_NDK_ROOT; cargo-ndk reads ANDROID_NDK_HOME.
if [ -z "${ANDROID_NDK_HOME:-}" ] && [ -n "${ANDROID_NDK_ROOT:-}" ]; then export ANDROID_NDK_HOME="$ANDROID_NDK_ROOT"; fi
cd "$ROOT"
cargo ndk --platform 26 -t arm64-v8a -t x86_64 -o "$OUT" build -p mpaint-ffi "${ARGS[@]}"
ls -l "$OUT"/*/libmpaint_ffi.so
