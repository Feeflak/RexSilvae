#!/usr/bin/env bash
# Cross-compile the Windows client and zip it with the assets.
#   tools/build_windows.sh      # -> dist/RexSilvae-windows.zip
set -euo pipefail
cd "$(dirname "$0")/.."
TARGET=x86_64-pc-windows-gnu
OUT=dist/RexSilvae

CARGO_PROFILE_RELEASE_STRIP=true nix-shell tools/windows.nix \
  --run "cargo build --release -p rexsilvae-client --target $TARGET"

rm -rf "$OUT" "$OUT-windows.zip"
mkdir -p "$OUT"
cp "${CARGO_TARGET_DIR:-target}/$TARGET/release/rexsilvae-client.exe" "$OUT/"
cp -r assets "$OUT/"
nix-shell tools/windows.nix --run "cd dist && zip -qr RexSilvae-windows.zip RexSilvae"
ls -lh "$OUT/rexsilvae-client.exe" "$OUT-windows.zip"
