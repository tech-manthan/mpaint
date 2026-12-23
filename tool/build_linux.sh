#!/usr/bin/env bash
# Builds the MPaint engine for Linux (x86_64 or arm64, whichever this is) and
# puts libmpaint_ffi.so where the Flutter plugin bundles it with the app.
set -euo pipefail
cd "$(dirname "$0")/.."
profile="${1:-release}"
if [ "$profile" = release ]; then
  cargo build --release -p mpaint-ffi
else
  cargo build -p mpaint-ffi
fi
mkdir -p flutter/mpaint/linux/engine
cp "target/$profile/libmpaint_ffi.so" flutter/mpaint/linux/engine/
echo "Built flutter/mpaint/linux/engine/libmpaint_ffi.so ($profile)"
