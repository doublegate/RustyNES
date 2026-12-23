#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
#
# build.sh -- build the emulator core alone as a WebAssembly module, for V8
# under node, with no browser (v3.8.1, T-CORE-HOTPATH-V381).
#
#   scripts/perf/wasm_core_bench/build.sh TREE LABEL [CORE_FEATURES]
#
# TREE is a RustyNES checkout (a worktree of the reference, or this tree);
# LABEL names the output, $WASM_BENCH_DIR/out/LABEL.wasm (default
# WASM_BENCH_DIR: target/wasm-core-bench). CORE_FEATURES is passed to
# rustynes-core: give `debug-hooks` to measure what the frontend ships, which
# builds the core with it on every target. The crate is generated outside the
# workspace with the workspace's release profile (fat LTO, one codegen unit,
# panic=abort), and the module goes through `wasm-opt -O4` with the feature
# set the web build passes (crates/rustynes-frontend/web/index.html); use the
# binaryen version Trunk.toml pins. The un-optimised module is kept beside it
# as LABEL-raw.wasm.
#
# Then, from this directory, with OUT the directory build.sh wrote to
# (OUT=../../../target/wasm-core-bench/out by default):
#   node run.mjs ROM FRAMES ROUNDS $OUT/A.wasm $OUT/B.wasm   # interleaved timing
#   perf stat -e instructions:u node one.mjs ROM FRAMES $OUT/A.wasm
#   node hashlist.mjs $OUT/A.wasm FRAMES ROM...              # byte identity
#
# Why: the browser benchmark (web_demo_bench.py) times the whole page, egui,
# WebGPU and the audio worklet included, and its emulated rate stops at 60 Hz
# on a fast host. This times only the core, under the engine Chrome uses, and
# its instruction count does not depend on host load (repeatable to 0.03%
# on a loaded host), which is what the v3.8.1 screen in docs/performance.md
# rests on.
set -euo pipefail
if [[ $# -lt 2 || $# -gt 3 ]]; then
    echo "usage: build.sh TREE LABEL [FEATURE[,FEATURE...]]" >&2
    exit 2
fi
TREE="$(cd "$1" && pwd)"; LABEL="$2"; FEAT="${3:-}"
# LABEL names files; FEAT and TREE go into a TOML string.
if [[ ! "$LABEL" =~ ^[A-Za-z0-9_][A-Za-z0-9._-]*$ ]]; then
    echo "LABEL may hold letters, digits, dots, '_' and '-' only: $LABEL" >&2
    exit 2
fi
if [[ -n "$FEAT" && ! "$FEAT" =~ ^[A-Za-z0-9_-]+(,[A-Za-z0-9_-]+)*$ ]]; then
    echo "features are a comma-separated list: $FEAT" >&2
    exit 2
fi
if [[ "$TREE" == *\"* || "$TREE" == *\\* || "$TREE" == *$'\n'* ]]; then
    echo "TREE holds a quote, a backslash or a line break: $TREE" >&2
    exit 2
fi
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
OUT="${WASM_BENCH_DIR:-$ROOT/target/wasm-core-bench}"
# Absolute, because cargo runs from inside it below.
mkdir -p "$OUT/out"
OUT="$(cd "$OUT" && pwd)"
B="$OUT/build-$LABEL"
mkdir -p "$B/src"
cp "$HERE/lib.rs" "$B/src/lib.rs"
cp "$TREE/rust-toolchain.toml" "$B/rust-toolchain.toml"
# The tree's own lock, so that every variant builds against its pinned crates.
# Not `--locked`: Cargo has to add this package to the lock and drop the rest.
cp "$TREE/Cargo.lock" "$B/Cargo.lock"
featline=""
[[ -n "$FEAT" ]] && featline=", features = [\"${FEAT//,/\", \"}\"]"
cat > "$B/Cargo.toml" <<EOF
[package]
name = "wasm_core_bench"
version = "0.0.0"
edition = "2024"
publish = false
[lib]
crate-type = ["cdylib"]
[dependencies]
rustynes-core = { path = "$TREE/crates/rustynes-core"$featline }
[profile.release]
opt-level = 3
lto = "fat"
codegen-units = 1
panic = "abort"
overflow-checks = false
[workspace]
EOF
(cd "$B" && CARGO_TARGET_DIR="$B/target" cargo build --release --target wasm32-unknown-unknown)
raw="$B/target/wasm32-unknown-unknown/release/wasm_core_bench.wasm"
cp "$raw" "$OUT/out/$LABEL-raw.wasm"
want="$(grep -oE '^wasm_opt = "version_[0-9]+' "$TREE/crates/rustynes-frontend/web/Trunk.toml" | grep -oE '[0-9]+$' || true)"
have="$(wasm-opt --version)"
[[ "$have" =~ [0-9]+ ]] && have="${BASH_REMATCH[0]}"
[[ "$want" == "$have" ]] || echo "warning: wasm-opt $have; Trunk.toml pins ${want:-nothing found}" >&2
wasm-opt -O4 --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int \
    --enable-sign-ext --enable-mutable-globals "$raw" -o "$OUT/out/$LABEL.wasm"
echo "$OUT/out/$LABEL.wasm"
