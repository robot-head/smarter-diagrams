#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
# The packaged browser downloads omit Rust's per-call panic locations.
# Pin the compiler for this unstable codegen flag, leaving native builds alone.
toolchain=nightly-2026-12-15
mode="${1:-core}"
case "$mode" in
  --install-toolchain)
    exec rustup toolchain install "$toolchain" --no-self-update --profile minimal --target wasm32-unknown-unknown ;;
  core) features=wasm; destination=web/pkg ;;
  runtime) features=wasm-runtime; destination=web/pkg-runtime ;;
  *) echo 'usage: scripts/build-wasm.sh [core|runtime|--install-toolchain]' >&2; exit 2 ;;
esac
optimizer=node_modules/.bin/wasm-opt
if [[ ! -x "$optimizer" ]]; then
  echo 'Run npm ci to install the pinned Binaryen optimizer.' >&2
  exit 1
fi
if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
  export CARGO_ENCODED_RUSTFLAGS+=$'\x1f-Zlocation-detail=none'
else
  export RUSTFLAGS="${RUSTFLAGS:-} -Zlocation-detail=none"
fi
cargo "+$toolchain" build --locked --profile wasm --lib --target wasm32-unknown-unknown --features "$features"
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
