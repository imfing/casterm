#!/usr/bin/env bash
# Fetch the latest nightly (tip) prebuilt libghostty-vt WebAssembly binary.
# Upstream only publishes a prebuilt wasm for the tip release; the C API can
# change between nightlies, so run `npm --prefix web run check` and test the UI
# after updating.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="$root/web/public/ghostty-vt.wasm"

curl -fsSL --proto '=https' --tlsv1.2 --retry 3 \
  -o "$out" \
  "https://github.com/ghostty-org/ghostty/releases/download/tip/ghostty-vt.wasm"

printf 'downloaded %s (%s bytes)\n' "$out" "$(wc -c < "$out" | tr -d ' ')"
