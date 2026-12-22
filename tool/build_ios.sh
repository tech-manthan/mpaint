#!/usr/bin/env bash
# Builds mpaint_ffi.xcframework (a dynamic framework for iPhone, iPad and the
# simulator) into the Flutter plugin. Runs on macOS with Xcode.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-release}"
OUT="$ROOT/flutter/mpaint/ios/mpaint/Frameworks"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
NAME=mpaint_ffi
export IPHONEOS_DEPLOYMENT_TARGET=15.0
ARGS=()
DIR=debug
if [ "$PROFILE" = "release" ]; then ARGS+=(--release); DIR=release; fi
cd "$ROOT"
for t in aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios; do
  cargo build -p mpaint-ffi --target "$t" "${ARGS[@]}"
done

WORK="$(mktemp -d)"
make_framework() { # dylib, platform, dest
  local fw="$3/$NAME.framework"
  mkdir -p "$fw"
  cp "$1" "$fw/$NAME"
  install_name_tool -id "@rpath/$NAME.framework/$NAME" "$fw/$NAME"
  cat > "$fw/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>dev.mpaint.mpaint-ffi</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleShortVersionString</key><string>0.0.1</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleSupportedPlatforms</key><array><string>$2</string></array>
  <key>MinimumOSVersion</key><string>15.0</string>
</dict></plist>
PLIST
}
make_framework "$TARGET_DIR/aarch64-apple-ios/$DIR/lib$NAME.dylib" iPhoneOS "$WORK/device"
mkdir -p "$WORK/sim-lib"
lipo -create \
  "$TARGET_DIR/aarch64-apple-ios-sim/$DIR/lib$NAME.dylib" \
  "$TARGET_DIR/x86_64-apple-ios/$DIR/lib$NAME.dylib" \
  -output "$WORK/sim-lib/lib$NAME.dylib"
make_framework "$WORK/sim-lib/lib$NAME.dylib" iPhoneSimulator "$WORK/sim"
rm -rf "$OUT/$NAME.xcframework"
mkdir -p "$OUT"
xcodebuild -create-xcframework \
  -framework "$WORK/device/$NAME.framework" \
  -framework "$WORK/sim/$NAME.framework" \
  -output "$OUT/$NAME.xcframework"
rm -rf "$WORK"
echo "built $OUT/$NAME.xcframework"
