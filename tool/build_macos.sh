#!/usr/bin/env bash
# Builds mpaint_ffi.xcframework (a framework for Macs with Apple chips and with
# Intel chips) into the Flutter plugin. Runs on macOS with Xcode.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-release}"
OUT="$ROOT/flutter/mpaint/macos/mpaint/Frameworks"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
NAME=mpaint_ffi
export MACOSX_DEPLOYMENT_TARGET=11.0
ARGS=()
DIR=debug
if [ "$PROFILE" = "release" ]; then ARGS+=(--release); DIR=release; fi
cd "$ROOT"
for t in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build -p mpaint-ffi --target "$t" "${ARGS[@]}"
done

WORK="$(mktemp -d)"
# A Mac framework keeps its files under Versions/A, with links at the top.
FW="$WORK/$NAME.framework"
mkdir -p "$FW/Versions/A/Resources"
lipo -create \
  "$TARGET_DIR/aarch64-apple-darwin/$DIR/lib$NAME.dylib" \
  "$TARGET_DIR/x86_64-apple-darwin/$DIR/lib$NAME.dylib" \
  -output "$FW/Versions/A/$NAME"
install_name_tool -id "@rpath/$NAME.framework/Versions/A/$NAME" "$FW/Versions/A/$NAME"
cat > "$FW/Versions/A/Resources/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>dev.mpaint.mpaint-ffi</string>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleShortVersionString</key><string>0.0.1</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleSupportedPlatforms</key><array><string>MacOSX</string></array>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
</dict></plist>
PLIST
ln -s A "$FW/Versions/Current"
ln -s "Versions/Current/$NAME" "$FW/$NAME"
ln -s Versions/Current/Resources "$FW/Resources"
rm -rf "$OUT/$NAME.xcframework"
mkdir -p "$OUT"
xcodebuild -create-xcframework -framework "$FW" -output "$OUT/$NAME.xcframework"
rm -rf "$WORK"
echo "built $OUT/$NAME.xcframework"
