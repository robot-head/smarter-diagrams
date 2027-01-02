#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mode="${1:-core}"
case "$mode" in
  core) features=wasm; destination=web/pkg ;;
  runtime) features=wasm-runtime; destination=web/pkg-runtime ;;
  *) echo 'usage: scripts/build-wasm.sh [core|runtime]' >&2; exit 2 ;;
esac
optimizer=node_modules/.bin/wasm-opt
if [[ ! -x "$optimizer" ]]; then
  echo 'Run npm ci to install the pinned Binaryen optimizer.' >&2
  exit 1
fi
# Panic locations embed dependency paths. Keep the builder's home directory
# out of the download and make the size reproducible across build machines.
if [[ -z "${RUSTFLAGS:-}${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
  export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=/cargo"
fi
cargo build --locked --profile wasm --lib --target wasm32-unknown-unknown --features "$features"
wasm-bindgen --target web --remove-name-section --remove-producers-section \
  --out-dir "$destination" "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/wasm/smarter_diagrams.wasm"

# Keep repeated code patterns compressible. The usual -Oz preset inlines
# aggressively enough to grow the Brotli download even as raw bytes fall.
module="$destination/smarter_diagrams_bg.wasm"
cleanup=(--remove-unused-brs --rse --vacuum --remove-unused-module-elements --duplicate-function-elimination)
"$optimizer" "$module" --shrink-level=2 --optimize-level=1 \
  --code-folding --optimize-instructions --merge-locals --reorder-locals "${cleanup[@]}" \
  --precompute --code-folding --simplify-locals-nostructure \
  --optimize-instructions "${cleanup[@]}" --reorder-locals \
  --simplify-locals-nostructure --remove-unused-brs --rse --vacuum \
  --reorder-locals --strip-target-features -o "$module"
