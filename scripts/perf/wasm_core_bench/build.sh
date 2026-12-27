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
# panic=abort), and the module goes through `wasm-opt` with the flags TREE's web
# build passes (read from crates/rustynes-frontend/web/index.html); use the
# binaryen version Trunk.toml pins. The un-optimised module is kept beside it
# as LABEL-raw.wasm.
#
# WASM_OPT names another wasm-opt (trunk keeps the pinned one in its cache), or
# `none` to stop at the un-optimised module (CI's check that all this builds), and
# WASM_OPT_EXTRA adds flags after the web build's, to try one before it goes on
# the page: WASM_OPT_EXTRA="-ocimfs 300".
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
if [[ "$TREE" == *\"* || "$TREE" == *\\* || "$TREE" == *[[:cntrl:]]* ]]; then
    echo "TREE holds a quote, a backslash, a line break or another control character" >&2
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
if [[ "${WASM_OPT:-}" == none ]]; then
    echo "$OUT/out/$LABEL-raw.wasm"
    exit 0
fi
want="$(grep -oE '^wasm_opt = "version_[0-9]+' "$TREE/crates/rustynes-frontend/web/Trunk.toml" | grep -oE '[0-9]+$' || true)"
WASM_OPT="${WASM_OPT:-wasm-opt}"
have="$("$WASM_OPT" --version)"
[[ "$have" =~ [0-9]+ ]] && have="${BASH_REMATCH[0]}"
[[ "$want" == "$have" ]] || echo "warning: wasm-opt $have; Trunk.toml pins ${want:-nothing found}" >&2
web_flags="$(python3 "$HERE/web_opt_flags.py" "$TREE/crates/rustynes-frontend/web/index.html")"
read -r -a flags <<<"${web_flags//$'\n'/ } ${WASM_OPT_EXTRA:-}"
# The last three are what rustc turns on for every wasm32 module; trunk learns them
# from the module, and wasm-opt has to be told.
"$WASM_OPT" "${flags[@]}" --enable-nontrapping-float-to-int \
    --enable-sign-ext --enable-mutable-globals "$raw" -o "$OUT/out/$LABEL.wasm"
echo "$OUT/out/$LABEL.wasm (${flags[*]})"
