#!/usr/bin/env bash
# Builds the MPaint engine for Windows (run in Git Bash with the MSVC Rust
# toolchain) and puts mpaint_ffi.dll where the Flutter plugin bundles it.
set -euo pipefail
cd "$(dirname "$0")/.."
profile="${1:-release}"
if [ "$profile" = release ]; then
  cargo build --release -p mpaint-ffi
else
  cargo build -p mpaint-ffi
fi
mkdir -p flutter/mpaint/windows/engine
cp "target/$profile/mpaint_ffi.dll" flutter/mpaint/windows/engine/
echo "Built flutter/mpaint/windows/engine/mpaint_ffi.dll ($profile)"
