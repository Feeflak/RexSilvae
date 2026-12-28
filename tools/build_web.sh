#!/usr/bin/env bash
# Build the browser client into web/pkg (served by the server at /play).
# Run inside `nix develop` (needs wasm-bindgen 0.2.128 and the wasm32 target).
#   tools/build_web.sh            # optimized build
#   PROFILE=dev tools/build_web.sh  # faster build, bigger & slower wasm
set -euo pipefail
cd "$(dirname "$0")/.."
PROFILE="${PROFILE:-web}"
cargo build -p rexsilvae-client --target wasm32-unknown-unknown --profile "$PROFILE"
DIR="$PROFILE"; [ "$PROFILE" = dev ] && DIR=debug
wasm-bindgen --target web --no-typescript --out-dir web/pkg --out-name rexsilvae-client \
  "target/wasm32-unknown-unknown/$DIR/rexsilvae-client.wasm"
if [ "${WASM_OPT:-0}" = 1 ] && command -v wasm-opt >/dev/null; then
  wasm-opt -O2 --enable-bulk-memory --enable-nontrapping-float-to-int -o web/pkg/rexsilvae-client_bg.wasm web/pkg/rexsilvae-client_bg.wasm
fi
ls -lh web/pkg
echo "Done. Start the server (cargo run -p rexsilvae-server) and open http://<host>:7979"
